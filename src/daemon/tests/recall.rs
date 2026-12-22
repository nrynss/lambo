//! Recall through the daemon: goldens, the recall cache and vector
//! degradation.

use super::*;

/// The P5 entry reproduces T5.3's golden context block end to end: same
/// fixture snapshot, same planted T4.3-shaped conflict entry, rescored
/// table, pinned clock — through `Daemon::recall` (the actual entry, not
/// the bespoke pipeline). Also proves cache hit + epoch invalidation
/// through the entry.
#[cfg(feature = "fixtures")]
#[tokio::test]
async fn recall_entry_reproduces_context_golden() {
    use crate::config::RecallWeights;
    use crate::daemon::score::rescore;
    use crate::fixtures;
    use crate::recall::cache::SharedRecallCache;

    // T5.3's pinned clock: base + 60 minutes (its ts(60)).
    let now =
        Timestamp::new(1_752_000_000, 0).unwrap() + crate::time::SignedDuration::from_mins(60);
    let snap = fixtures::load_snapshot("session-rest-api").unwrap();
    let graph = Arc::new(RwLock::new(Graph::from_snapshot(snap.clone()).unwrap()));
    let index = Arc::new(RwLock::new(InvertedIndex::from_snapshot(&snap)));
    let daemon = Daemon::new(
        graph.clone(),
        ScoringWeights::default(),
        Duration::from_secs(3600),
    )
    .with_clock(Arc::new(move || now))
    .with_index(index.clone());
    daemon.scores.write().ranked = rescore(&graph.read(), &ScoringWeights::default());
    daemon.scores.write().epoch = graph.read().epoch();

    // Plant the T4.3-shaped conflict on "user schema" (001001), written
    // 11s before `now` (30s window) — identical to T5.3's golden test.
    let us = NodeId("f0000000-0000-4000-8000-000000001001".parse().unwrap());
    let agents = vec![AgentId::from("agent-a"), AgentId::from("agent-b")];
    let writer = AgentId::from("agent-a");
    let write_at = now - crate::time::SignedDuration::from_secs(11);
    let entry = crate::daemon::hotlist::HotListEntry::new(
        us,
        Condition::Conflict,
        crate::daemon::hotlist::HotListPayload::Conflict {
            agents: agents.clone(),
            writer: writer.clone(),
            seconds_ago: 999, // stale sentinel: revalidate must rebuild
        },
        move |_, now| {
            let secs = now.duration_since(write_at).as_secs();
            if (0..=30).contains(&secs) {
                Some(crate::daemon::hotlist::HotListPayload::Conflict {
                    agents: agents.clone(),
                    writer: writer.clone(),
                    seconds_ago: secs as u64,
                })
            } else {
                None
            }
        },
    );
    let _ = daemon.hot.write().insert(entry);

    let store = fixtures::load_store("session-rest-api").unwrap();
    let cache = SharedRecallCache::new();
    let query = RecallQuery {
        query: "update user schema".into(),
        top_k: 5,
        max_tokens: 500,
        traversal_depth: 2,
    };
    let session = SessionId::from("session-rest-api");
    let golden = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/fixtures/recall-context-golden.txt"
    ))
    .expect("golden context fixture present");

    let result = daemon
        .recall(
            &session,
            query.clone(),
            &store,
            None,
            RecallWeights::default(),
            &cache,
        )
        .await;
    assert_eq!(
        result.context, golden,
        "entry must reproduce the golden block"
    );
    assert_eq!(cache.len(), 1, "first call populates the cache");

    // #256: the same golden recall (its block above is the committed file,
    // untouched, so ranking, hits and scores are what they were) now also
    // reports its legs' best scores. The keyword leg's is the best BM25 the
    // index gives the query, computed here apart from the pipeline; the
    // fixture has no embeddings, so there is no cosine, and the confidence
    // is the keyword-only basis, `S / (S + 5)`.
    let keyword_best = index
        .read()
        .search(
            &query.query,
            query.top_k * crate::recall::candidates::KEYWORD_OVERFETCH,
        )
        .into_iter()
        .map(|s| s.score)
        .reduce(f64::max)
        .expect("the golden query matches");
    assert!(keyword_best > 0.0);
    assert_eq!(result.top_legs.bm25, Some(keyword_best));
    assert_eq!(result.top_legs.vector_cosine, None);
    assert!(!result.top_legs.exact_name_match);
    let confidence = result.confidence.clone().expect("the keyword leg ran");
    assert_eq!(confidence.basis, "keyword-only-v0");
    assert!(confidence.provisional);
    assert_eq!(confidence.value, keyword_best / (keyword_best + 5.0));
    // On the wire the result only gained `top_legs` and `confidence`:
    // without them, it is the three fields it always had, with the values
    // they always had.
    let mut wire = serde_json::to_value(&result).unwrap();
    assert_eq!(
        wire.as_object_mut().unwrap().remove("top_legs"),
        Some(serde_json::json!({
            "bm25": keyword_best,
            "vector_cosine": null,
            "exact_name_match": false,
        }))
    );
    assert_eq!(
        wire.as_object_mut().unwrap().remove("confidence"),
        Some(serde_json::json!({
            "value": confidence.value,
            "basis": "keyword-only-v0",
            "provisional": true,
        }))
    );
    assert_eq!(
        wire,
        serde_json::json!({
            "hits": result.hits,
            "context": golden,
            "warnings": result.warnings,
        })
    );
    // A payload written before #256 still reads, with the fields empty.
    let old: crate::types::RecallResult = serde_json::from_value(wire).unwrap();
    assert_eq!(old.hits, result.hits);
    assert_eq!(old.top_legs, crate::types::TopLegs::default());
    assert_eq!(old.confidence, None);

    // Cache hit: identical second call does not grow the cache.
    let again = daemon
        .recall(
            &session,
            query.clone(),
            &store,
            None,
            RecallWeights::default(),
            &cache,
        )
        .await;
    assert_eq!(again.context, golden);
    assert_eq!(cache.len(), 1, "cache hit: no new key inserted");
    assert_eq!(again, result, "a cached pipeline reports the same top legs");

    // Epoch invalidation: any mutation bumps the epoch -> miss -> new key.
    // The new interaction must link to the fixture's chain tail
    // (insert_interaction enforces previous_id = current tail).
    let tail = graph
        .read()
        .interactions()
        .max_by_key(|i| i.created_at)
        .expect("fixture has interactions")
        .id;
    graph
        .write()
        .insert_interaction(Interaction {
            event_time: None,
            id: NodeId::new(),
            session_id: session.clone(),
            agent_id: AgentId::from("agent-a"),
            prompt_text: None,
            previous_id: Some(tail),
            created_at: now,
        })
        .unwrap();
    // The loop's rescore catches up to the new epoch within one tick; the
    // entry's cache guard only skips caching while scores lag, so once
    // caught up the new epoch key is stored.
    daemon.scores.write().ranked = rescore(&graph.read(), &ScoringWeights::default());
    daemon.scores.write().epoch = graph.read().epoch();
    let _ = daemon
        .recall(
            &session,
            query,
            &store,
            None,
            RecallWeights::default(),
            &cache,
        )
        .await;
    assert_eq!(
        cache.len(),
        2,
        "epoch bump invalidates: new key inserted on miss"
    );
}

/// A reservation transition (RAM-local: no Mutation kind exists) bumps
/// the epoch, so a same-query recall misses and re-renders the
/// reservation line (P5 phase-close finding).
#[cfg(feature = "fixtures")]
#[tokio::test]
async fn recall_reservation_transition_invalidates_cache_and_renders() {
    use crate::config::RecallWeights;
    use crate::daemon::score::rescore;
    use crate::fixtures;
    use crate::recall::cache::SharedRecallCache;
    use crate::types::Reservation;

    let now =
        Timestamp::new(1_752_000_000, 0).unwrap() + crate::time::SignedDuration::from_mins(60);
    let snap = fixtures::load_snapshot("session-rest-api").unwrap();
    let graph = Arc::new(RwLock::new(Graph::from_snapshot(snap.clone()).unwrap()));
    let index = Arc::new(RwLock::new(InvertedIndex::from_snapshot(&snap)));
    let daemon = Daemon::new(
        graph.clone(),
        ScoringWeights::default(),
        Duration::from_secs(3600),
    )
    .with_clock(Arc::new(move || now))
    .with_index(index);
    daemon.scores.write().ranked = rescore(&graph.read(), &ScoringWeights::default());
    daemon.scores.write().epoch = graph.read().epoch();

    let store = fixtures::load_store("session-rest-api").unwrap();
    let cache = SharedRecallCache::new();
    let session = SessionId::from("session-rest-api");
    let query = RecallQuery {
        query: "update user schema".into(),
        top_k: 5,
        max_tokens: 500,
        traversal_depth: 2,
    };
    let _ = daemon
        .recall(
            &session,
            query.clone(),
            &store,
            None,
            RecallWeights::default(),
            &cache,
        )
        .await;
    assert_eq!(cache.len(), 1);

    // Reserve a node in the expanded set (user schema, 001001).
    let us = NodeId("f0000000-0000-4000-8000-000000001001".parse().unwrap());
    graph.write().set_reservation(Reservation {
        session_id: session.clone(),
        node_id: us,
        agent_id: AgentId::from("agent-a"),
        expires_at: now + crate::time::SignedDuration::from_secs(60),
    });

    daemon.scores.write().ranked = rescore(&graph.read(), &ScoringWeights::default());
    daemon.scores.write().epoch = graph.read().epoch();
    let with_res = daemon
        .recall(
            &session,
            query,
            &store,
            None,
            RecallWeights::default(),
            &cache,
        )
        .await;
    assert_eq!(
        cache.len(),
        2,
        "reservation transition bumps epoch -> cache miss"
    );
    assert!(
        with_res.context.contains("Reserved by agent-a")
            || with_res
                .warnings
                .iter()
                .any(|w| w.contains("Reserved by agent-a")),
        "reservation line rendered; warnings: {:?}",
        with_res.warnings
    );
}

/// Cache hits re-render time-sensitive output: with a mutable clock and
/// no epoch change, a live conflict entry's age refreshes and a lapsed
/// window drops the warning line (spec §9 "conditions re-validated on
/// each recall()" — P5 phase-close finding).
#[cfg(feature = "fixtures")]
#[tokio::test]
async fn recall_cache_hit_rerenders_fresh_warning_lines() {
    use crate::config::RecallWeights;
    use crate::daemon::score::rescore;
    use crate::fixtures;
    use crate::recall::cache::SharedRecallCache;
    use std::sync::Mutex;

    let base = Timestamp::new(1_752_000_000, 0).unwrap();
    let clock_now = Arc::new(Mutex::new(base));
    let snap = fixtures::load_snapshot("session-rest-api").unwrap();
    let graph = Arc::new(RwLock::new(Graph::from_snapshot(snap.clone()).unwrap()));
    let index = Arc::new(RwLock::new(InvertedIndex::from_snapshot(&snap)));
    let daemon = Daemon::new(
        graph.clone(),
        ScoringWeights::default(),
        Duration::from_secs(3600),
    )
    .with_clock(Arc::new({
        let c = clock_now.clone();
        move || *c.lock().unwrap()
    }))
    .with_index(index);
    daemon.scores.write().ranked = rescore(&graph.read(), &ScoringWeights::default());
    daemon.scores.write().epoch = graph.read().epoch();

    // Live conflict entry on user schema: written 11s before `base`,
    // 30s window.
    let us = NodeId("f0000000-0000-4000-8000-000000001001".parse().unwrap());
    let agents = vec![AgentId::from("agent-a"), AgentId::from("agent-b")];
    let write_at = base - crate::time::SignedDuration::from_secs(11);
    let entry = crate::daemon::hotlist::HotListEntry::new(
        us,
        Condition::Conflict,
        crate::daemon::hotlist::HotListPayload::Conflict {
            agents: agents.clone(),
            writer: AgentId::from("agent-a"),
            seconds_ago: 999, // stale sentinel: revalidate must rebuild
        },
        move |_, now| {
            let secs = now.duration_since(write_at).as_secs();
            if (0..=30).contains(&secs) {
                Some(crate::daemon::hotlist::HotListPayload::Conflict {
                    agents: agents.clone(),
                    writer: AgentId::from("agent-a"),
                    seconds_ago: secs as u64,
                })
            } else {
                None
            }
        },
    );
    let _ = daemon.hot.write().insert(entry);

    let store = fixtures::load_store("session-rest-api").unwrap();
    let cache = SharedRecallCache::new();
    let session = SessionId::from("session-rest-api");
    let query = RecallQuery {
        query: "update user schema".into(),
        top_k: 5,
        max_tokens: 500,
        traversal_depth: 2,
    };

    let first = daemon
        .recall(
            &session,
            query.clone(),
            &store,
            None,
            RecallWeights::default(),
            &cache,
        )
        .await;
    assert!(
        first.context.contains("wrote to it 11 seconds ago"),
        "age at read time: {}",
        first.context
    );
    assert_eq!(cache.len(), 1);

    // No epoch change; clock advances 5s -> cache HIT, age re-rendered.
    *clock_now.lock().unwrap() = base + crate::time::SignedDuration::from_secs(5);
    let aged = daemon
        .recall(
            &session,
            query.clone(),
            &store,
            None,
            RecallWeights::default(),
            &cache,
        )
        .await;
    assert_eq!(cache.len(), 1, "same epoch -> cache hit, no new key");
    assert!(
        aged.context.contains("wrote to it 16 seconds ago"),
        "age refreshed on cache hit: {}",
        aged.context
    );
    assert!(
        daemon.hot_list().read().contains(us),
        "a live entry stays on the hot list"
    );

    // Window lapses (age 41s > 30s) -> warning line drops, still a hit.
    *clock_now.lock().unwrap() = base + crate::time::SignedDuration::from_secs(30);
    let lapsed = daemon
        .recall(
            &session,
            query,
            &store,
            None,
            RecallWeights::default(),
            &cache,
        )
        .await;
    assert_eq!(cache.len(), 1, "same epoch -> cache hit");
    assert!(
        !lapsed.context.contains("wrote to it"),
        "lapsed entry's warning dropped: {}",
        lapsed.context
    );
    // The recall path itself evicts, through `HotList::revalidate_members`:
    // dropping the line alone would also pass for a read that rebuilds
    // payloads without evicting.
    assert!(
        !daemon.hot_list().read().contains(us),
        "the lapsed entry must be evicted from the hot list by recall"
    );
}

/// The rescore-lag guard (phase-close P5-3): a compute whose daemon scores
/// lag the graph epoch is rendered but NOT cached; once the loop's
/// rescore catches up, the next call caches the fresh-epoch key (R2-1:
/// the skip branch had no direct test).
#[cfg(feature = "fixtures")]
#[tokio::test]
async fn recall_rescore_lag_guard_skips_cache_insert_while_scores_lag() {
    use crate::config::RecallWeights;
    use crate::daemon::score::rescore;
    use crate::fixtures;
    use crate::recall::cache::SharedRecallCache;

    let now =
        Timestamp::new(1_752_000_000, 0).unwrap() + crate::time::SignedDuration::from_mins(60);
    let snap = fixtures::load_snapshot("session-rest-api").unwrap();
    let graph = Arc::new(RwLock::new(Graph::from_snapshot(snap.clone()).unwrap()));
    let index = Arc::new(RwLock::new(InvertedIndex::from_snapshot(&snap)));
    let daemon = Daemon::new(
        graph.clone(),
        ScoringWeights::default(),
        Duration::from_secs(3600),
    )
    .with_clock(Arc::new(move || now))
    .with_index(index);
    daemon.scores.write().ranked = rescore(&graph.read(), &ScoringWeights::default());
    daemon.scores.write().epoch = graph.read().epoch();

    let store = fixtures::load_store("session-rest-api").unwrap();
    let cache = SharedRecallCache::new();
    let session = SessionId::from("session-rest-api");
    let query = RecallQuery {
        query: "update user schema".into(),
        top_k: 5,
        max_tokens: 500,
        traversal_depth: 2,
    };

    let first = daemon
        .recall(
            &session,
            query.clone(),
            &store,
            None,
            RecallWeights::default(),
            &cache,
        )
        .await;
    assert!(!first.context.is_empty());
    assert_eq!(cache.len(), 1, "initial compute cached");

    // Mutation bumps the epoch; the loop's rescore has NOT caught up
    // (scores.epoch still the old one). The compute renders against the
    // lagged table but must NOT be cached under the new epoch key.
    let tail = graph
        .read()
        .interactions()
        .max_by_key(|i| i.created_at)
        .expect("fixture has interactions")
        .id;
    graph
        .write()
        .insert_interaction(Interaction {
            event_time: None,
            id: NodeId::new(),
            session_id: session.clone(),
            agent_id: AgentId::from("agent-a"),
            prompt_text: None,
            previous_id: Some(tail),
            created_at: now,
        })
        .unwrap();
    let lagged = daemon
        .recall(
            &session,
            query.clone(),
            &store,
            None,
            RecallWeights::default(),
            &cache,
        )
        .await;
    assert_eq!(
        cache.len(),
        1,
        "lagged-scores compute is NOT cached (P5-3 guard)"
    );
    assert!(!lagged.context.is_empty(), "output still rendered");

    // Rescore catches up; the next call stores the fresh-epoch key.
    daemon.scores.write().ranked = rescore(&graph.read(), &ScoringWeights::default());
    daemon.scores.write().epoch = graph.read().epoch();
    let caught_up = daemon
        .recall(
            &session,
            query,
            &store,
            None,
            RecallWeights::default(),
            &cache,
        )
        .await;
    assert_eq!(
        cache.len(),
        2,
        "after rescore the fresh-epoch key is cached"
    );
    assert!(!caught_up.context.is_empty());
}

// P1-2 (GPT5.6sol): vector-dependent results are never cached or served
// from cache. An embedding=Some call must not populate the cache, and a
// later embedding=None call must not share that key's entry.
#[cfg(feature = "fixtures")]
#[tokio::test]
async fn recall_never_caches_vector_dependent_results() {
    use crate::config::RecallWeights;
    use crate::daemon::score::rescore;
    use crate::fixtures;
    use crate::recall::cache::SharedRecallCache;

    let now =
        Timestamp::new(1_752_000_000, 0).unwrap() + crate::time::SignedDuration::from_mins(60);
    let snap = fixtures::load_snapshot("session-rest-api").unwrap();
    let graph = Arc::new(RwLock::new(Graph::from_snapshot(snap.clone()).unwrap()));
    let index = Arc::new(RwLock::new(InvertedIndex::from_snapshot(&snap)));
    let daemon = Daemon::new(
        graph.clone(),
        ScoringWeights::default(),
        Duration::from_secs(3600),
    )
    .with_clock(Arc::new(move || now))
    .with_index(index);
    daemon.scores.write().ranked = rescore(&graph.read(), &ScoringWeights::default());
    daemon.scores.write().epoch = graph.read().epoch();

    let store = fixtures::load_store("session-rest-api").unwrap();
    let cache = SharedRecallCache::new();
    let session = SessionId::from("session-rest-api");
    let query = RecallQuery {
        query: "update user schema".into(),
        top_k: 5,
        max_tokens: 500,
        traversal_depth: 2,
    };

    // embedding=Some (vector leg participates) -> NEVER cached.
    let emb = vec![0.1f32; 8];
    let contract = crate::types::EmbeddingContract {
        kind: "fixture".into(),
        model: None,
        dim: 8,
    };
    let _ = daemon
        .recall(
            &session,
            query.clone(),
            &store,
            Some((&emb, &contract)),
            RecallWeights::default(),
            &cache,
        )
        .await;
    assert_eq!(cache.len(), 0, "vector-dependent result must not be cached");

    // embedding=None (pure keyword+recent) -> cached.
    let _ = daemon
        .recall(
            &session,
            query.clone(),
            &store,
            None,
            RecallWeights::default(),
            &cache,
        )
        .await;
    assert_eq!(cache.len(), 1, "keyword+recent result cached");
}

// P2-6 (GPT5.6sol): without an inverted index, the independently gathered
// recent leg still yields candidates (only lexical lookup is lost).
#[cfg(feature = "fixtures")]
#[tokio::test]
async fn recall_without_index_keeps_recent_leg() {
    use crate::config::RecallWeights;
    use crate::daemon::score::rescore;
    use crate::fixtures;
    use crate::recall::cache::SharedRecallCache;

    let now =
        Timestamp::new(1_752_000_000, 0).unwrap() + crate::time::SignedDuration::from_mins(60);
    let snap = fixtures::load_snapshot("session-rest-api").unwrap();
    let graph = Arc::new(RwLock::new(Graph::from_snapshot(snap.clone()).unwrap()));
    // NO index installed.
    let daemon = Daemon::new(
        graph.clone(),
        ScoringWeights::default(),
        Duration::from_secs(3600),
    )
    .with_clock(Arc::new(move || now));
    daemon.scores.write().ranked = rescore(&graph.read(), &ScoringWeights::default());
    daemon.scores.write().epoch = graph.read().epoch();

    let store = fixtures::load_store("session-rest-api").unwrap();
    let cache = SharedRecallCache::new();
    let session = SessionId::from("session-rest-api");
    let query = RecallQuery {
        query: "zzz".into(), // matches no keyword; recent leg is the only source
        top_k: 5,
        max_tokens: 500,
        traversal_depth: 2,
    };
    let result = daemon
        .recall(
            &session,
            query,
            &store,
            None,
            RecallWeights::default(),
            &cache,
        )
        .await;
    assert!(
        !result.hits.is_empty(),
        "no index must still surface recent-leg candidates (P2-6)"
    );
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.contains("no inverted index")),
        "the missing-index warning is reported"
    );
}

// P2-8 (GPT5.6sol): a caller session that differs from the graph's
// authoritative session is refused, never mixed.
#[cfg(feature = "fixtures")]
#[tokio::test]
async fn recall_rejects_mismatched_session() {
    use crate::config::RecallWeights;
    use crate::daemon::score::rescore;
    use crate::fixtures;

    let now =
        Timestamp::new(1_752_000_000, 0).unwrap() + crate::time::SignedDuration::from_mins(60);
    let snap = fixtures::load_snapshot("session-rest-api").unwrap();
    let graph = Arc::new(RwLock::new(Graph::from_snapshot(snap.clone()).unwrap()));
    let daemon = Daemon::new(
        graph.clone(),
        ScoringWeights::default(),
        Duration::from_secs(3600),
    )
    .with_clock(Arc::new(move || now));
    daemon.scores.write().ranked = rescore(&graph.read(), &ScoringWeights::default());
    daemon.scores.write().epoch = graph.read().epoch();

    let store = fixtures::load_store("session-rest-api").unwrap();
    let cache = crate::recall::cache::SharedRecallCache::new();
    let other = SessionId::from("session-drift"); // differs from graph's session
    let query = RecallQuery {
        query: "update user schema".into(),
        top_k: 5,
        max_tokens: 500,
        traversal_depth: 2,
    };
    let result = daemon
        .recall(
            &other,
            query,
            &store,
            None,
            RecallWeights::default(),
            &cache,
        )
        .await;
    assert!(
        result.hits.is_empty() && !result.warnings.is_empty(),
        "mismatched session is refused with a warning (P2-8)"
    );
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.contains("refusing to mix")),
        "refusal names the namespace mix"
    );
}

use crate::store::Capabilities;
use crate::types::{EmbeddingContract, MutationBatch};
use async_trait::async_trait;

/// A `VECTOR_SEARCH` store with only the items `recall_detailed` touches:
/// the capability probe and the checked read, which refuses with E2E-6's
/// contract race when `race` is set and otherwise returns the first `limit`
/// of `vector_hits` (none by default). Everything else is unreachable on
/// this path.
struct StubVectorStore {
    race: bool,
    /// Run on every capability probe: a test's stand-in for a write that
    /// lands while recall holds no graph lock. The probes take the graph's
    /// write lock with `try_write`, so a recall that called one while holding
    /// the graph's read lock fails the test at once (the probe panics with
    /// "recall held the graph lock across the gather") rather than hanging.
    on_probe: Option<Box<dyn Fn() + Send + Sync>>,
    /// What the checked read finds, best first.
    vector_hits: Vec<Scored<NodeId>>,
    /// Checked vector reads made, refused ones included.
    searches: std::sync::atomic::AtomicUsize,
}

impl StubVectorStore {
    fn new(race: bool) -> Self {
        Self {
            race,
            on_probe: None,
            vector_hits: Vec::new(),
            searches: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn searches(&self) -> usize {
        self.searches.load(std::sync::atomic::Ordering::SeqCst)
    }
}
#[async_trait]
impl crate::store::GraphStore for StubVectorStore {
    async fn init_schema(&self) -> Result<(), StoreError> {
        panic!("stub: init_schema")
    }
    fn capabilities(&self) -> Capabilities {
        if let Some(probe) = &self.on_probe {
            probe();
        }
        Capabilities::VECTOR_SEARCH
    }
    fn vector_dimensions(&self) -> Option<usize> {
        Some(1024)
    }
    async fn flush(&self, _batch: &MutationBatch, _token: Option<u64>) -> Result<(), StoreError> {
        panic!("stub: flush")
    }
    async fn load_session(
        &self,
        _session: &SessionId,
    ) -> Result<crate::types::GraphSnapshot, StoreError> {
        panic!("stub: load_session")
    }
    async fn keyword_candidates(
        &self,
        _session: &SessionId,
        _tokens: &[String],
        _limit: usize,
    ) -> Result<Vec<Scored<NodeId>>, StoreError> {
        panic!("stub: keyword_candidates")
    }
    async fn vector_candidates(
        &self,
        _session: &SessionId,
        _embedding: &[f32],
        _limit: usize,
    ) -> Result<Vec<Scored<NodeId>>, StoreError> {
        panic!("stub: vector_candidates")
    }
    async fn vector_candidates_checked(
        &self,
        _session: &SessionId,
        _embedding: &[f32],
        _expected_contract: &EmbeddingContract,
        limit: usize,
    ) -> Result<Vec<Scored<NodeId>>, StoreError> {
        self.searches
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if !self.race {
            return Ok(self.vector_hits.iter().take(limit).cloned().collect());
        }
        Err(StoreError::Invariant(
            "vector candidate lookup refused after embedding contract changed: \
                 durable kind=bge_m3 vs live kind=bge_m3"
                .to_string(),
        ))
    }
    async fn blast_radius(
        &self,
        _session: &SessionId,
        _node: NodeId,
        _min_edge_age: Duration,
        _now: Timestamp,
    ) -> Result<u64, StoreError> {
        panic!("stub: blast_radius")
    }
    async fn interaction_span(
        &self,
        _session: &SessionId,
        _node: NodeId,
        _min_age: Duration,
        _now: Timestamp,
    ) -> Result<crate::types::InteractionSpan, StoreError> {
        panic!("stub: interaction_span")
    }
    async fn interaction_span_with_window(
        &self,
        _session: &SessionId,
        _node: NodeId,
        _min_age: Duration,
        _now: Timestamp,
        _window: Duration,
    ) -> Result<crate::types::InteractionSpan, StoreError> {
        panic!("stub: interaction_span_with_window")
    }
    async fn record_canonization(
        &self,
        _event: &crate::types::CanonizationEvent,
        _token: Option<u64>,
    ) -> Result<(), StoreError> {
        panic!("stub: record_canonization")
    }
    async fn acquire_lease(
        &self,
        _session: &SessionId,
        _holder: &crate::store::lease::LeaseHolder,
        _ttl: Duration,
    ) -> Result<crate::store::lease::LeaseOutcome, StoreError> {
        panic!("stub: acquire_lease")
    }
    async fn refresh_lease(
        &self,
        _session: &SessionId,
        _holder: &crate::store::lease::LeaseHolder,
        _ttl: Duration,
    ) -> Result<crate::store::lease::LeaseOutcome, StoreError> {
        panic!("stub: refresh_lease")
    }
    async fn release_lease(
        &self,
        _session: &SessionId,
        _holder: &crate::store::lease::LeaseHolder,
    ) -> Result<(), StoreError> {
        panic!("stub: release_lease")
    }
    async fn write_flush_stats(
        &self,
        _session: &SessionId,
        _stats: &crate::store::SessionFlushStats,
    ) -> Result<(), StoreError> {
        panic!("stub: write_flush_stats")
    }
    async fn read_flush_stats(
        &self,
        _session: &SessionId,
    ) -> Result<Option<crate::store::SessionFlushStats>, StoreError> {
        panic!("stub: read_flush_stats")
    }
}

/// E2E-6: a contract-race `Invariant` from the checked vector read
/// mid-flight must surface a client-visible `vector_degraded` annotation
/// on the detailed result (both the CLI header and the portal's card /
/// verbatim views render `response_annotations`), instead of degrading to
/// a silent keyword-only recall. The vector leg stays fail-closed — the
/// annotation is explanation, not a fallback ranking.
#[tokio::test]
async fn gather_contract_race_annotates_vector_degraded() {
    use crate::config::RecallWeights;
    use crate::recall::cache::SharedRecallCache;
    use crate::recall::detail::AnnotationKind;

    let (graph, _cid) = locked_graph_with_one_concept();
    let daemon = Daemon::new(graph, ScoringWeights::default(), Duration::from_secs(3600));
    let cache = SharedRecallCache::new();
    let query = RecallQuery {
        query: "user schema".into(),
        top_k: 5,
        max_tokens: 500,
        traversal_depth: 2,
    };
    let contract = EmbeddingContract {
        kind: "fixture".into(),
        model: None,
        dim: 1024,
    };
    let result = daemon
        .recall_detailed(
            &sid(),
            query,
            &StubVectorStore::new(true),
            Some((&vec![0.0; 1024], &contract)),
            RecallWeights::default(),
            &cache,
        )
        .await;

    let degraded: Vec<&crate::recall::detail::Annotation> = result
        .response_annotations
        .iter()
        .filter(|a| a.kind == AnnotationKind::VectorDegraded)
        .collect();
    assert_eq!(degraded.len(), 1, "exactly one vector_degraded annotation");
    assert!(
        degraded[0].text.contains("embedding contract changed"),
        "the annotation names the refusal: {}",
        degraded[0].text
    );
    assert!(
        degraded[0].text.contains("keyword-only"),
        "the annotation states the fail-closed outcome: {}",
        degraded[0].text
    );
    assert!(
        result.response_annotations.len() == 1,
        "no other response annotations on this path: {:?}",
        result.response_annotations
    );
    assert!(
        result.warnings.contains(&degraded[0].text),
        "the caller's warnings carry the same line: {:?}",
        result.warnings
    );
}

/// The #256 / #263 dispatch-race fixture: "billing ledger" with one
/// dependent, "invoice export job" (a `Hierarchical` edge), and "quarterly
/// revenue forecast", which only the vector leg finds for a question about
/// the ledger. The daemon runs on the default config (built-in calibration)
/// with a pinned clock, so two recalls of one question compare whole.
struct DispatchRace {
    graph: Arc<RwLock<Graph>>,
    daemon: Daemon,
    edge: Edge,
    dependent: NodeId,
    forecast: NodeId,
}

impl DispatchRace {
    fn new() -> Self {
        let mut g = Graph::new(sid());
        let i = interaction(1);
        let iid = i.id;
        g.insert_interaction(i).unwrap();
        let anchor = concept(1, iid, "billing ledger");
        let dependent = concept(2, iid, "invoice export job");
        let forecast = concept(4, iid, "quarterly revenue forecast");
        let (a, d, f) = (anchor.id, dependent.id, forecast.id);
        g.insert_concept(anchor, iid).unwrap();
        g.insert_concept(dependent, iid).unwrap();
        g.insert_concept(forecast, iid).unwrap();
        let edge = Edge {
            event_time: None,
            id: NodeId(Uuid::from_u64_pair(3, 1)),
            session_id: sid(),
            source: a,
            target: d,
            edge_type: EdgeType::Hierarchical,
            weight: 4.5,
            reinforcements: 1,
            created_at: ts(0),
            last_reinforced: ts(0),
        };
        g.upsert_edge(edge.clone()).unwrap();
        let mut index = InvertedIndex::new();
        for c in g.concepts() {
            index.add(c);
        }
        let graph = Arc::new(RwLock::new(g));
        let daemon = Daemon::from_config(graph.clone(), &crate::Config::default())
            .with_index(Arc::new(RwLock::new(index)))
            .with_clock(Arc::new(|| ts(100)));
        Self {
            graph,
            daemon,
            edge,
            dependent: d,
            forecast: f,
        }
    }

    /// A store whose vector read finds the forecast first, then the ledger.
    fn store(&self, race: bool, on_probe: Option<Box<dyn Fn() + Send + Sync>>) -> StubVectorStore {
        StubVectorStore {
            on_probe,
            vector_hits: vec![
                Scored::new(self.forecast, 0.81),
                Scored::new(self.edge.source, 0.64),
            ],
            ..StubVectorStore::new(race)
        }
    }

    /// A probe that removes the ledger's only dependent edge the first time
    /// it runs: a write landing after the pre-check, before the graph lock.
    fn edge_removal(&self) -> Box<dyn Fn() + Send + Sync> {
        let graph = self.graph.clone();
        let edge_id = self.edge.id;
        Box::new(move || {
            let mut g = graph.try_write().expect(HELD_ACROSS_GATHER);
            if g.edges().any(|e| e.id == edge_id) {
                g.remove_edge(edge_id).unwrap();
            }
        })
    }

    async fn recall(
        &self,
        store: &StubVectorStore,
        top_k: usize,
        with_embedding: bool,
    ) -> crate::recall::detail::DetailedRecall {
        let contract = race_contract();
        let embedding = vec![0.0_f32; contract.dim];
        self.daemon
            .recall_detailed(
                &sid(),
                RecallQuery {
                    query: "what depends on billing ledger".into(),
                    top_k,
                    max_tokens: 500,
                    traversal_depth: 2,
                },
                store,
                with_embedding.then_some((embedding.as_slice(), &contract)),
                crate::config::RecallWeights::default(),
                &crate::recall::cache::SharedRecallCache::new(),
            )
            .await
    }

    /// The same question on a layer's side of a layered recall
    /// (`Route::Layer`), at `top_k` 5 with the query embedding.
    async fn recall_layer(&self, store: &StubVectorStore) -> crate::recall::detail::DetailedRecall {
        let contract = race_contract();
        let embedding = vec![0.0_f32; contract.dim];
        self.daemon
            .recall_layer_with(
                &sid(),
                RecallQuery {
                    query: "what depends on billing ledger".into(),
                    top_k: 5,
                    max_tokens: 500,
                    traversal_depth: 2,
                },
                crate::store::vector_source::VectorCandidates::from_store(store),
                Some((embedding.as_slice(), &contract)),
                crate::config::RecallWeights::default(),
            )
            .await
    }
}

/// A dispatch-race probe's failure message. The probes run where recall
/// must hold no graph guard (before its first graph lock, and inside the
/// gather) and take the graph's write lock with `try_write`, which fails at
/// once if a guard is still held there. (A guard held across the gather's
/// `.await` does not compile: the recall future must be `Send`, and a
/// `parking_lot` guard is not.)
const HELD_ACROSS_GATHER: &str = "recall held the graph lock across the gather";

/// A contract with a built-in calibration row and a measured null median,
/// so a two-leg recall reports the two-leg confidence basis.
fn race_contract() -> EmbeddingContract {
    let row = crate::embed::calibration::BUILTIN[0];
    EmbeddingContract {
        kind: row.kind.into(),
        model: Some(row.model.into()),
        dim: row.dim,
    }
}

fn annotation_kinds(
    r: &crate::recall::detail::DetailedRecall,
) -> Vec<crate::recall::detail::AnnotationKind> {
    r.response_annotations.iter().map(|a| a.kind).collect()
}

fn confidence_basis(r: &crate::recall::detail::DetailedRecall) -> Option<&str> {
    r.confidence.as_ref().map(|c| c.basis.as_str())
}

/// #263 (found in the #256 review): the lock-free pre-check predicts a
/// dependency-question dispatch and skips the vector gather; a write that
/// lands before the graph lock removes the anchor's only dependent, so the
/// dispatch declines. The recall then runs the skipped gather once, with the
/// graph lock released, and answers exactly as the same recall made with no
/// pre-check does: the same hits, ranking, legs, context and confidence,
/// with its vector leg and no `vector_degraded` annotation. The "write" runs
/// inside the store's capability probe, which recall calls after the
/// pre-check and before it takes the graph lock, so the race is
/// deterministic. Without the write the dispatch fires with no vector
/// search; without a query embedding no vector leg was lost, so nothing is
/// gathered again.
#[tokio::test]
async fn a_dispatch_declined_by_a_concurrent_write_runs_the_skipped_vector_leg() {
    use crate::recall::detail::AnnotationKind;

    // No write: the predicted dispatch fires, and no vector search runs.
    let fx = DispatchRace::new();
    let store = fx.store(false, None);
    let r = fx.recall(&store, 5, true).await;
    assert_eq!(
        annotation_kinds(&r),
        [AnnotationKind::Traversal],
        "premise: dispatched"
    );
    assert_eq!(store.searches(), 0, "the dispatch path searches no vectors");

    // The same recall with no pre-check: the edge is gone before the recall
    // starts, so nothing is planned, the gather runs once, and the blend
    // answers with both legs.
    let fx = DispatchRace::new();
    fx.graph.write().remove_edge(fx.edge.id).unwrap();
    let store = fx.store(false, None);
    let baseline = fx.recall(&store, 5, true).await;
    assert_eq!(store.searches(), 1);
    assert!(
        baseline.response_annotations.is_empty() && baseline.warnings.is_empty(),
        "{:?} {:?}",
        baseline.response_annotations,
        baseline.warnings
    );
    assert!(
        baseline.hits.iter().any(|h| h.node_id == fx.forecast),
        "premise: the vector leg finds the forecast: {:?}",
        baseline.hits
    );
    assert!(baseline.top_legs.vector_cosine.is_some());
    assert!(baseline.top_legs.bm25.is_some());
    assert_eq!(confidence_basis(&baseline), Some("noisy-or-v0"));

    // The write lands in the window: the dispatch declines, the skipped
    // gather runs once, and the answer is the baseline's, whole.
    let fx = DispatchRace::new();
    let store = fx.store(false, Some(fx.edge_removal()));
    let r = fx.recall(&store, 5, true).await;
    assert!(
        !fx.graph.read().edges().any(|e| e.id == fx.edge.id),
        "premise: the write landed"
    );
    assert_eq!(store.searches(), 1, "the skipped gather ran exactly once");
    assert_eq!(r, baseline);

    // Without a query embedding no vector leg was lost: no gather, no
    // annotation, and the keyword blend answers.
    let fx = DispatchRace::new();
    let store = fx.store(false, Some(fx.edge_removal()));
    let r = fx.recall(&store, 5, false).await;
    assert!(!r.hits.is_empty(), "the blend answered");
    assert!(
        annotation_kinds(&r).is_empty(),
        "no vector leg was lost: {:?}",
        annotation_kinds(&r)
    );
    assert_eq!(store.searches(), 0);
}

/// #263: the re-gather is bounded and answers from the graph as it is once
/// the lock is taken again. A second write that lands during the re-gather
/// (the store's second capability probe, inside the gather, with no graph
/// lock held: the probe takes the write lock) is seen by the second pass:
/// one that gives the anchor its dependent back is answered by traversal,
/// and one that does not leaves the blend, with the vector leg it now has.
/// Either way the vector leg is searched once, never twice, and no
/// `vector_degraded` annotation appears. A re-gather whose vector read fails
/// degrades and says so exactly as the ordinary path does.
#[tokio::test]
async fn a_retried_recall_gathers_once_and_answers_from_the_current_graph() {
    use crate::recall::detail::AnnotationKind;
    use std::sync::atomic::{AtomicUsize, Ordering};

    // Probe 1 (before the first lock) removes the edge; probe 2 (inside the
    // re-gather) runs `second`.
    let racing = |fx: &DispatchRace, second: Box<dyn Fn(&mut Graph) + Send + Sync>| {
        let graph = fx.graph.clone();
        let edge = fx.edge.clone();
        let probes = AtomicUsize::new(0);
        let probe: Box<dyn Fn() + Send + Sync> =
            Box::new(move || match probes.fetch_add(1, Ordering::SeqCst) {
                0 => graph
                    .try_write()
                    .expect(HELD_ACROSS_GATHER)
                    .remove_edge(edge.id)
                    .unwrap(),
                1 => second(&mut graph.try_write().expect(HELD_ACROSS_GATHER)),
                _ => {}
            });
        probe
    };

    // The second write restores the dependent: the second pass dispatches.
    let fx = DispatchRace::new();
    let edge = fx.edge.clone();
    let store = fx.store(
        false,
        Some(racing(
            &fx,
            Box::new(move |g| g.upsert_edge(edge.clone()).unwrap()),
        )),
    );
    let r = fx.recall(&store, 5, true).await;
    assert_eq!(annotation_kinds(&r), [AnnotationKind::Traversal]);
    assert_eq!(
        r.hits.iter().map(|h| h.node_id).collect::<Vec<_>>(),
        [fx.dependent]
    );
    assert_eq!(store.searches(), 1);

    // The second write changes the graph again but restores nothing: it
    // removes the forecast, which the stub's vector read still names first.
    // The second pass declines too and blends from the graph as it is then,
    // with the vector leg it gathered: the forecast is gone from the hits
    // and from the leg's best (a blend on the graph before the second write
    // would return it, at 0.81), and the ledger keeps its vector evidence.
    let fx = DispatchRace::new();
    let forecast = fx.forecast;
    let store = fx.store(
        false,
        Some(racing(
            &fx,
            Box::new(move |g| g.remove_node(forecast).unwrap()),
        )),
    );
    let r = fx.recall(&store, 5, true).await;
    assert!(
        fx.graph.read().node(fx.forecast).is_none(),
        "premise: the second write landed"
    );
    assert_eq!(store.searches(), 1, "one re-gather, never two");
    assert!(
        r.response_annotations.is_empty() && r.warnings.is_empty(),
        "{:?} {:?}",
        r.response_annotations,
        r.warnings
    );
    assert!(
        !r.hits.iter().any(|h| h.node_id == fx.forecast),
        "the blend reads the graph after the second write: {:?}",
        r.hits
    );
    assert_eq!(
        r.legs.get(&fx.edge.source).and_then(|l| l.vector),
        Some(0.64),
        "the ledger keeps the re-gathered vector evidence: {:?}",
        r.legs
    );
    assert_eq!(r.top_legs.vector_cosine, Some(0.64), "{:?}", r.top_legs);
    assert_eq!(confidence_basis(&r), Some("noisy-or-v0"));

    // The re-gather's vector read fails: the leg is lost and the answer
    // says so in the ordinary path's words, keyword-only.
    let fx = DispatchRace::new();
    let store = fx.store(true, Some(fx.edge_removal()));
    let r = fx.recall(&store, 5, true).await;
    assert_eq!(store.searches(), 1);
    assert_eq!(annotation_kinds(&r), [AnnotationKind::VectorDegraded]);
    let text = &r.response_annotations[0].text;
    assert_eq!(
        text,
        "recall: vector leg refused because the embedding contract changed mid-query; \
         results are keyword-only"
    );
    assert!(r.warnings.contains(text), "{:?}", r.warnings);
    assert_eq!(r.top_legs.vector_cosine, None);
    assert_eq!(confidence_basis(&r), Some("keyword-only-v0"));
}

/// #263 on a layer's side of a layered recall (`Route::Layer`), which plans
/// dependency-question dispatches as a text recall does and so reaches the
/// same re-gather: a write in the window between the pre-check and the graph
/// lock makes the dispatch decline, and the layer's answer is the one the
/// same layer recall gives with no pre-check, vector leg included. A failed
/// re-gather read degrades and says so as on the text route.
#[tokio::test]
async fn a_layer_recall_whose_dispatch_declines_runs_the_skipped_vector_leg() {
    use crate::recall::detail::AnnotationKind;

    // No write: the layer answers by traversal with no vector search.
    let fx = DispatchRace::new();
    let store = fx.store(false, None);
    let r = fx.recall_layer(&store).await;
    assert_eq!(
        annotation_kinds(&r),
        [AnnotationKind::Traversal],
        "premise: dispatched"
    );
    assert_eq!(store.searches(), 0, "the dispatch path searches no vectors");

    // The same layer recall with no pre-check: nothing to dispatch to.
    let fx = DispatchRace::new();
    fx.graph.write().remove_edge(fx.edge.id).unwrap();
    let store = fx.store(false, None);
    let baseline = fx.recall_layer(&store).await;
    assert_eq!(store.searches(), 1);
    assert!(
        baseline.response_annotations.is_empty() && baseline.warnings.is_empty(),
        "{:?} {:?}",
        baseline.response_annotations,
        baseline.warnings
    );
    assert!(
        baseline.hits.iter().any(|h| h.node_id == fx.forecast),
        "premise: the vector leg finds the forecast: {:?}",
        baseline.hits
    );
    assert!(baseline.top_legs.vector_cosine.is_some());

    // The write lands in the window: one re-gather, and the baseline whole.
    let fx = DispatchRace::new();
    let store = fx.store(false, Some(fx.edge_removal()));
    let r = fx.recall_layer(&store).await;
    assert!(
        !fx.graph.read().edges().any(|e| e.id == fx.edge.id),
        "premise: the write landed"
    );
    assert_eq!(store.searches(), 1, "the skipped gather ran exactly once");
    assert_eq!(r, baseline);

    // The re-gather's vector read fails: keyword-only, and it says so.
    let fx = DispatchRace::new();
    let store = fx.store(true, Some(fx.edge_removal()));
    let r = fx.recall_layer(&store).await;
    assert_eq!(store.searches(), 1);
    assert_eq!(annotation_kinds(&r), [AnnotationKind::VectorDegraded]);
    assert!(
        r.warnings.contains(&r.response_annotations[0].text),
        "{:?}",
        r.warnings
    );
    assert_eq!(r.top_legs.vector_cosine, None);
}

/// #263: at `top_k = 0` the traversal takes no dependent and cannot answer,
/// so the pre-check no longer plans a dispatch for it (#256 reported one
/// that "did not fire"). A dependency question at `top_k = 0` is an ordinary
/// blend, as every recall at `top_k = 0` is: the gather runs and asks the
/// vector leg for no neighbours, no hit is returned, `vector_cosine` is
/// null, the confidence is keyword-only, and nothing is annotated or warned.
/// It equals the same recall made with no dependent to plan a dispatch for.
#[tokio::test]
async fn a_top_k_zero_dependency_question_is_an_ordinary_blend() {
    let fx = DispatchRace::new();
    let epoch = fx.graph.read().epoch();
    let store = fx.store(false, None);
    let r = fx.recall(&store, 0, true).await;
    assert_eq!(
        fx.graph.read().epoch(),
        epoch,
        "premise: nothing was written"
    );
    assert!(
        r.response_annotations.is_empty() && r.warnings.is_empty(),
        "{:?} {:?}",
        r.response_annotations,
        r.warnings
    );
    assert!(r.hits.is_empty(), "{:?}", r.hits);
    assert_eq!(store.searches(), 1, "the ordinary gather ran");
    assert!(r.top_legs.bm25.is_some(), "{:?}", r.top_legs);
    assert_eq!(r.top_legs.vector_cosine, None);
    assert_eq!(confidence_basis(&r), Some("keyword-only-v0"));

    // The same recall with nothing to dispatch to.
    let fx = DispatchRace::new();
    fx.graph.write().remove_edge(fx.edge.id).unwrap();
    let store = fx.store(false, None);
    assert_eq!(fx.recall(&store, 0, true).await, r);
}

/// #87 through `Daemon::recall_detailed`: the recent leg scores at the
/// calibrated value only when the vector leg runs under a contract with a
/// built-in row and `calibration` is on. Every other case keeps BGE-M3's
/// `RECENT_SCORE`: a contract without a row, `calibration = "off"`, no query
/// embedding, and a vector read that failed.
#[tokio::test]
async fn recent_leg_follows_the_vector_contracts_calibration() {
    use crate::config::RecallWeights;
    use crate::embed::calibration::{self, CalibrationMode};
    use crate::recall::cache::SharedRecallCache;
    use crate::recall::candidates::RECENT_SCORE;

    let eg2 = calibration::BUILTIN[0];
    let eg2_contract = EmbeddingContract {
        kind: eg2.kind.into(),
        model: Some(eg2.model.into()),
        dim: eg2.dim,
    };
    let other = EmbeddingContract {
        kind: "bge_m3".into(),
        model: None,
        dim: 1024,
    };
    let recent_of = |mode: CalibrationMode, contract: Option<EmbeddingContract>, race: bool| async move {
        let (graph, cid) = locked_graph_with_one_concept();
        let config = crate::Config {
            calibration: mode,
            ..crate::Config::default()
        };
        let daemon = Daemon::from_config(graph, &config);
        let query = RecallQuery {
            // No index and no keyword: the recent leg is the only source.
            query: "zzz".into(),
            top_k: 5,
            max_tokens: 500,
            traversal_depth: 0,
        };
        let vector = vec![0.0; contract.as_ref().map_or(1, |c| c.dim)];
        let result = daemon
            .recall_detailed(
                &sid(),
                query,
                &StubVectorStore::new(race),
                contract.as_ref().map(|c| (vector.as_slice(), c)),
                RecallWeights::default(),
                &SharedRecallCache::new(),
            )
            .await;
        result.legs.get(&cid).and_then(|l| l.recent)
    };

    assert_eq!(
        recent_of(CalibrationMode::Builtin, Some(eg2_contract.clone()), false).await,
        Some(eg2.recent_score)
    );
    assert!(eg2.recent_score > RECENT_SCORE);
    for (mode, contract, race) in [
        (CalibrationMode::Off, Some(eg2_contract.clone()), false),
        (CalibrationMode::Builtin, Some(other), false),
        (CalibrationMode::Builtin, None, false),
        (CalibrationMode::Builtin, Some(eg2_contract.clone()), true),
    ] {
        assert_eq!(
            recent_of(mode, contract.clone(), race).await,
            Some(RECENT_SCORE),
            "{mode} {contract:?} race={race}"
        );
    }

    // A recall by an image or a client vector beside text runs the recent
    // leg, but the table was measured on text queries: BGE-M3's value stays.
    let (graph, cid) = locked_graph_with_one_concept();
    let daemon = Daemon::from_config(graph, &crate::Config::default());
    let vector = vec![0.0; eg2.dim];
    let result = daemon
        .recall_by_vector_with(
            &sid(),
            RecallQuery {
                query: "zzz".into(),
                top_k: 5,
                max_tokens: 500,
                traversal_depth: 0,
            },
            crate::store::vector_source::VectorCandidates::from_store(&StubVectorStore::new(false)),
            (&vector, &eg2_contract),
            RecallWeights::default(),
            &SharedRecallCache::new(),
        )
        .await
        .unwrap();
    assert_eq!(
        result.legs.get(&cid).and_then(|l| l.recent),
        Some(RECENT_SCORE)
    );
}

/// #173 through `Daemon::recall_detailed`: `Config::recall_fusion` reaches
/// phase 1 on the text path, with and without a vector leg. The fixture's one
/// concept is a recent-leg-only candidate, so under `max` its relevance is
/// the flat recent score and under `rrf` it is rank 1 of the only active leg
/// (1.0); the final score (daemon share + relevance share) moves with it.
#[tokio::test]
async fn recall_fusion_reaches_phase_one() {
    use crate::config::RecallWeights;
    use crate::embed::calibration;
    use crate::recall::cache::SharedRecallCache;
    use crate::recall::fusion::{FusionKind, RecallFusion};

    let eg2 = calibration::BUILTIN[0];
    let eg2_contract = EmbeddingContract {
        kind: eg2.kind.into(),
        model: Some(eg2.model.into()),
        dim: eg2.dim,
    };
    let score_of = |kind: FusionKind, contract: Option<EmbeddingContract>| async move {
        let (graph, cid) = locked_graph_with_one_concept();
        let config = crate::Config {
            recall_fusion: RecallFusion {
                kind,
                ..RecallFusion::default()
            },
            ..crate::Config::default()
        };
        let daemon = Daemon::from_config(graph, &config);
        let vector = vec![0.0; contract.as_ref().map_or(1, |c| c.dim)];
        let result = daemon
            .recall_detailed(
                &sid(),
                RecallQuery {
                    query: "zzz".into(),
                    top_k: 5,
                    max_tokens: 500,
                    traversal_depth: 0,
                },
                &StubVectorStore::new(false),
                contract.as_ref().map(|c| (vector.as_slice(), c)),
                RecallWeights::default(),
                &SharedRecallCache::new(),
            )
            .await;
        let legs = result.legs.get(&cid).copied().expect("a phase-1 hit");
        assert_eq!(legs.recent_rank, Some(1));
        assert_eq!(legs.rrf, Some(1.0), "rrf is recorded under either kind");
        let hit = result.hits.iter().find(|h| h.node_id == cid).expect("hit");
        (hit.score, legs.recent.expect("recent leg"))
    };
    for contract in [None, Some(eg2_contract)] {
        let (max, recent) = score_of(FusionKind::Max, contract.clone()).await;
        let (rrf, _) = score_of(FusionKind::Rrf, contract.clone()).await;
        let w = RecallWeights::default().w_query;
        assert!(
            (rrf - max - w * (1.0 - recent)).abs() < 1e-9,
            "{contract:?}: max {max}, rrf {rrf}, recent {recent}"
        );
    }
}

/// #19(c) end to end through `Daemon::recall_detailed`: a newer
/// contradiction of the fixture's Canonical "user schema" renders the
/// contradiction line on it, force-includes it, and pulls the contradicting
/// concept into the result (it is not even in the keyword index) with its
/// companion line. Pinned by `fixtures/recall-context-contradiction-golden.txt`.
#[cfg(feature = "fixtures")]
#[tokio::test]
async fn recall_renders_a_contradiction_and_pulls_in_its_source() {
    use crate::config::RecallWeights;
    use crate::daemon::score::rescore;
    use crate::fixtures;
    use crate::recall::cache::SharedRecallCache;

    // After the fixture's last write (2026-08-10T09:55:00Z).
    let now = Timestamp::from_ymd_hms(2026, 8, 10, 10, 30, 0).unwrap();
    let snap = fixtures::load_snapshot("session-rest-api").unwrap();
    let session = SessionId::from("session-rest-api");
    let us = NodeId("f0000000-0000-4000-8000-000000001001".parse().unwrap());
    let mut g = Graph::from_snapshot(snap.clone()).unwrap();
    let tail = g
        .interactions()
        .max_by_key(|i| i.created_at)
        .expect("fixture has interactions")
        .id;
    let declared = now - crate::time::SignedDuration::from_mins(2);
    let ix = NodeId("f0000000-0000-4000-8000-00000000c001".parse().unwrap());
    g.insert_interaction(Interaction {
        event_time: None,
        id: ix,
        session_id: session.clone(),
        agent_id: AgentId::from("agent-c"),
        prompt_text: None,
        previous_id: Some(tail),
        created_at: declared,
    })
    .unwrap();
    let by = NodeId("f0000000-0000-4000-8000-00000000c002".parse().unwrap());
    g.insert_concept(
        Concept {
            id: by,
            session_id: session.clone(),
            content: "accounts replaced the users table".into(),
            canonical_key: "accounts replaced the users table".into(),
            concept_type: ConceptType::Observation,
            origin_interaction: ix,
            origin_agent: AgentId::from("agent-c"),
            created_at: declared,
            access_count: 0,
            last_accessed: None,
            gc_survived: 0,
            canonization_status: CanonizationStatus::None,
            blast_radius: None,
            last_demotion_time: None,
            embedding: None,
            human_confirmed: 0,
            embedding_source: None,
            chunk_group_id: None,
        },
        ix,
    )
    .unwrap();
    g.upsert_edge(Edge {
        event_time: None,
        id: NodeId("f0000000-0000-4000-8000-00000000c003".parse().unwrap()),
        session_id: session.clone(),
        source: by,
        target: us,
        edge_type: EdgeType::Contradicts,
        weight: 1.0,
        reinforcements: 1,
        created_at: declared,
        last_reinforced: declared,
    })
    .unwrap();
    let graph = Arc::new(RwLock::new(g));
    // The fixture's own index: the new concept is not in it.
    let index = Arc::new(RwLock::new(InvertedIndex::from_snapshot(&snap)));
    let daemon = Daemon::new(
        graph.clone(),
        ScoringWeights::default(),
        Duration::from_secs(3600),
    )
    .with_clock(Arc::new(move || now))
    .with_index(index);
    daemon.scores.write().ranked = rescore(&graph.read(), &ScoringWeights::default());
    daemon.scores.write().epoch = graph.read().epoch();
    let hits = crate::daemon::contradiction::insert_contradictions(
        &mut daemon.hot.write(),
        &graph.read(),
        Duration::from_secs(60),
        now,
    );
    assert_eq!(hits.len(), 1, "user schema is contradicted");

    let store = fixtures::load_store("session-rest-api").unwrap();
    let cache = SharedRecallCache::new();
    let query = RecallQuery {
        query: "update user schema".into(),
        top_k: 2,
        max_tokens: 500,
        traversal_depth: 2,
    };
    let result = daemon
        .recall_detailed(
            &session,
            query,
            &store,
            None,
            RecallWeights::default(),
            &cache,
        )
        .await;

    let golden = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/fixtures/recall-context-contradiction-golden.txt"
    ))
    .expect("contradiction golden present");
    assert_eq!(result.context, golden, "context:\n{}", result.context);

    let kinds = |id: NodeId| -> Vec<AnnotationKind> {
        result
            .detailed
            .iter()
            .find(|h| h.node_id == id)
            .map(|h| h.annotations.iter().map(|a| a.kind).collect())
            .unwrap_or_default()
    };
    assert!(kinds(us).contains(&AnnotationKind::Contradiction));
    assert_eq!(kinds(by), vec![AnnotationKind::Contradicts]);
    // Two ranked hits, plus the force-included contradicted hit and its
    // companion, neither of which takes a top_k slot.
    assert_eq!(result.hits.len(), 4);
    assert!(result
        .warnings
        .iter()
        .any(|w| w.starts_with("⚠ Contradicted at") && w.contains("agent-c")));
}

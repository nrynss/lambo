//! Read operations: recall, saints, stats, GC accounting and events, plus the
//! read-access ledger (#30).
//!
//! Reads never take the writers gate (a long recall must not delay
//! shutdown); they are refused after close by `ensure_open`. Recall's order
//! is: `ensure_open`, then the query embedding (only when the vector leg can
//! run; served from the session's query-embedding cache when this exact text
//! was embedded before under this contract, #14), run the daemon's
//! three-phase recall (which takes and releases the graph lock itself, after
//! its own store I/O, and touches the shared recall cache only for one
//! lookup and one insert, #171 B2), then note every returned hit as an
//! access. The access note comes after the pipeline returns and is a leaf
//! lock. Both caches are consulted only after `ensure_open`, so a closed or
//! erased session never answers from either (#23).

#[cfg(all(
    test,
    feature = "embed-fixture",
    any(feature = "store-memory", feature = "store-sqlite")
))]
use std::time::Duration;

use crate::time::{SignedDuration, Timestamp};
use tokio::sync::broadcast;

use super::{CanonicalMemory, GcStats, GcSweepSummary, Memory, MemoryStats, MissingVectors};
use crate::config::Config;
use crate::daemon::RecallPipeline;
use crate::graph::Graph;
use crate::recall::cache::SharedRecallCache;
use crate::recall::format;
use crate::recall::query_cache;
use crate::recall::query_vector::{self, QueryBy};
use crate::store::vector_source::VectorCandidates;
use crate::store::{Capabilities, GraphStore};
use crate::types::{
    tie_break_by_key, CanonizationStatus, DaemonEvent, LamboError, MatchStrategy, NodeId,
    RecallQuery, RecallResult,
};

// Allow twice the hybrid I/O budget for fresh writes before advising repair.
const MISSING_VECTOR_GRACE: SignedDuration = SignedDuration::from_secs(60);

pub(super) fn expects_text_vectors(config: &Config, store: &dyn GraphStore) -> bool {
    config.match_strategy == MatchStrategy::Hybrid
        && store.capabilities().contains(Capabilities::VECTOR_SEARCH)
}

pub(super) fn concept_stats(
    graph: &Graph,
    now: Timestamp,
    expect_vectors: bool,
) -> (usize, usize, Option<MissingVectors>) {
    let mut canonical = 0;
    let mut embedded = 0;
    let mut missing = 0;
    let mut oldest_age_secs = 0;
    for concept in graph.concepts() {
        canonical += usize::from(concept.canonization_status == CanonizationStatus::Canonical);
        if concept.embedding.is_some() {
            embedded += 1;
        } else if expect_vectors && concept.embedding_source.is_none() {
            let age = now.duration_since(concept.created_at);
            if age >= MISSING_VECTOR_GRACE {
                missing += 1;
                oldest_age_secs = oldest_age_secs.max(age.as_secs() as u64);
            }
        }
    }
    let gap = (missing > 0).then_some(MissingVectors {
        count: missing,
        oldest_age_secs,
    });
    (canonical, embedded, gap)
}

impl Memory {
    /// Three-phase recall (spec §8), rendered as the T5.3 context block.
    ///
    /// The query is embedded first — **before** any lock but the session's
    /// short query-embedding cache lock — and only when the store actually
    /// claims `VECTOR_SEARCH`; otherwise the vector leg would be refused anyway
    /// and the embed call would be wasted latency. A query this session
    /// already embedded under its contract reuses that vector (#14). An embed
    /// failure degrades to the keyword + recent legs with a warning on the
    /// result rather than failing the read, and is not cached.
    pub async fn recall(&self, query: RecallQuery) -> Result<RecallResult, LamboError> {
        self.recall_detailed(query).await.map(Into::into)
    }

    /// [`Memory::recall`], keeping the H3 presentation model of the SAME
    /// execution instead of the flattened projection.
    ///
    /// `recall` is now a projection of this, so there is exactly one recall
    /// implementation on the `Memory` surface — no second execution, and no way
    /// for the detailed and flattened views to describe different runs.
    ///
    /// The MCP `lambo_recall` handler calls this so the I1 call ledger can
    /// record final **and** per-leg scores plus the typed warning kinds that
    /// actually rendered. Its response to the client is built from the
    /// projection and is byte-identical to what `recall` produced before.
    pub(crate) async fn recall_detailed(
        &self,
        query: RecallQuery,
    ) -> Result<crate::recall::detail::DetailedRecall, LamboError> {
        self.ensure_open()?;

        // The one source this recall's vector leg reaches candidates through
        // (#27); the query embed is its own step, skipped when the leg cannot
        // run, and served from the session's query-embedding cache on a
        // repeat (#14). After `ensure_open`, so a closed or erased session
        // never answers from the cache (#23).
        let (embedding, warning) = self
            .embed_recall_query(&query.query, self.vector_candidates())
            .await;
        let result = self
            .recall_text_with(query, embedding.as_deref(), warning)
            .await;

        // Issue #30: every hit returned to the caller is an access — cache-
        // served or not, inside the token budget or not (the wire carries every
        // hit's content). Noted after the pipeline released the graph lock;
        // non-concept hits are skipped when the daemon applies the batch.
        self.note_accesses(result.hits.iter().map(|h| h.node_id));
        Ok(result)
    }

    /// The query embedding a text recall searches the vector leg with:
    /// `None` when `vectors` cannot search (no embed call is made), and on
    /// an embed failure, which is returned as the warning line instead of
    /// failing the read. Served from, and stored in, this session's
    /// query-embedding cache (#14). The caller has run `ensure_open`.
    pub(crate) async fn embed_recall_query(
        &self,
        text: &str,
        vectors: VectorCandidates<'_>,
    ) -> (Option<std::sync::Arc<[f32]>>, Option<String>) {
        match query_cache::embed_query_cached(
            &self.query_embeddings,
            vectors,
            self.embedder.as_ref(),
            &self.embedding,
            text,
        )
        .await
        {
            Ok(vector) => (vector, None),
            Err(warning) => (None, Some(warning)),
        }
    }

    /// The text recall pipeline with the query vector already in hand (or
    /// `None`): the body of [`Memory::recall_detailed`] after the embed,
    /// and the caller's own session's side of a layered recall (#33 PR 2).
    /// `warning` (the embed failure, if any) leads the result's warnings.
    /// Notes no accesses: the caller decides which hits were returned.
    pub(crate) async fn recall_text_with(
        &self,
        query: RecallQuery,
        embedding: Option<&[f32]>,
        warning: Option<String>,
    ) -> crate::recall::detail::DetailedRecall {
        let vectors = self.vector_candidates();
        let mut warnings: Vec<String> = warning.into_iter().collect();

        // #171 B2: the recall cache is shared, not held. The pipeline locks
        // it for one lookup and one insert, so concurrent recalls on this
        // session run side by side instead of queueing for the whole recall.
        let mut result = self
            .daemon
            .recall_with(
                &self.session,
                query,
                vectors,
                embedding.map(|vector| (vector, &self.embedding)),
                self.config.recall_weights,
                &self.recall_cache,
            )
            .await;

        warnings.append(&mut result.warnings);
        result.warnings = warnings;
        result
    }

    /// Recall by an image or a client-computed query vector (#22 PR 6),
    /// projected as [`Memory::recall`] is.
    pub async fn recall_by(
        &self,
        query: RecallQuery,
        by: QueryBy<'_>,
    ) -> Result<RecallResult, LamboError> {
        self.recall_by_detailed(query, by).await.map(Into::into)
    }

    /// [`Memory::recall_detailed`] with the vector leg searching by `by`
    /// instead of the query text's embedding (#22 PR 6, design 7 and 12).
    ///
    /// `query.query` is optional here: an empty text means "no text", so
    /// the keyword leg finds nothing and the recent leg is skipped (recent
    /// items say nothing about the image, and their flat score would
    /// outrank true matches); a non-empty text feeds the keyword leg and
    /// keeps the recent leg, as a text recall's blend. A structural
    /// phrasing is not dispatched to traversal (see
    /// `Daemon::recall_by_vector_with`). The vector is
    /// [`query_vector::resolve`]'s: an image embedded with
    /// `Embedder::embed_image` (no prompt prefix), or a client vector whose
    /// declared contract equals this session's live one exactly; both are
    /// normalized.
    ///
    /// Refused with [`LamboError::Config`] when the store has no vector
    /// search (the vector leg is the whole point), and with whatever
    /// [`query_vector::resolve`] refuses; an image embed failure fails the
    /// recall rather than degrading to keyword-only, and so does a failed
    /// vector read ([`LamboError::Store`]): with no text, the other legs
    /// would answer with whatever was derived last. **Nothing is cached**:
    /// the query-embedding cache (#14) is not consulted or filled, and the
    /// pipeline recall cache is not handed over at all (a fresh, discarded
    /// one stands in), so no structure that outlives this call holds the
    /// vector or a digest of the image.
    pub(crate) async fn recall_by_detailed(
        &self,
        query: RecallQuery,
        by: QueryBy<'_>,
    ) -> Result<crate::recall::detail::DetailedRecall, LamboError> {
        self.ensure_open()?;
        let vectors = self.vector_candidates();
        if !vectors.available() {
            return Err(LamboError::Config(
                "a recall by image or by vector needs a store with vector search \
                 (VECTOR_SEARCH): it searches only by the vector"
                    .into(),
            ));
        }
        let vector = query_vector::resolve(by, self.embedder.as_ref(), &self.embedding).await?;
        let uncached = SharedRecallCache::<RecallPipeline>::new();
        let result = self
            .daemon
            .recall_by_vector_with(
                &self.session,
                query,
                vectors,
                (&vector, &self.embedding),
                self.config.recall_weights,
                &uncached,
            )
            .await?;
        self.note_accesses(result.hits.iter().map(|h| h.node_id));
        Ok(result)
    }

    /// The vector-candidate source this session's recall and hybrid derive
    /// are given (#27's caller-side seam): this holder's own graph when the
    /// store's checked read is an exact scan of the same vectors, else the
    /// store (#8, [`VectorCandidates::for_holder`]). The write queue's twin is
    /// `WriteCtx::vector_candidates`, built by the same constructor.
    pub(crate) fn vector_candidates(&self) -> VectorCandidates<'_> {
        VectorCandidates::for_holder(self.store.as_ref(), &self.graph)
    }

    /// The vector-candidate source this session's hybrid derive is given:
    /// [`Self::vector_candidates`]'s, except over a lagging tier, where the
    /// derive's dedupe ranks in this holder's graph (#18 amending #8,
    /// [`VectorCandidates::for_holder_derive`]). The write queue's twin is
    /// `WriteCtx::derive_vector_candidates`.
    pub(crate) fn derive_vector_candidates(&self) -> VectorCandidates<'_> {
        VectorCandidates::for_holder_derive(self.store.as_ref(), &self.graph)
    }

    /// Whether a derive on this session embeds: `Hybrid` matching on a store
    /// with vector search. Only then do the hybrid embedding-context limits
    /// apply (`graph::hybrid::check_embed_context`, #74).
    pub(crate) fn derive_embeds(&self) -> bool {
        self.config.match_strategy == crate::types::MatchStrategy::Hybrid
            && self.derive_vector_candidates().available()
    }

    /// Note that a read returned `ids` to a caller (issue #30). Cheap and
    /// lock-light: one leaf-mutex section, no graph lock, no I/O. The counts
    /// reach the graph — and, through the normal flush, the store — on the
    /// daemon's next cycle, without advancing the mutation epoch.
    ///
    /// Stamped from the wall clock, deliberately **not** from `self.clock`:
    /// that seam is the interaction stamp, and `lambo demo`'s script clock
    /// advances one step per call, so reading it here would shift every later
    /// interaction of the script by each recall it retried. Scoring takes the
    /// later of `created_at` and `last_accessed` as the last touch, so a read
    /// stamped before a scripted `created_at` cannot age a concept.
    ///
    /// A read that completes after [`Memory::close`] took the ledger is not
    /// counted: the ledger is closed then and drops it (see
    /// [`AccessLedger::close`](crate::daemon::access::AccessLedger::close)). "A clean close loses nothing" means nothing
    /// noted before that point.
    pub(crate) fn note_accesses(&self, ids: impl IntoIterator<Item = NodeId>) {
        self.accesses.record(ids, Timestamp::now());
    }

    /// The canonical ("saints") memories — spec §10's `Canonical` nodes.
    ///
    /// A graph scan, deliberately: canonization status lives on the concept and
    /// no store query for it exists or is needed. The graph is the primary tier
    /// (spec §2.1), so it is also the freshest answer.
    ///
    /// Ordered blast-radius descending, then oldest first, then the issue-2
    /// tie-break (canonical key ascending, node id ascending behind it):
    /// total and deterministic, and stable across runs because the tie is
    /// decided by the persisted key, not the per-run id.
    pub fn canonical_memories(&self) -> Vec<CanonicalMemory> {
        let g = self.graph.read();
        let radii = format::blast_radii(&g);
        let mut out: Vec<CanonicalMemory> = g
            .concepts()
            .filter(|c| c.canonization_status == CanonizationStatus::Canonical)
            .map(|c| CanonicalMemory {
                node_id: c.id,
                // What a person reads: an action's key without its order half.
                canonical_key: c.lookup_key().to_string(),
                content: c.content.clone(),
                concept_type: c.concept_type,
                blast_radius: radii.get(&c.id).copied().unwrap_or(0),
                created_at: c.created_at,
                access_count: c.access_count,
            })
            .collect();
        drop(g);
        out.sort_by(|a, b| {
            b.blast_radius
                .cmp(&a.blast_radius)
                .then(a.created_at.cmp(&b.created_at))
                .then(tie_break_by_key(
                    Some(&a.canonical_key),
                    &a.node_id,
                    Some(&b.canonical_key),
                    &b.node_id,
                ))
        });
        out
    }

    /// Session health. `flush_lag`, `log_depth` and `flush_depth` are the spec
    /// §2.4 observable durability bound — the loss window on a writer crash.
    pub fn stats(&self) -> MemoryStats {
        let g = self.graph.read();
        // Read the flush figures under the graph lock: the flush task drains
        // the log and publishes the depth that counts it under the write lock,
        // so reading both here sees the drain whole or not at all, and
        // `log_depth + flush_depth` never under-reports what is not durable.
        let flush = self.flush.stats();
        let concept_count = g.concept_count();
        let (canonical_count, embedded_concepts, missing_vectors) = concept_stats(
            &g,
            self.now(),
            expects_text_vectors(&self.config, self.store.as_ref()),
        );
        let stats = MemoryStats {
            session: self.session.clone(),
            agent: self.agent.clone(),
            flush_lag: flush.lag,
            log_depth: g.log_len(),
            flush_depth: flush.depth,
            dead_lettered: flush.dead_lettered,
            degraded: self.flush.degraded(),
            node_count: g.node_count(),
            edge_count: g.edge_count(),
            concept_count,
            canonical_count,
            embedded_concepts,
            missing_vectors,
            epoch: g.epoch(),
            daemon_cycles: self.daemon.cycles(),
            canonization_cycles: self.canon.cycles(),
            canonization_failures: self.canon.failures(),
        };
        drop(g);
        stats
    }

    /// GC's sweep accounting (issue #29): the durable mark from the graph and
    /// the last sweep this process ran. Read-only; see [`GcStats`].
    pub fn gc_stats(&self) -> GcStats {
        let mark = self.graph.read().gc_mark();
        GcStats {
            last_gc_at: mark.last_gc_at,
            last_gc_epoch: mark.last_gc_epoch,
            last_sweep: self.daemon.last_gc().map(|o| GcSweepSummary {
                trigger: o.trigger,
                collected: o.concepts_collected.len(),
                deferred: o.collections_deferred,
                collection_cap: o.collection_cap,
                cap_bound: o.cap_bound(),
                resources_spared_by_dependents: o.resources_spared_by_dependents,
                survivors_deferred: o.survivors_pending.len(),
            }),
        }
    }

    /// Subscribe to `Conflict` / `Drift` / `Stale` / `HighRisk` / `Canonized`
    /// events (spec §6.1 — events replace callbacks).
    ///
    /// The **first** call returns the receiver subscribed before the daemon was
    /// spawned, so it sees the spec §2.5 warm-up cycle's condition set — on a
    /// resumed session that is the whole restored set, including the demo's
    /// planted `Conflict`, and a receiver created afterwards would miss it
    /// (CONC-3: emission is on transition, so nothing re-publishes for a late
    /// subscriber). Later calls get a fresh subscription from the daemon.
    ///
    /// A dropped receiver is not an error; a lagging one misses messages and
    /// re-syncs rather than blocking the daemon.
    pub fn events(&self) -> broadcast::Receiver<DaemonEvent> {
        if let Some(rx) = self.startup_events.lock().take() {
            return rx;
        }
        self.daemon.events()
    }

    /// #14 test hook: drop this session's cached query embeddings, so the
    /// next recall embeds as if the cache did not exist.
    #[cfg(all(test, feature = "store-memory", feature = "embed-fixture"))]
    pub(crate) fn clear_query_embeddings(&self) {
        self.query_embeddings.lock().clear();
    }

    /// Issue #30 test hook: read accesses noted but not yet applied by the
    /// daemon. Lets a test assert the premise "the daemon has NOT applied
    /// these" right before a `close`, so the test exercises close's own apply
    /// rather than racing the daemon. Test-only, gated like the hook above.
    #[cfg(all(test, feature = "store-memory", feature = "embed-fixture"))]
    pub(crate) fn unapplied_accesses(&self) -> usize {
        self.accesses.pending()
    }

    /// Issue #30 test hook: wait until the daemon has rescored the current
    /// epoch and has no cycle left to run (a wake that arrived mid-cycle leaves
    /// one stored permit, so "settled" means the cycle count stopped moving).
    /// With a long `daemon_tick_interval` nothing runs a cycle after this
    /// until something wakes the daemon again — and reads never do.
    ///
    /// #22 PR 3's AC3 on SQLite uses it too, so a fresh image concept is in
    /// the daemon's score table before its rank is asserted.
    #[cfg(all(
        test,
        feature = "embed-fixture",
        any(feature = "store-memory", feature = "store-sqlite")
    ))]
    pub(crate) async fn settle_daemon(&self) {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let cycles = self.daemon.cycles();
                tokio::time::sleep(Duration::from_millis(20)).await;
                if self.daemon.cycles() == cycles
                    && self.daemon.scores().epoch == self.graph.read().epoch()
                {
                    return;
                }
                if self.daemon.scores().epoch != self.graph.read().epoch() {
                    self.daemon.wake();
                }
            }
        })
        .await
        .expect("the daemon settles within 10 s");
    }

    /// Test hook: the daemon's current score table, for a test that must
    /// show which concepts are scored (and how) before asserting a rank.
    /// Its one caller is the SQLite graded-stall test.
    #[cfg(all(test, feature = "embed-fixture", feature = "store-sqlite"))]
    pub(crate) fn daemon_scores_for_test(&self) -> crate::types::ScoreTable {
        self.daemon.scores()
    }
}

use super::*;
use crate::store::{GraphStore, MemoryStore};
use crate::types::{Mutation, MutationBatch};

async fn store_from_graph(graph: &Graph) -> MemoryStore {
    let store = MemoryStore::new();
    let snap = graph.snapshot();
    let mut batch = MutationBatch::new();
    for i in snap.interactions {
        batch.push(Mutation::UpsertNode {
            node: Node::Interaction(i),
        });
    }
    for c in snap.concepts {
        batch.push(Mutation::UpsertNode {
            node: Node::Concept(c),
        });
    }
    for e in snap.edges {
        batch.push(Mutation::UpsertEdge { edge: e });
    }
    store.flush(&batch, None).await.unwrap();
    store
}

fn channel() -> (EventSender, tokio::sync::broadcast::Receiver<DaemonEvent>) {
    crate::daemon::events::event_channel()
}

fn drain_canonized(
    rx: &mut tokio::sync::broadcast::Receiver<DaemonEvent>,
) -> Vec<CanonizationEvent> {
    let mut out = Vec::new();
    loop {
        match rx.try_recv() {
            Ok(DaemonEvent::Canonized { event }) => out.push(event),
            Ok(other) => panic!("unexpected event {other:?}"),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty) => break,
            Err(e) => panic!("recv error {e:?}"),
        }
    }
    out
}

fn edge(id: u64, src: u64, tgt: u64, at: Timestamp) -> Edge {
    Edge {
        event_time: None,
        id: eid(id),
        session_id: sid(),
        source: nid(src),
        target: nid(tgt),
        edge_type: EdgeType::Dependency,
        weight: 1.0,
        reinforcements: 1,
        created_at: at,
        last_reinforced: at,
    }
}

/// `n` `Hierarchical` children of `hub`, its dependents (#36), so
/// `blast_radius(hub) == n`. The children originate round-robin in
/// interactions 2, 3 and 4 (created here when missing, at `ts()`, so the
/// session extent stays a single point), which gives a hub with three or
/// more children Stage 2 support from interactions other than its own: the
/// Stage 3 verdict re-checks Stage 2 since #36.
fn attach_blast(graph: &mut Graph, hub: u64, n: u64, first_dep: u64) {
    let at = ts();
    for k in 2..=4u64 {
        if graph.node(iid(k)).is_none() {
            graph
                .insert_interaction(interaction(k, Some(k - 1), at))
                .unwrap();
        }
    }
    for i in 0..n {
        let dep = first_dep + i;
        let origin = 2 + i % 3;
        graph
            .insert_concept(
                concept(dep, origin, 0, CanonizationStatus::None),
                iid(origin),
            )
            .unwrap();
        let mut child = edge(dep, hub, dep, at);
        child.edge_type = EdgeType::Hierarchical;
        graph.upsert_edge(child).unwrap();
    }
}

#[tokio::test]
async fn failed_apply_does_not_record_or_emit() {
    let mut g = Graph::new(sid());
    g.insert_interaction(interaction(1, None, ts())).unwrap();
    g.insert_concept(concept(10, 1, 0, CanonizationStatus::None), iid(1))
        .unwrap();
    let store = store_from_graph(&g).await;
    let (tx, mut rx) = channel();

    let bad = CanonizationEvent {
        id: NodeId::new(),
        session_id: sid(),
        node_id: nid(10),
        from_status: CanonizationStatus::Venerable,
        to_status: CanonizationStatus::Canonical,
        blast_radius: Some(8),
        last_demotion_time: None,
        occurred_at: ts(),
        reason: None,
    };
    let err = commit_transition(&mut g, &tx, bad).unwrap_err();
    assert!(
        err.to_string().contains("current status"),
        "fabricated apply must fail: {err}"
    );
    assert_eq!(status_of(&g, nid(10)), CanonizationStatus::None);
    assert!(g.canonization_events().is_empty());
    assert!(store
        .load_session(&sid())
        .await
        .unwrap()
        .canonization_events
        .is_empty());
    assert!(
        drain_canonized(&mut rx).is_empty(),
        "failed apply must not emit"
    );
}

#[tokio::test]
async fn one_hop_per_cycle_none_with_stage2_evidence_becomes_candidate() {
    // The hub clears Stage 1 on evidence (three other dependent
    // interactions) and also has Stage 2 evidence. The first cycle must
    // stop at Candidate.
    let mut g = Graph::new(sid());
    let at = ts();
    g.insert_interaction(interaction(1, None, at)).unwrap();
    g.insert_interaction(interaction(
        2,
        Some(1),
        at + crate::time::SignedDuration::from_secs(20),
    ))
    .unwrap();
    g.insert_interaction(interaction(
        3,
        Some(2),
        at + crate::time::SignedDuration::from_secs(40),
    ))
    .unwrap();
    g.insert_interaction(interaction(
        4,
        Some(3),
        at + crate::time::SignedDuration::from_secs(80),
    ))
    .unwrap();

    for id in 1..=19u64 {
        g.insert_concept(concept(id, 1, 5, CanonizationStatus::None), iid(1))
            .unwrap();
    }
    // The hub's own origin (4) is not support for it (#36).
    g.insert_concept(concept(20, 4, 5, CanonizationStatus::None), iid(4))
        .unwrap();
    // Distinct origins 1/2/3 covering 40/80 = 0.5 of the session.
    g.insert_concept(concept(31, 1, 0, CanonizationStatus::None), iid(1))
        .unwrap();
    g.insert_concept(concept(32, 2, 0, CanonizationStatus::None), iid(2))
        .unwrap();
    g.insert_concept(concept(33, 3, 0, CanonizationStatus::None), iid(3))
        .unwrap();
    g.upsert_edge(edge(1, 31, 20, at)).unwrap();
    g.upsert_edge(edge(
        2,
        32,
        20,
        at + crate::time::SignedDuration::from_secs(20),
    ))
    .unwrap();
    g.upsert_edge(edge(
        3,
        33,
        20,
        at + crate::time::SignedDuration::from_secs(40),
    ))
    .unwrap();

    let store = store_from_graph(&g).await;
    let g = RwLock::new(g);
    assert!(
        stage2_passes(&store, &sid(), nid(20), Duration::ZERO, Timestamp::now())
            .await
            .unwrap(),
        "fixture premise: hub must clear Stage 2"
    );

    let mut pairs: Vec<(u64, f64)> = (1..=19).map(|i| (i, 0.1)).collect();
    pairs.push((20, 1.0));
    let scores = table(&pairs);
    let (tx, mut rx) = channel();
    let mut ev = Evaluator::new();
    // Evaluated after the last interaction (80 s in), so every dependent
    // origin is aged (#36 PR 3: Stage 1 ages its evidence like Stage 2).
    let at = ts() + crate::time::SignedDuration::from_secs(120);
    g.write().replay_producing = true;
    let skipped = eval_cycle(&mut ev, &g, &store, &scores, &tx, &params(), at)
        .await
        .unwrap();
    assert!(
        skipped.is_empty(),
        "active replay must not emit a durable transition"
    );
    assert!(g.read().canonization_events().is_empty());
    assert!(store
        .load_session(&sid())
        .await
        .unwrap()
        .canonization_events
        .is_empty());
    g.write().replay_producing = false;

    let outcome = eval_cycle(&mut ev, &g, &store, &scores, &tx, &params(), at)
        .await
        .unwrap();

    assert_eq!(status_of(&g.read(), nid(20)), CanonizationStatus::Candidate);
    let hops: Vec<_> = outcome
        .transitions()
        .filter(|e| e.node_id == nid(20))
        .map(|e| (e.from_status, e.to_status))
        .collect();
    assert_eq!(
        hops,
        vec![(CanonizationStatus::None, CanonizationStatus::Candidate)],
        "Stage 2 evidence must not skip a stage in one tick: {hops:?}"
    );
    assert_eq!(g.read().canonization_events().len(), 1);
    assert_eq!(drain_canonized(&mut rx).len(), 1);
}
// -------------------------------------------------------------------
// #36 PR 3 — Solo's band caps the ladder; the evidence gates every hop
// -------------------------------------------------------------------

/// A Solo hub whose band clears the bar but whose evidence does not:
/// Entity with one extra `Derives` turn (one recurrence session) and
/// `confirmed` human confirmations, `status`, origin `i1`. Interactions
/// 1 and 2 are an hour and two back.
fn solo_band_only_graph(status: CanonizationStatus, confirmed: i32) -> (Graph, NodeId) {
    let mut g = Graph::new(sid());
    let mut prev = None;
    for n in 1..=2u64 {
        let mut turn = interaction(n, prev, ts());
        turn.event_time = Some((ts() - crate::time::SignedDuration::from_hours(n as i64)).into());
        g.insert_interaction(turn).unwrap();
        prev = Some(n);
    }
    let mut hub = concept(10, 1, 0, status);
    hub.concept_type = ConceptType::Entity;
    hub.human_confirmed = confirmed;
    let hub_id = hub.id;
    g.insert_concept(hub, iid(1)).unwrap();
    g.upsert_edge(Edge {
        id: eid(2),
        session_id: sid(),
        source: iid(2),
        target: hub_id,
        edge_type: EdgeType::Derives,
        weight: 0.9,
        reinforcements: 1,
        created_at: ts(),
        last_reinforced: ts(),
        event_time: Some((ts() - crate::time::SignedDuration::from_hours(2)).into()),
    })
    .unwrap();
    (g, hub_id)
}

fn solo_params() -> EvalParams {
    EvalParams {
        promotion_policy: PromotionPolicy::Solo,
        ..params()
    }
}

/// Design test: Solo cannot bypass Stage 2. The Candidate's band is
/// Venerable ((1 + 4) × 1.2 = 6.0) but it has no dependents, so Stage 2
/// fails and the hop is refused. Given three children from three other
/// interactions (Stage 2 holds), the same Candidate climbs.
///
/// Mutation: apply's Stage 2 loop asking the policy without first requiring
/// the verdict (the pre-PR 3 bypass) → red.
#[tokio::test]
async fn solo_cannot_bypass_stage_2_on_its_band() {
    let (g, hub_id) = solo_band_only_graph(CanonizationStatus::Candidate, 1);
    let store = store_from_graph(&g).await;
    assert!(
        !stage2_passes(&store, &sid(), hub_id, Duration::ZERO, ts())
            .await
            .unwrap(),
        "fixture premise: no dependents, no Stage 2"
    );
    let g = RwLock::new(g);
    let (tx, _rx) = channel();
    let outcome = eval_cycle(
        &mut Evaluator::new(),
        &g,
        &store,
        &table(&[]),
        &tx,
        &solo_params(),
        ts(),
    )
    .await
    .unwrap();
    assert_eq!(status_of(&g.read(), hub_id), CanonizationStatus::Candidate);
    assert!(outcome.promotions.is_empty(), "{:?}", outcome.promotions);

    let (mut g, hub_id) = solo_band_only_graph(CanonizationStatus::Candidate, 1);
    attach_blast(&mut g, 10, 3, 300);
    let store = store_from_graph(&g).await;
    let g = RwLock::new(g);
    eval_cycle(
        &mut Evaluator::new(),
        &g,
        &store,
        &table(&[]),
        &tx,
        &solo_params(),
        ts(),
    )
    .await
    .unwrap();
    assert_eq!(status_of(&g.read(), hub_id), CanonizationStatus::Venerable);
}

/// #300 review: Solo's admission reads writer attribution, and a cycle
/// resolves it once, from the evaluator's epoch-cached timeline, however
/// many members the rings hold. The Candidate is asked about at gather (its
/// Stage 1 score and its Stage 2 ring slot) and again at apply; resolving
/// per call built the timeline three times here, once under the write guard.
/// A second cycle on an unchanged graph builds nothing.
#[tokio::test]
async fn a_solo_cycle_resolves_writers_once() {
    use crate::daemon::conflict::TIMELINE_BUILDS;
    let builds = || TIMELINE_BUILDS.with(|n| n.get());
    let (mut g, hub_id) = solo_band_only_graph(CanonizationStatus::Candidate, 1);
    attach_blast(&mut g, 10, 3, 300);
    let store = store_from_graph(&g).await;
    let g = RwLock::new(g);
    let (tx, _rx) = channel();
    let mut ev = Evaluator::new();
    let before = builds();
    eval_cycle(&mut ev, &g, &store, &table(&[]), &tx, &solo_params(), ts())
        .await
        .unwrap();
    assert_eq!(status_of(&g.read(), hub_id), CanonizationStatus::Venerable);
    assert_eq!(builds() - before, 1, "one timeline for the whole cycle");

    // The next cycle sees the promotion's epoch and resolves once more; it
    // commits nothing (three dependents are no Stage 3), so the one after
    // reads the cached timeline.
    eval_cycle(&mut ev, &g, &store, &table(&[]), &tx, &solo_params(), ts())
        .await
        .unwrap();
    let epoch = g.read().epoch();
    let before = builds();
    eval_cycle(&mut ev, &g, &store, &table(&[]), &tx, &solo_params(), ts())
        .await
        .unwrap();
    assert_eq!(
        g.read().epoch(),
        epoch,
        "fixture premise: nothing committed"
    );
    assert_eq!(builds() - before, 0, "unchanged graph: the cached timeline");
}

/// #300 re-review: Swarm reads no writers, so a Swarm cycle with
/// supersession off (the default) resolves no writer timeline, as before
/// #300, however many Candidates and Venerables it asks about.
#[tokio::test]
async fn a_swarm_cycle_resolves_no_writers() {
    use crate::daemon::conflict::TIMELINE_BUILDS;
    let builds = || TIMELINE_BUILDS.with(|n| n.get());
    let (mut g, hub_id) = solo_band_only_graph(CanonizationStatus::Candidate, 1);
    attach_blast(&mut g, 10, 3, 300);
    let store = store_from_graph(&g).await;
    let g = RwLock::new(g);
    let (tx, _rx) = channel();
    let p = params();
    assert_eq!(p.promotion_policy, PromotionPolicy::Swarm);
    assert!(!p.supersede, "the default");
    let mut ev = Evaluator::new();
    let before = builds();
    for _ in 0..2 {
        eval_cycle(&mut ev, &g, &store, &table(&[]), &tx, &p, ts())
            .await
            .unwrap();
    }
    assert_eq!(status_of(&g.read(), hub_id), CanonizationStatus::Venerable);
    assert_eq!(builds() - before, 0);
}

/// Design test: Solo cannot bypass Stage 3. A Venerable in the Canonical
/// band ((1 + 8) × 1.2 = 10.8) with no dependents stays Venerable.
#[tokio::test]
async fn solo_cannot_bypass_stage_3_on_its_band() {
    let (g, hub_id) = solo_band_only_graph(CanonizationStatus::Venerable, 2);
    let store = store_from_graph(&g).await;
    let g = RwLock::new(g);
    let (tx, _rx) = channel();
    let outcome = eval_cycle(
        &mut Evaluator::new(),
        &g,
        &store,
        &table(&[]),
        &tx,
        &solo_params(),
        ts(),
    )
    .await
    .unwrap();
    assert_eq!(status_of(&g.read(), hub_id), CanonizationStatus::Venerable);
    assert!(outcome.promotions.is_empty(), "{:?}", outcome.promotions);
}

/// Design test: Solo cannot bypass the re-promotion cooldown. A Venerable
/// in the Canonical band with real Stage 2 and Stage 3 evidence, demoted a
/// minute ago, waits out the 300 s cooldown and then promotes.
#[tokio::test]
async fn solo_cannot_bypass_the_repromotion_cooldown() {
    let (mut g, hub_id) = solo_band_only_graph(CanonizationStatus::Venerable, 2);
    attach_blast(&mut g, 10, 6, 300);
    let mut hub = match g.node(hub_id) {
        Some(Node::Concept(c)) => c.clone(),
        _ => unreachable!(),
    };
    hub.last_demotion_time = Some(ts() - crate::time::SignedDuration::from_secs(60));
    g.insert_concept(hub, iid(1)).unwrap();
    let store = store_from_graph(&g).await;
    // Inspect explains the stall by the cooldown, and nothing else.
    let inputs = crate::canon::admission_inputs(&g, hub_id, &solo_params(), ts()).unwrap();
    let why = crate::canon::explain_admission(&store, &sid(), &inputs, &solo_params(), ts())
        .await
        .unwrap();
    assert!(!why.eligible);
    assert_eq!(why.reasons.len(), 1, "{:?}", why.reasons);
    assert!(
        why.reasons[0].contains("240s of the re-promotion cooldown left"),
        "{:?}",
        why.reasons
    );
    let g = RwLock::new(g);
    let (tx, _rx) = channel();
    let mut ev = Evaluator::new();
    let outcome = eval_cycle(&mut ev, &g, &store, &table(&[]), &tx, &solo_params(), ts())
        .await
        .unwrap();
    assert_eq!(status_of(&g.read(), hub_id), CanonizationStatus::Venerable);
    assert!(
        outcome.promotions.is_empty(),
        "cooling node must not climb: {:?}",
        outcome.promotions
    );
    let later = ts() + crate::time::SignedDuration::from_secs(300);
    eval_cycle(&mut ev, &g, &store, &table(&[]), &tx, &solo_params(), later)
        .await
        .unwrap();
    assert_eq!(status_of(&g.read(), hub_id), CanonizationStatus::Canonical);
}

#[tokio::test]
async fn budget_demotes_lowest_blast_and_records_demotion() {
    let mut g = Graph::new(sid());
    g.insert_interaction(interaction(1, None, ts())).unwrap();

    let mut high = concept(10, 1, 5, CanonizationStatus::Canonical);
    high.blast_radius = Some(8);
    g.insert_concept(high, iid(1)).unwrap();
    attach_blast(&mut g, 10, 8, 100);

    let mut low = concept(11, 1, 5, CanonizationStatus::Canonical);
    low.blast_radius = Some(1);
    g.insert_concept(low, iid(1)).unwrap();
    attach_blast(&mut g, 11, 1, 200);

    let store = store_from_graph(&g).await;
    let g = RwLock::new(g);
    assert_eq!(
        store
            .blast_radius(&sid(), nid(10), Duration::ZERO, Timestamp::now())
            .await
            .unwrap(),
        8
    );
    assert_eq!(
        store
            .blast_radius(&sid(), nid(11), Duration::ZERO, Timestamp::now())
            .await
            .unwrap(),
        1
    );

    let mut p = params();
    p.max_canonical_nodes = 1;
    let (tx, mut rx) = channel();
    let mut ev = Evaluator::new();
    let now = ts();
    let outcome = eval_cycle(&mut ev, &g, &store, &table(&[]), &tx, &p, now)
        .await
        .unwrap();

    assert_eq!(status_of(&g.read(), nid(10)), CanonizationStatus::Canonical);
    assert_eq!(status_of(&g.read(), nid(11)), CanonizationStatus::None);
    match g.read().node(nid(11)) {
        Some(Node::Concept(c)) => {
            assert_eq!(c.blast_radius, None);
            assert_eq!(c.last_demotion_time, Some(now));
        }
        other => panic!("low-blast hub must remain a concept, got {other:?}"),
    }

    assert_eq!(outcome.demotions.len(), 1);
    let d = &outcome.demotions[0];
    assert_eq!(d.node_id, nid(11));
    assert_eq!(d.from_status, CanonizationStatus::Canonical);
    assert_eq!(d.to_status, CanonizationStatus::None);
    assert_eq!(d.blast_radius, None);
    assert_eq!(d.last_demotion_time, Some(now));

    let store_snap = store.load_session(&sid()).await.unwrap();
    let graph_events = g.read().canonization_events().to_vec();
    let recorded: Vec<_> = graph_events
        .iter()
        .chain(store_snap.canonization_events.iter())
        .filter(|e| e.to_status == CanonizationStatus::None)
        .collect();
    assert_eq!(recorded.len(), 2, "graph + store each record the demotion");
    assert_eq!(drain_canonized(&mut rx).len(), 1);
}

#[tokio::test]
async fn stage3_batch_is_capped_and_round_robins_score_desc() {
    let mut g = Graph::new(sid());
    g.insert_interaction(interaction(1, None, ts())).unwrap();
    // 55 Venerable, NodeId order = 1..=55.
    for id in 1..=55u64 {
        g.insert_concept(concept(id, 1, 0, CanonizationStatus::Venerable), iid(1))
            .unwrap();
    }
    let store = store_from_graph(&g).await;
    let g = RwLock::new(g);
    // Higher id → higher score, so score-desc of window 1..=50 starts at 50.
    let pairs: Vec<(u64, f64)> = (1..=55).map(|i| (i, i as f64)).collect();
    let scores = table(&pairs);
    let mut p = params();
    p.batch_size = 50;
    p.max_canonical_nodes = 10_000;
    let (tx, _rx) = channel();
    let mut ev = Evaluator::new();

    let first = eval_cycle(&mut ev, &g, &store, &scores, &tx, &p, ts())
        .await
        .unwrap();
    assert_eq!(
        first.stage3_batch.len(),
        50,
        "first cycle considers at most 50"
    );
    assert_eq!(
        first.stage3_batch[0],
        nid(50),
        "score-desc within the NodeId window 1..=50"
    );
    let first_set: HashSet<NodeId> = first.stage3_batch.iter().copied().collect();
    assert!(first_set.contains(&nid(1)) && first_set.contains(&nid(50)));
    assert!(
        !first_set.contains(&nid(51)),
        "id 51 is past the first window: {:?}",
        first.stage3_batch
    );
    assert_eq!(ev.stage3_cursor(), Some(nid(50)));

    let second = eval_cycle(&mut ev, &g, &store, &scores, &tx, &p, ts())
        .await
        .unwrap();
    assert_eq!(second.stage3_batch.len(), 50);
    let second_set: HashSet<NodeId> = second.stage3_batch.iter().copied().collect();
    assert_ne!(
        first_set, second_set,
        "second cycle must be a different window"
    );
    assert!(
        second_set.contains(&nid(51)) && second_set.contains(&nid(55)),
        "round-robin must reach the tail: {:?}",
        second.stage3_batch
    );
    // Window is 51..=55 + 1..=45; max score in that set is 55.
    assert_eq!(second.stage3_batch[0], nid(55));
    assert_eq!(ev.stage3_cursor(), Some(nid(45)));
}

/// `MemoryStore` with an injectable fault, so the cycle's
/// store-facing phases can be exercised (previously unasserted).
/// Everything else delegates.
struct FaultyStore {
    inner: MemoryStore,
    /// Phase 4 — the durable audit write.
    fail_record: bool,
    /// Phase 2 — Stage 2's span query.
    fail_span: bool,
    /// #36 PR 2: answer the window-aware span as a store that
    /// never implemented it does (the trait default's `Capability`).
    no_window: bool,
    /// Window-aware span calls received.
    window_calls: std::sync::atomic::AtomicUsize,
}

impl FaultyStore {
    fn record_fails(inner: MemoryStore) -> Self {
        Self {
            fail_record: true,
            ..Self::healthy(inner)
        }
    }

    fn span_fails(inner: MemoryStore) -> Self {
        Self {
            fail_span: true,
            ..Self::healthy(inner)
        }
    }

    fn without_window(inner: MemoryStore) -> Self {
        Self {
            no_window: true,
            ..Self::healthy(inner)
        }
    }

    fn healthy(inner: MemoryStore) -> Self {
        Self {
            inner,
            fail_record: false,
            fail_span: false,
            no_window: false,
            window_calls: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn window_calls(&self) -> usize {
        self.window_calls.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl GraphStore for FaultyStore {
    async fn init_schema(&self) -> Result<(), crate::types::StoreError> {
        self.inner.init_schema().await
    }
    fn capabilities(&self) -> crate::store::Capabilities {
        self.inner.capabilities()
    }
    async fn flush(
        &self,
        batch: &MutationBatch,
        token: Option<u64>,
    ) -> Result<(), crate::types::StoreError> {
        self.inner.flush(batch, token).await
    }
    async fn load_session(
        &self,
        session: &SessionId,
    ) -> Result<crate::types::GraphSnapshot, crate::types::StoreError> {
        self.inner.load_session(session).await
    }
    async fn keyword_candidates(
        &self,
        session: &SessionId,
        tokens: &[String],
        limit: usize,
    ) -> Result<Vec<Scored<NodeId>>, crate::types::StoreError> {
        self.inner.keyword_candidates(session, tokens, limit).await
    }
    async fn vector_candidates(
        &self,
        session: &SessionId,
        embedding: &[f32],
        limit: usize,
    ) -> Result<Vec<Scored<NodeId>>, crate::types::StoreError> {
        self.inner
            .vector_candidates(session, embedding, limit)
            .await
    }
    async fn vector_candidates_checked(
        &self,
        session: &SessionId,
        embedding: &[f32],
        expected_contract: &crate::types::EmbeddingContract,
        limit: usize,
    ) -> Result<Vec<Scored<NodeId>>, crate::types::StoreError> {
        self.inner
            .vector_candidates_checked(session, embedding, expected_contract, limit)
            .await
    }
    async fn blast_radius(
        &self,
        session: &SessionId,
        node: NodeId,
        min_edge_age: Duration,
        now: Timestamp,
    ) -> Result<u64, crate::types::StoreError> {
        self.inner
            .blast_radius(session, node, min_edge_age, now)
            .await
    }
    async fn interaction_span(
        &self,
        session: &SessionId,
        node: NodeId,
        min_age: Duration,
        now: Timestamp,
    ) -> Result<crate::types::InteractionSpan, crate::types::StoreError> {
        if self.fail_span {
            return Err(StoreError::Backend("interaction_span is down".into()));
        }
        self.inner
            .interaction_span(session, node, min_age, now)
            .await
    }
    async fn interaction_span_with_window(
        &self,
        session: &SessionId,
        node: NodeId,
        min_age: Duration,
        now: Timestamp,
        window: Duration,
    ) -> Result<crate::types::InteractionSpan, crate::types::StoreError> {
        self.window_calls
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if self.fail_span {
            return Err(StoreError::Backend("interaction_span is down".into()));
        }
        if self.no_window {
            return Err(StoreError::Capability(
                "capped interaction-span coverage".into(),
            ));
        }
        self.inner
            .interaction_span_with_window(session, node, min_age, now, window)
            .await
    }
    async fn record_canonization(
        &self,
        event: &CanonizationEvent,
        token: Option<u64>,
    ) -> Result<(), crate::types::StoreError> {
        if self.fail_record {
            return Err(StoreError::Backend("record_canonization is down".into()));
        }
        self.inner.record_canonization(event, token).await
    }
}

/// The graph apply is the commit point. A `record_canonization`
/// failure mid-cycle must not lose the `DaemonEvent::Canonized` (the
/// old order emitted only *after* the durable write, so a store hiccup
/// dropped the event forever — the flush replay re-records the row but
/// publishes nothing), and must not discard the `EvalOutcome` naming
/// the hops the graph has already committed.
///
/// Realistic trigger: `NotFound` for a concept the flush loop has not
/// persisted yet — the graph runs ahead of the store by one flush
/// interval by design.
#[tokio::test]
async fn record_failure_keeps_the_emitted_event_and_the_partial_outcome() {
    let mut g = Graph::new(sid());
    g.insert_interaction(interaction(1, None, ts())).unwrap();
    for id in 1..=20u64 {
        g.insert_concept(concept(id, 1, 5, CanonizationStatus::None), iid(1))
            .unwrap();
    }
    admit_on_evidence(&mut g, 20);
    let store = FaultyStore::record_fails(store_from_graph(&g).await);
    let g = RwLock::new(g);
    let mut pairs: Vec<(u64, f64)> = (1..=19).map(|i| (i, 0.1)).collect();
    pairs.push((20, 1.0));
    let (tx, mut rx) = channel();
    let mut ev = Evaluator::new();

    let err = eval_cycle(&mut ev, &g, &store, &table(&pairs), &tx, &params(), ts())
        .await
        .unwrap_err();
    assert!(
        err.source
            .to_string()
            .contains("record_canonization is down"),
        "the store error must surface: {err}"
    );
    assert_eq!(
        err.outcome
            .transitions()
            .map(|e| (e.node_id, e.to_status))
            .collect::<Vec<_>>(),
        vec![(nid(20), CanonizationStatus::Candidate)],
        "the partial outcome must name the hop the graph committed"
    );
    assert_eq!(
        status_of(&g.read(), nid(20)),
        CanonizationStatus::Candidate,
        "the graph apply is the commit point; it stands"
    );
    assert_eq!(
        g.read().canonization_events().len(),
        1,
        "the in-graph audit carries the hop"
    );
    let emitted = drain_canonized(&mut rx);
    assert_eq!(
        emitted.len(),
        1,
        "the Canonized event must survive a failed durable write"
    );
    assert_eq!(emitted[0].node_id, nid(20));
    // And the write-behind log still carries it to the store later.
    assert!(!g.write().drain_log().is_empty());
}

/// A phase-2 store fault must not hold back Stage 1, which
/// needs no verdict at all.
///
/// `verdicts()` issues every Stage-2/Stage-3 query before anything
/// commits — that atomicity is deliberate — but it also meant a single
/// failing `interaction_span` returned an EvalError with an *empty*
/// outcome, stalling progression at the first stage for as long as the
/// store was unhealthy. The Stage-1 hop must commit, emit, and appear
/// in the partial outcome; Stages 2/3 must be dropped whole rather
/// than guessed at.
#[tokio::test]
async fn store_fault_still_lands_the_io_free_stage_1_hops() {
    let mut g = Graph::new(sid());
    g.insert_interaction(interaction(1, None, ts())).unwrap();
    for id in 1..=20u64 {
        g.insert_concept(concept(id, 1, 5, CanonizationStatus::None), iid(1))
            .unwrap();
    }
    admit_on_evidence(&mut g, 20);
    // One pre-existing Candidate, so Stage 2 has a window member and
    // the cycle actually reaches the failing query.
    g.insert_concept(concept(21, 1, 5, CanonizationStatus::Candidate), iid(1))
        .unwrap();
    let store = FaultyStore::span_fails(store_from_graph(&g).await);
    let g = RwLock::new(g);
    let mut pairs: Vec<(u64, f64)> = (1..=19).map(|i| (i, 0.1)).collect();
    pairs.push((20, 1.0));
    pairs.push((21, 0.1));
    let (tx, mut rx) = channel();
    let mut ev = Evaluator::new();

    let err = eval_cycle(&mut ev, &g, &store, &table(&pairs), &tx, &params(), ts())
        .await
        .unwrap_err();
    assert!(
        err.source.to_string().contains("interaction_span is down"),
        "the store error must still surface: {err}"
    );
    assert_eq!(
        err.outcome
            .transitions()
            .map(|e| (e.node_id, e.to_status))
            .collect::<Vec<_>>(),
        vec![(nid(20), CanonizationStatus::Candidate)],
        "the I/O-free Stage-1 hop must land and be reported"
    );
    assert_eq!(status_of(&g.read(), nid(20)), CanonizationStatus::Candidate);
    assert_eq!(
        status_of(&g.read(), nid(21)),
        CanonizationStatus::Candidate,
        "Stage 2 had no verdict, so it must not have run"
    );
    assert!(
        err.outcome.stage3_batch.is_empty(),
        "Stage 3 was dropped whole: {:?}",
        err.outcome.stage3_batch
    );
    let emitted = drain_canonized(&mut rx);
    assert_eq!(emitted.len(), 1, "the commit point still emits");
    assert_eq!(emitted[0].node_id, nid(20));
    // Phase 4 was skipped (the store is what failed); the write-behind
    // log is what carries the hop to it.
    assert!(!g.write().drain_log().is_empty());
}

/// Graph carrying only `hubs` (as Venerable) plus the seed
/// interaction — blast radius comes from the store, so the evaluated
/// graph needs no dependents.
fn venerable_graph(hubs: &[u64]) -> Graph {
    let mut g = Graph::new(sid());
    g.insert_interaction(interaction(1, None, ts())).unwrap();
    for &h in hubs {
        g.insert_concept(concept(h, 1, 0, CanonizationStatus::Venerable), iid(1))
            .unwrap();
    }
    g
}

/// Store view of the same session: every hub with `blast` exclusive
/// dependents, so `blast_radius(hub) == blast`.
async fn store_with_hubs(hubs: &[(u64, u64)]) -> MemoryStore {
    let mut full = Graph::new(sid());
    full.insert_interaction(interaction(1, None, ts())).unwrap();
    for (i, &(h, blast)) in hubs.iter().enumerate() {
        full.insert_concept(concept(h, 1, 0, CanonizationStatus::Venerable), iid(1))
            .unwrap();
        attach_blast(&mut full, h, blast, 1_000 + 100 * i as u64);
    }
    store_from_graph(&full).await
}

/// Every successful promotion removes ring members, so a
/// **positional** cursor into the rebuilt ring skids past the
/// longest-waiting nodes. 6 Venerables, `batch_size = 2`: cycle 1
/// evaluates [1,2] and promotes both; cycle 2's ring is [3,4,5,6] and
/// must resume at 3. The positional cursor computed `2 % 4 = 2` and
/// produced [5,6] — 3 and 4 skipped, on every promoting cycle.
#[tokio::test]
async fn promotion_churn_does_not_skip_the_next_ring_members() {
    let hubs = [1u64, 2, 3, 4, 5, 6];
    let store = store_with_hubs(&hubs.map(|h| (h, 6))).await;
    let g = RwLock::new(venerable_graph(&hubs));
    let mut p = params();
    p.batch_size = 2;
    p.max_canonical_nodes = 10_000;
    let (tx, _rx) = channel();
    let mut ev = Evaluator::new();

    let first = eval_cycle(&mut ev, &g, &store, &table(&[]), &tx, &p, ts())
        .await
        .unwrap();
    assert_eq!(first.stage3_batch, vec![nid(1), nid(2)]);
    assert_eq!(first.promotions.len(), 2, "both must promote (blast 6)");
    assert_eq!(ev.stage3_cursor(), Some(nid(2)));

    let second = eval_cycle(&mut ev, &g, &store, &table(&[]), &tx, &p, ts())
        .await
        .unwrap();
    assert_eq!(
        second.stage3_batch,
        vec![nid(3), nid(4)],
        "the ring shrank under the cursor; the next window must resume \
                 at the first id after the last one evaluated"
    );
}

/// With a steady Stage-2 inflow the positional skid repeats and
/// the same victims are starved **forever** — the review's
/// demonstration, reproduced.
///
/// Victims 10 and 11 have blast 0, so they never promote and never
/// leave the ring. Each cycle two fresh Venerables arrive and promote
/// out, alternately sorting *before* and *after* the victims, which
/// keeps a 4-element ring whose positional cursor alternates 0 → 2 →
/// 0 → 2 and lands on the inflow every time: [1,2], [20,21], [3,4],
/// [22,23] — the victims are never evaluated, for as long as the
/// session keeps producing Venerables. The identity cursor reaches
/// them on cycle 2, because "the first id after 2" is 10 whatever the
/// ring did in between.
#[tokio::test]
async fn sustained_inflow_does_not_starve_the_waiting_ring_members() {
    // Everything promotes (blast 6) except the two victims.
    let store = store_with_hubs(&[
        (1, 6),
        (2, 6),
        (3, 6),
        (4, 6),
        (10, 0),
        (11, 0),
        (20, 6),
        (21, 6),
        (22, 6),
        (23, 6),
    ])
    .await;
    let g = RwLock::new(venerable_graph(&[1, 2, 10, 11]));
    let mut p = params();
    p.batch_size = 2;
    p.max_canonical_nodes = 10_000;
    let (tx, _rx) = channel();
    let mut ev = Evaluator::new();

    // Alternating inflow, sustained: after the victims, then before,
    // then after… The alternation is what pins the positional cursor
    // to 0 → 2 → 0 → 2 while the ring stays four wide.
    let inflow = [[20u64, 21], [3, 4], [22, 23], [5, 6]];
    let mut evaluated: Vec<NodeId> = Vec::new();
    for cycle in 0..4 {
        let outcome = eval_cycle(&mut ev, &g, &store, &table(&[]), &tx, &p, ts())
            .await
            .unwrap();
        evaluated.extend(outcome.stage3_batch);
        if let Some(fresh) = inflow.get(cycle) {
            let mut graph = g.write();
            for &id in fresh {
                graph
                    .insert_concept(concept(id, 1, 0, CanonizationStatus::Venerable), iid(1))
                    .unwrap();
            }
        }
    }

    assert!(
        evaluated.contains(&nid(10)) && evaluated.contains(&nid(11)),
        "the longest-waiting Venerables must be evaluated, not starved \
                 by the inflow: {evaluated:?}"
    );
    assert!(
        evaluated.iter().filter(|&&id| id == nid(20)).count() == 1 && evaluated.contains(&nid(22)),
        "the inflow is still served — fairness, not victim priority: \
                 {evaluated:?}"
    );
    assert_eq!(
        status_of(&g.read(), nid(10)),
        CanonizationStatus::Venerable,
        "a blast-0 victim stays Venerable; being evaluated is the point"
    );
}

/// With the Canonical budget full the ring must not rotate at
/// all, and `stage3_batch` must report nothing — it names the window
/// the predicate **ran on**. The old shape took the window first and
/// broke out of the promotion loop, so the cursor advanced over nodes
/// that were never evaluated and the outcome claimed them anyway.
#[tokio::test]
async fn full_budget_evaluates_nothing_and_does_not_rotate_the_ring() {
    let store = store_with_hubs(&[(1, 6), (2, 6), (3, 6)]).await;
    let mut graph = venerable_graph(&[1, 2, 3]);
    // One pre-existing Canonical fills a budget of 1.
    let mut full = concept(10, 1, 5, CanonizationStatus::Canonical);
    full.blast_radius = Some(8);
    graph.insert_concept(full, iid(1)).unwrap();
    let g = RwLock::new(graph);

    let mut p = params();
    p.batch_size = 2;
    p.max_canonical_nodes = 1;
    let (tx, _rx) = channel();
    let mut ev = Evaluator::new();

    let outcome = eval_cycle(&mut ev, &g, &store, &table(&[]), &tx, &p, ts())
        .await
        .unwrap();
    assert!(
        outcome.stage3_batch.is_empty(),
        "no budget, so nothing was evaluated: {:?}",
        outcome.stage3_batch
    );
    assert!(outcome.promotions.is_empty());
    assert_eq!(
        ev.stage3_cursor(),
        None,
        "the ring must not rotate over nodes the cycle could not evaluate"
    );
}

/// Budget contention — `remaining == 1` with two eligible
/// Venerables. Exactly one may promote, and spec §10's
/// score-descending order within the batch is what decides which: the
/// higher-scoring node wins even though it sorts later in the ring.
/// (Ranking the window before spending the budget is what makes that
/// true; spending it in ring order would hand the slot to the lowest
/// NodeId instead.)
///
/// Both nodes are *evaluated* — the budget cut happens in
/// `apply`, on the nodes that passed, so `stage3_batch` names the
/// loser too. It has to: which of them can pass is not knowable at
/// gather time, and pre-selecting the top `remaining` starved the
/// ring whenever the top scorer could not pass.
#[tokio::test]
async fn budget_contention_gives_the_last_slot_to_the_higher_score() {
    let store = store_with_hubs(&[(1, 6), (2, 6)]).await;
    let g = RwLock::new(venerable_graph(&[1, 2]));
    let mut p = params();
    p.max_canonical_nodes = 1;
    let (tx, _rx) = channel();
    let mut ev = Evaluator::new();

    // Ring order is [1, 2]; scores put 2 first.
    let outcome = eval_cycle(
        &mut ev,
        &g,
        &store,
        &table(&[(1, 0.1), (2, 0.9)]),
        &tx,
        &p,
        ts(),
    )
    .await
    .unwrap();

    assert_eq!(
        outcome.stage3_batch,
        vec![nid(2), nid(1)],
        "the whole window is evaluated, score-descending"
    );
    assert_eq!(outcome.promotions.len(), 1);
    assert_eq!(outcome.promotions[0].node_id, nid(2));
    assert_eq!(status_of(&g.read(), nid(1)), CanonizationStatus::Venerable);
    assert_eq!(status_of(&g.read(), nid(2)), CanonizationStatus::Canonical);
    assert_eq!(canonical_count(&g.read()), 1);
}

/// A top-scoring Venerable that cannot pass must not hold the
/// last budget slot hostage.
///
/// Ring `[A(score .9, blast 2), B(.5, blast 8), C(.4, blast 8)]` with
/// `max_canonical_nodes = 1`. A fails Stage 3's `> 5`; B and C pass.
/// While gather truncated the score-ranked window to the remaining
/// budget, `stage3_batch` was `[A]` on all ten cycles and the budget
/// never filled — the ring fits in `batch_size`, so the truncation
/// re-selected the same blocked node forever. B must promote on the
/// first cycle, and the remaining nine must then evaluate nothing
/// (budget full).
#[tokio::test]
async fn a_blocked_top_scorer_does_not_starve_the_rest_of_the_ring() {
    let store = store_with_hubs(&[(1, 2), (2, 8), (3, 8)]).await;
    let g = RwLock::new(venerable_graph(&[1, 2, 3]));
    let mut p = params();
    p.max_canonical_nodes = 1;
    let scores = table(&[(1, 0.9), (2, 0.5), (3, 0.4)]);
    let (tx, _rx) = channel();
    let mut ev = Evaluator::new();

    let mut promoted = Vec::new();
    for cycle in 0..10 {
        let outcome = eval_cycle(&mut ev, &g, &store, &scores, &tx, &p, ts())
            .await
            .unwrap();
        promoted.extend(outcome.promotions.iter().map(|e| e.node_id));
        if cycle == 0 {
            assert_eq!(
                outcome.stage3_batch,
                vec![nid(1), nid(2), nid(3)],
                "the whole ring is evaluated score-descending, not just \
                         the top slot's worth"
            );
        } else {
            assert!(
                outcome.stage3_batch.is_empty(),
                "budget full from cycle 1 on: {:?}",
                outcome.stage3_batch
            );
        }
    }

    assert_eq!(
        promoted,
        vec![nid(2)],
        "the highest-scoring node that can actually pass takes the slot"
    );
    assert_eq!(status_of(&g.read(), nid(2)), CanonizationStatus::Canonical);
    assert_eq!(
        status_of(&g.read(), nid(1)),
        CanonizationStatus::Venerable,
        "the blocked top scorer stays put — it just stops blocking"
    );
    assert_eq!(status_of(&g.read(), nid(3)), CanonizationStatus::Venerable);
}

/// Issue #2: demotion ties. Two Canonicals with the **same**
/// blast radius over a budget of 1; spec §10 demotes the lowest blast
/// radius first, and the tie-break is canonical key ascending with
/// NodeId ascending only behind that. Without a stable order the
/// victim would depend on `HashMap` walk order; with the old
/// id-first chain it would depend on the per-run ids.
#[tokio::test]
async fn demotion_blast_radius_tie_breaks_on_canonical_key_ahead_of_node_id() {
    let mut g = Graph::new(sid());
    g.insert_interaction(interaction(1, None, ts())).unwrap();
    // Equal blast radii (3 each) — the tie-break is the only signal.
    // The keys contradict the id order ("zeta" rides the SMALLER id),
    // so the old NodeId-first chain fails this test.
    let mut zeta = concept(20, 1, 5, CanonizationStatus::Canonical);
    zeta.canonical_key = "zeta".into();
    zeta.content = "zeta".into();
    zeta.blast_radius = Some(3);
    g.insert_concept(zeta, iid(1)).unwrap();
    let mut alpha = concept(21, 1, 5, CanonizationStatus::Canonical);
    alpha.canonical_key = "alpha".into();
    alpha.content = "alpha".into();
    alpha.blast_radius = Some(3);
    g.insert_concept(alpha, iid(1)).unwrap();
    attach_blast(&mut g, 20, 3, 100);
    attach_blast(&mut g, 21, 3, 200);

    let store = store_from_graph(&g).await;
    for id in [20u64, 21] {
        assert_eq!(
            store
                .blast_radius(&sid(), nid(id), Duration::ZERO, ts())
                .await
                .unwrap(),
            3,
            "fixture premise: the two hubs must tie"
        );
    }
    let g = RwLock::new(g);
    let mut p = params();
    p.max_canonical_nodes = 1;
    let (tx, _rx) = channel();
    let mut ev = Evaluator::new();

    let outcome = eval_cycle(&mut ev, &g, &store, &table(&[]), &tx, &p, ts())
        .await
        .unwrap();
    assert_eq!(outcome.demotions.len(), 1);
    assert_eq!(
        outcome.demotions[0].node_id,
        nid(21),
        "a blast tie demotes the smaller canonical key (alpha), not the smaller id"
    );
    assert_eq!(status_of(&g.read(), nid(20)), CanonizationStatus::Canonical);
}

/// At the eval seam: `EvalParams::min_edge_age` must reach the
/// Stage-3 blast query. The hub's dependents are attached with edges
/// created AT `now`, so the 60s inflation guard sees blast 0 and
/// refuses; the same graph promotes at `min_edge_age = 0`. A refactor
/// that forwards `Duration::ZERO` (the mutant the review shipped green
/// through both gates) fails the first half.
#[tokio::test]
async fn eval_forwards_min_edge_age_to_the_blast_query() {
    let store = store_with_hubs(&[(1, 6)]).await;
    let mut p = params();
    p.min_edge_age = Duration::from_secs(60);
    let (tx, _rx) = channel();

    // `now` is the instant the fixture edges were created, so every
    // dependent edge is younger than the 60s floor.
    let guarded = RwLock::new(venerable_graph(&[1]));
    let mut ev = Evaluator::new();
    let outcome = eval_cycle(&mut ev, &guarded, &store, &table(&[]), &tx, &p, ts())
        .await
        .unwrap();
    assert_eq!(
        outcome.stage3_batch,
        vec![nid(1)],
        "the node is evaluated — it just must not pass"
    );
    assert!(
        outcome.promotions.is_empty(),
        "fresh edges must not inflate blast radius past the guard"
    );
    assert_eq!(
        status_of(&guarded.read(), nid(1)),
        CanonizationStatus::Venerable
    );

    // Same graph, guard off: the promotion is real, so the first half
    // above cannot pass for want of evidence.
    let open = RwLock::new(venerable_graph(&[1]));
    let mut ev = Evaluator::new();
    let outcome = eval_cycle(&mut ev, &open, &store, &table(&[]), &tx, &params(), ts())
        .await
        .unwrap();
    assert_eq!(outcome.promotions.len(), 1);
    assert_eq!(
        status_of(&open.read(), nid(1)),
        CanonizationStatus::Canonical
    );
}

#[tokio::test]
async fn emit_canonized_reaches_event_sender_subscriber() {
    let mut g = Graph::new(sid());
    g.insert_interaction(interaction(1, None, ts())).unwrap();
    for id in 1..=20u64 {
        g.insert_concept(concept(id, 1, 5, CanonizationStatus::None), iid(1))
            .unwrap();
    }
    admit_on_evidence(&mut g, 20);
    let store = store_from_graph(&g).await;
    let g = RwLock::new(g);
    let mut pairs: Vec<(u64, f64)> = (1..=19).map(|i| (i, 0.1)).collect();
    pairs.push((20, 1.0));
    let (tx, mut rx) = channel();
    let mut ev = Evaluator::new();
    eval_cycle(&mut ev, &g, &store, &table(&pairs), &tx, &params(), ts())
        .await
        .unwrap();

    let got = tokio::time::timeout(Duration::from_secs(1), rx.recv())
        .await
        .expect("Canonized within 1s")
        .unwrap();
    match got {
        DaemonEvent::Canonized { event } => {
            assert_eq!(event.node_id, nid(20));
            assert_eq!(event.from_status, CanonizationStatus::None);
            assert_eq!(event.to_status, CanonizationStatus::Candidate);
            assert!(event.last_demotion_time.is_none());
        }
        other => panic!("expected Canonized, got {other:?}"),
    }
}

#[tokio::test]
async fn audit_rows_equal_committed_transitions() {
    let mut g = Graph::new(sid());
    g.insert_interaction(interaction(1, None, ts())).unwrap();
    for id in 1..=20u64 {
        g.insert_concept(concept(id, 1, 5, CanonizationStatus::None), iid(1))
            .unwrap();
    }
    admit_on_evidence(&mut g, 20);
    let store = store_from_graph(&g).await;
    let g = RwLock::new(g);
    let mut pairs: Vec<(u64, f64)> = (1..=19).map(|i| (i, 0.1)).collect();
    pairs.push((20, 1.0));
    let (tx, mut rx) = channel();
    let mut ev = Evaluator::new();
    let outcome = eval_cycle(&mut ev, &g, &store, &table(&pairs), &tx, &params(), ts())
        .await
        .unwrap();

    let committed: Vec<_> = outcome.transitions().cloned().collect();
    assert!(!committed.is_empty());
    assert_eq!(g.read().canonization_events(), committed.as_slice());
    assert_eq!(
        store
            .load_session(&sid())
            .await
            .unwrap()
            .canonization_events,
        committed
    );
    assert_eq!(drain_canonized(&mut rx), committed);
}

#[tokio::test]
async fn stage3_promotion_capped_at_remaining_budget() {
    // A cycle must never push the Canonical count over
    // max_canonical_nodes. A Venerable that would overflow stays
    // Venerable; the pre-existing Canonical is not displaced and no
    // same-tick promote-then-demote occurs (the original bug).
    let mut g = Graph::new(sid());
    g.insert_interaction(interaction(1, None, ts())).unwrap();

    // Pre-existing Canonical, blast 8.
    let mut existing = concept(10, 1, 5, CanonizationStatus::Canonical);
    existing.blast_radius = Some(8);
    g.insert_concept(existing, iid(1)).unwrap();
    attach_blast(&mut g, 10, 8, 100);

    // Venerable that would clear Stage 3 (blast 6 > 5).
    let venerable = concept(20, 1, 5, CanonizationStatus::Venerable);
    g.insert_concept(venerable, iid(1)).unwrap();
    attach_blast(&mut g, 20, 6, 200);

    let store = store_from_graph(&g).await;
    let g = RwLock::new(g);
    let mut p = params();
    p.max_canonical_nodes = 1;
    let (tx, mut rx) = channel();
    let mut ev = Evaluator::new();
    let outcome = eval_cycle(&mut ev, &g, &store, &table(&[]), &tx, &p, ts())
        .await
        .unwrap();

    assert_eq!(
        status_of(&g.read(), nid(20)),
        CanonizationStatus::Venerable,
        "budget full: the Venerable must wait, not overflow"
    );
    assert_eq!(
        status_of(&g.read(), nid(10)),
        CanonizationStatus::Canonical,
        "the pre-existing Canonical is untouched when not over budget"
    );
    assert!(outcome.promotions.is_empty(), "no promotion over budget");
    assert!(outcome.demotions.is_empty(), "no demotion at exact budget");
    assert_eq!(canonical_count(&g.read()), 1, "count stays within budget");
    assert!(
        drain_canonized(&mut rx).is_empty(),
        "no transitions committed"
    );
}

#[tokio::test]
async fn flush_after_eval_does_not_duplicate_audit_rows() {
    // record_canonization (immediate) + write-behind flush must not
    // double the demo audit trail. Reload after drain_log+flush must carry
    // each committed transition exactly once.
    let mut g = Graph::new(sid());
    g.insert_interaction(interaction(1, None, ts())).unwrap();
    for id in 1..=20u64 {
        g.insert_concept(concept(id, 1, 5, CanonizationStatus::None), iid(1))
            .unwrap();
    }
    admit_on_evidence(&mut g, 20);
    let store = store_from_graph(&g).await;
    let g = RwLock::new(g);
    let mut pairs: Vec<(u64, f64)> = (1..=19).map(|i| (i, 0.1)).collect();
    pairs.push((20, 1.0));
    let (tx, _rx) = channel();
    let mut ev = Evaluator::new();
    let outcome = eval_cycle(&mut ev, &g, &store, &table(&pairs), &tx, &params(), ts())
        .await
        .unwrap();
    let committed: Vec<_> = outcome.transitions().cloned().collect();
    assert_eq!(committed.len(), 1, "one None→Candidate hop");

    // Replay the write-behind log (the same transition as the live write).
    let batch = g.write().drain_log();
    assert!(!batch.is_empty());
    store.flush(&batch, None).await.unwrap();

    let reloaded = store
        .load_session(&sid())
        .await
        .unwrap()
        .canonization_events;
    assert_eq!(
        reloaded.len(),
        committed.len(),
        "flush must not duplicate the audit trail"
    );
    assert_eq!(reloaded, committed, "reloaded audit matches committed hops");
}

/// #36 upgrade guard. A Venerable admitted under the pre-#36 Stage 2, where
/// inbound `Causal` edges counted, has more than five dependents that all
/// come from one interaction and no other support. Its blast radius clears
/// Stage 3, but it no longer holds Stage 2, so the cycle must leave it
/// Venerable instead of promoting it to Canonical on the first evaluation.
#[tokio::test]
async fn a_venerable_that_no_longer_holds_stage_2_does_not_promote() {
    let mut g = Graph::new(sid());
    let at = ts();
    g.insert_interaction(interaction(1, None, at)).unwrap();
    for k in 2..=4u64 {
        g.insert_interaction(interaction(k, Some(k - 1), at))
            .unwrap();
    }
    // The hub: a path-like Resource admitted to Venerable long ago.
    let hub = concept(10, 1, 5, CanonizationStatus::Venerable);
    g.insert_concept(hub, iid(1)).unwrap();
    // Its old Stage 2 support: actions in three interactions that produced
    // or modified it (Causal), which no longer counts.
    for (k, origin) in [(31u64, 2u64), (32, 3), (33, 4)] {
        g.insert_concept(concept(k, origin, 0, CanonizationStatus::None), iid(origin))
            .unwrap();
        let mut causal = edge(k, k, 10, at);
        causal.edge_type = EdgeType::Causal;
        g.upsert_edge(causal).unwrap();
    }
    // Six dependents, all recorded in one interaction (2): blast 6 > 5,
    // but only one distinct supporting interaction.
    for k in 40..46u64 {
        g.insert_concept(concept(k, 2, 0, CanonizationStatus::None), iid(2))
            .unwrap();
        g.upsert_edge(edge(k, k, 10, at)).unwrap();
    }

    let store = store_from_graph(&g).await;
    assert_eq!(
        store
            .blast_radius(&sid(), nid(10), Duration::ZERO, at)
            .await
            .unwrap(),
        6,
        "fixture premise: Stage 3's blast bar alone would pass"
    );
    assert!(
        !stage2_passes(&store, &sid(), nid(10), Duration::ZERO, at)
            .await
            .unwrap(),
        "fixture premise: Stage 2 no longer holds"
    );

    let g = RwLock::new(g);
    let (tx, mut rx) = channel();
    let mut ev = Evaluator::new();
    let outcome = eval_cycle(&mut ev, &g, &store, &table(&[]), &tx, &params(), at)
        .await
        .unwrap();
    assert_eq!(
        status_of(&g.read(), nid(10)),
        CanonizationStatus::Venerable,
        "a Venerable without Stage 2 support must not turn Canonical"
    );
    assert!(outcome.promotions.is_empty(), "{:?}", outcome.promotions);
    assert!(drain_canonized(&mut rx).is_empty());
}

/// The complement: the same shape with its six dependents recorded across
/// three interactions holds Stage 2 and promotes, stamped with its blast.
#[tokio::test]
async fn a_venerable_that_holds_stage_2_and_stage_3_promotes() {
    let mut g = Graph::new(sid());
    g.insert_interaction(interaction(1, None, ts())).unwrap();
    g.insert_concept(concept(10, 1, 5, CanonizationStatus::Venerable), iid(1))
        .unwrap();
    attach_blast(&mut g, 10, 6, 100);
    let store = store_from_graph(&g).await;
    let g = RwLock::new(g);
    let (tx, _rx) = channel();
    let mut ev = Evaluator::new();
    let outcome = eval_cycle(&mut ev, &g, &store, &table(&[]), &tx, &params(), ts())
        .await
        .unwrap();
    assert_eq!(status_of(&g.read(), nid(10)), CanonizationStatus::Canonical);
    assert_eq!(outcome.promotions.len(), 1);
    assert_eq!(outcome.promotions[0].blast_radius, Some(6));
}

/// The configured cap controls both Candidate admission and the Swarm
/// upgrade re-check; inspect must explain those same numbers.
#[tokio::test]
async fn configured_window_controls_both_stage_2_paths_and_inspect() {
    use crate::canon::gate_progress_with_config;
    for initial in [CanonizationStatus::Candidate, CanonizationStatus::Venerable] {
        for (days, expected) in [(14, true), (28, false)] {
            let mut g = Graph::new(sid());
            let start = ts() - crate::time::days(60);
            for (n, seconds) in [
                (1, 0),
                (2, 86_400),
                (3, 267_840),
                (4, 449_280),
                (5, 49 * 86_400),
            ] {
                let mut turn = interaction(n, (n > 1).then(|| n - 1), ts());
                turn.event_time =
                    Some((start + crate::time::SignedDuration::from_secs(seconds)).into());
                g.insert_interaction(turn).unwrap();
            }
            g.insert_concept(concept(10, 1, 5, initial), iid(1))
                .unwrap();
            for k in 30..36 {
                let origin = 2 + (k - 30) % 3;
                g.insert_concept(concept(k, origin, 0, CanonizationStatus::None), iid(origin))
                    .unwrap();
                let mut e = edge(k, k, 10, ts());
                e.event_time = Some(start.into());
                g.upsert_edge(e).unwrap();
            }
            let store = store_from_graph(&g).await;
            let cfg = crate::Config {
                canonization_coverage_window: Duration::from_secs(days * 86_400),
                ..crate::Config::default()
            };
            let hub = concept(10, 1, 5, initial);
            let progress = gate_progress_with_config(&store, &sid(), &hub, &cfg, ts())
                .await
                .unwrap();
            let gates = progress.gates.unwrap();
            assert_eq!(gates.coverage.met, expected);
            assert_eq!(gates.distinct_interactions.current, 3.0);
            assert_eq!(gates.coverage.current, if days == 14 { 0.3 } else { 0.15 });
            let graph = RwLock::new(g);
            let (tx, _rx) = channel();
            let out = eval_cycle(
                &mut Evaluator::new(),
                &graph,
                &store,
                &table(&[]),
                &tx,
                &EvalParams::from_config(&cfg),
                ts(),
            )
            .await
            .unwrap();
            assert_eq!(
                !out.promotions.is_empty(),
                expected,
                "{initial:?}, {days} days"
            );
            assert_eq!(
                status_of(&graph.read(), nid(10)),
                if expected {
                    if initial == CanonizationStatus::Candidate {
                        CanonizationStatus::Venerable
                    } else {
                        CanonizationStatus::Canonical
                    }
                } else {
                    initial
                }
            );
        }
    }
}

/// #36 PR 3: the Stage 2 re-check is both policies'. A Solo Venerable in
/// the Canonical band whose six dependents all come from its own
/// interaction has blast 6 but no Stage 2 support, so it stays Venerable
/// (before PR 3 it promoted on its band). Given children from other
/// interactions instead, it promotes, and the audit row carries the blast
/// radius that admitted it.
#[tokio::test]
async fn solo_needs_stage_2_again_at_stage_3_and_stamps_the_measured_blast() {
    let (g, hub_id) = solo_hub_graph(false);
    let store = store_from_graph(&g).await;
    assert!(
        !stage2_passes(&store, &sid(), hub_id, Duration::ZERO, ts())
            .await
            .unwrap(),
        "fixture premise: Stage 2 fails"
    );
    let g = RwLock::new(g);
    let (tx, _rx) = channel();
    let outcome = eval_cycle(
        &mut Evaluator::new(),
        &g,
        &store,
        &table(&[]),
        &tx,
        &solo_params(),
        ts(),
    )
    .await
    .unwrap();
    assert_eq!(status_of(&g.read(), hub_id), CanonizationStatus::Venerable);
    assert!(outcome.promotions.is_empty(), "{:?}", outcome.promotions);

    let (g, hub_id) = solo_hub_graph(true);
    let store = store_from_graph(&g).await;
    solo_hub_promotes_with_measured_blast(g, hub_id, &store).await;
}

/// #36 PR 3: Solo now consumes the Stage 2 verdict, so a store without the
/// window-aware span gives the Solo hub no evidence: it stays Venerable,
/// the cycle still succeeds, and one warning names the capability.
#[tokio::test]
async fn solo_without_the_window_span_gives_no_evidence_and_keeps_the_cycle() {
    let (logs, _guard) = crate::test_util::capture_logs(tracing::Level::WARN);
    let (g, hub_id) = solo_hub_graph(true);
    let store = FaultyStore::without_window(store_from_graph(&g).await);
    let g = RwLock::new(g);
    let (tx, _rx) = channel();
    eval_cycle(
        &mut Evaluator::new(),
        &g,
        &store,
        &table(&[]),
        &tx,
        &solo_params(),
        ts(),
    )
    .await
    .expect("a missing capability must not fail the cycle");
    assert_eq!(status_of(&g.read(), hub_id), CanonizationStatus::Venerable);
    assert_eq!(store.window_calls(), 1, "Solo asks for the Stage 2 verdict");
    let out = logs.contents();
    assert_eq!(
        out.matches("CanonizationStage2Unsupported").count(),
        1,
        "{out}"
    );
}

/// The Solo hub: a Venerable in the Canonical band with six children, so
/// blast 6. With `supported`, the children come round-robin from three
/// other interactions (Stage 2 holds); without, all from the hub's own
/// interaction (no Stage 2 support).
fn solo_hub_graph(supported: bool) -> (Graph, NodeId) {
    let (mut g, hub_id) = solo_band_only_graph(CanonizationStatus::Venerable, 2);
    if supported {
        attach_blast(&mut g, 10, 6, 100);
        return (g, hub_id);
    }
    for k in 100..106u64 {
        g.insert_concept(concept(k, 1, 0, CanonizationStatus::None), iid(1))
            .unwrap();
        let mut child = edge(k, 10, k, ts());
        child.edge_type = EdgeType::Hierarchical;
        g.upsert_edge(child).unwrap();
    }
    (g, hub_id)
}

async fn solo_hub_promotes_with_measured_blast(g: Graph, hub_id: NodeId, store: &dyn GraphStore) {
    let g = RwLock::new(g);
    let (tx, _rx) = channel();
    let mut ev = Evaluator::new();
    let outcome = eval_cycle(&mut ev, &g, store, &table(&[]), &tx, &solo_params(), ts())
        .await
        .unwrap();
    assert_eq!(status_of(&g.read(), hub_id), CanonizationStatus::Canonical);
    let hop = outcome
        .transitions()
        .find(|e| e.node_id == hub_id)
        .expect("the canonical hop must be audited");
    assert_eq!(
        hop.blast_radius,
        Some(6),
        "Solo's audit row must carry the measured blast radius"
    );
}

/// #36 PR 2: under Swarm, a store without the window-aware
/// span gives each Stage 2 node no evidence instead of failing the cycle.
/// The Candidate stays a Candidate and the Venerable fails its re-check, but
/// the cycle still succeeds, Stage 3 still evaluates its window, the budget
/// still demotes, and one warning names the missing capability however many
/// nodes asked.
#[tokio::test]
async fn swarm_without_the_window_span_gives_no_evidence_and_keeps_the_cycle() {
    // Budget 3 over two Canonicals leaves room, so Stage 3 runs; budget 1
    // is over, so Stage 3 takes nothing and the budget demotes.
    for (budget, stage3, demoted) in [(3usize, vec![nid(21)], None), (1, vec![], Some(nid(11)))] {
        let (logs, _guard) = crate::test_util::capture_logs(tracing::Level::WARN);
        let g = no_window_graph();
        let healthy = store_from_graph(&g).await;
        for id in [20, 21] {
            assert!(
                stage2_passes(&healthy, &sid(), nid(id), Duration::ZERO, ts())
                    .await
                    .unwrap(),
                "fixture premise: {id} holds Stage 2 on a capable store"
            );
        }
        let store = FaultyStore::without_window(healthy);
        let g = RwLock::new(g);
        let mut p = params();
        p.max_canonical_nodes = budget;
        let (tx, _rx) = channel();
        let outcome = eval_cycle(
            &mut Evaluator::new(),
            &g,
            &store,
            &table(&[]),
            &tx,
            &p,
            ts(),
        )
        .await
        .expect("a missing capability must not fail the cycle");
        assert_eq!(status_of(&g.read(), nid(20)), CanonizationStatus::Candidate);
        assert_eq!(status_of(&g.read(), nid(21)), CanonizationStatus::Venerable);
        assert!(outcome.promotions.is_empty(), "{:?}", outcome.promotions);
        assert_eq!(outcome.stage3_batch, stage3, "budget {budget}");
        assert_eq!(
            outcome.demotions.first().map(|d| d.node_id),
            demoted,
            "budget {budget}"
        );
        assert_eq!(
            store.window_calls(),
            1 + stage3.len(),
            "one query per Stage 2 node"
        );
        let out = logs.contents();
        assert_eq!(
            out.matches("CanonizationStage2Unsupported").count(),
            1,
            "one warning per cycle: {out}"
        );
        assert!(out.contains("capped interaction-span coverage"), "{out}");
    }
}

/// A Candidate and a Venerable that both hold Stage 2 (and the Venerable
/// Stage 3) on a capable store, plus two Canonicals for the budget.
fn no_window_graph() -> Graph {
    let mut g = Graph::new(sid());
    g.insert_interaction(interaction(1, None, ts())).unwrap();
    g.insert_concept(concept(20, 1, 5, CanonizationStatus::Candidate), iid(1))
        .unwrap();
    attach_blast(&mut g, 20, 3, 300);
    g.insert_concept(concept(21, 1, 5, CanonizationStatus::Venerable), iid(1))
        .unwrap();
    attach_blast(&mut g, 21, 6, 400);
    for (id, blast, first) in [(10u64, 8u64, 100u64), (11, 1, 200)] {
        let mut c = concept(id, 1, 5, CanonizationStatus::Canonical);
        c.blast_radius = Some(blast as i32);
        g.insert_concept(c, iid(1)).unwrap();
        attach_blast(&mut g, id, blast, first);
    }
    g
}

/// #36 PR 3: inspect's explanation treats a store without the window-aware
/// span the way the evaluator does: no Stage 2 evidence, said in words, and
/// not eligible. On a capable store the same two nodes are eligible, as the
/// evaluator's verdicts are.
#[tokio::test]
async fn the_explanation_matches_the_evaluator_on_a_store_without_the_window_span() {
    let g = no_window_graph();
    let p = params();
    let without = FaultyStore::without_window(store_from_graph(&g).await);
    let healthy = store_from_graph(&g).await;
    for id in [20, 21] {
        let inputs = crate::canon::admission_inputs(&g, nid(id), &p, ts()).unwrap();
        let a = crate::canon::explain_admission(&without, &sid(), &inputs, &p, ts())
            .await
            .unwrap();
        assert!(!a.eligible, "{a:?}");
        assert!(
            a.reasons[0].contains("cannot measure capped interaction-span coverage"),
            "{:?}",
            a.reasons
        );
        let a = crate::canon::explain_admission(&healthy, &sid(), &inputs, &p, ts())
            .await
            .unwrap();
        assert!(a.eligible, "{a:?}");
    }
}

/// #36 PR 3: under Solo a Candidate whose band can never admit
/// the Venerable hop is not probed (no store query), while one whose band
/// can is. Swarm probes every Candidate, as before.
#[tokio::test]
async fn solo_probes_only_candidates_its_band_could_admit() {
    for (confirmed, policy, probes) in [
        (0, PromotionPolicy::Solo, 0usize),
        (1, PromotionPolicy::Solo, 1),
        (0, PromotionPolicy::Swarm, 1),
    ] {
        let (g, _) = solo_band_only_graph(CanonizationStatus::Candidate, confirmed);
        let store = FaultyStore::healthy(store_from_graph(&g).await);
        let g = RwLock::new(g);
        let (tx, _rx) = channel();
        let p = EvalParams {
            promotion_policy: policy,
            ..params()
        };
        eval_cycle(
            &mut Evaluator::new(),
            &g,
            &store,
            &table(&[]),
            &tx,
            &p,
            ts(),
        )
        .await
        .unwrap();
        assert_eq!(
            store.window_calls(),
            probes,
            "{policy:?} with {confirmed} confirmation(s)"
        );
    }
}

/// #36 PR 3: with the Canonical budget full the cycle runs no
/// Stage 3 window, and the explanation says so instead of reporting a
/// Venerable whose other Stage 3 gates hold as eligible.
#[tokio::test]
async fn the_explanation_reports_a_full_canonical_budget() {
    let mut g = Graph::new(sid());
    g.insert_interaction(interaction(1, None, ts())).unwrap();
    let mut existing = concept(10, 1, 5, CanonizationStatus::Canonical);
    existing.blast_radius = Some(8);
    g.insert_concept(existing, iid(1)).unwrap();
    attach_blast(&mut g, 10, 8, 100);
    g.insert_concept(concept(20, 1, 5, CanonizationStatus::Venerable), iid(1))
        .unwrap();
    attach_blast(&mut g, 20, 6, 200);
    let store = store_from_graph(&g).await;
    for (budget, eligible) in [(1usize, false), (2, true)] {
        let p = EvalParams {
            max_canonical_nodes: budget,
            ..params()
        };
        let inputs = crate::canon::admission_inputs(&g, nid(20), &p, ts()).unwrap();
        let a = crate::canon::explain_admission(&store, &sid(), &inputs, &p, ts())
            .await
            .unwrap();
        assert_eq!(a.eligible, eligible, "budget {budget}: {a:?}");
        if !eligible {
            assert_eq!(a.reasons.len(), 1, "{:?}", a.reasons);
            assert!(
                a.reasons[0].contains("the Canonical budget is full (1 of 1)"),
                "{:?}",
                a.reasons
            );
        }
        let gr = RwLock::new(g.clone());
        let (tx, _rx) = channel();
        let out = eval_cycle(
            &mut Evaluator::new(),
            &gr,
            &store,
            &table(&[]),
            &tx,
            &p,
            ts(),
        )
        .await
        .unwrap();
        assert_eq!(!out.promotions.is_empty(), eligible, "budget {budget}");
    }
}

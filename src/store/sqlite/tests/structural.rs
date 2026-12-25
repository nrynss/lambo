//! Structural and keyword queries, blast radius and interaction spans,
//! against the in-memory store.

use super::*;

#[cfg(feature = "store-memory")]
fn plant_edge(
    sid: &SessionId,
    source: NodeId,
    target: NodeId,
    edge_type: EdgeType,
    ts: Timestamp,
) -> Mutation {
    Mutation::UpsertEdge {
        edge: Edge {
            event_time: None,
            id: NodeId::new(),
            session_id: sid.clone(),
            source,
            target,
            edge_type,
            weight: 1.0,
            reinforcements: 1,
            created_at: ts,
            last_reinforced: ts,
        },
    }
}

#[cfg(feature = "store-memory")]
#[tokio::test]
async fn keyword_candidates_match_memory_and_guard_inputs() {
    let sqlite = test_store();
    sqlite.init_schema().await.unwrap();
    let memory = MemoryStore::new();

    let sid = SessionId::from("kw");
    let i1 = NodeId::new();
    let c1 = NodeId::new();
    let c2 = NodeId::new();
    let c3 = NodeId::new();
    let ts = Timestamp::now();
    let batch = MutationBatch {
        mutation_epoch: 0,
        gc_mark: Default::default(),
        mutations: vec![
            plant_interaction(&sid, i1, None, ts),
            plant_concept(&sid, c1, i1, "user schema design", ConceptType::Entity, ts),
            plant_concept(&sid, c2, i1, "API rate limits", ConceptType::Entity, ts),
            // Mixed-case row (cockroach R1 bug class): a raw `contains`
            // on row strings would score this 0.0 for "register"; the SQL
            // predicate lowercases the column, so it must score like
            // MemoryStore's Rust-side lowercase.
            plant_concept(&sid, c3, i1, "Register User", ConceptType::Entity, ts),
        ],
    };
    sqlite.flush(&batch, None).await.unwrap();
    memory.flush(&batch, None).await.unwrap();

    for tokens in [
        vec!["schema".to_string()],
        vec!["user".to_string(), "schema".to_string()],
        vec!["rate".to_string()],
        vec!["api".to_string()],
        vec!["nope".to_string()],
        vec!["  USER  ".to_string()],
        vec!["register".to_string()],
    ] {
        let got = sqlite.keyword_candidates(&sid, &tokens, 10).await.unwrap();
        let want = memory.keyword_candidates(&sid, &tokens, 10).await.unwrap();
        assert_eq!(got, want, "tokens {tokens:?}");
    }

    // Explicit mixed-case lock: "Register User" scores 1.0 for "register"
    // and ranks exactly like MemoryStore.
    let got = sqlite
        .keyword_candidates(&sid, &["register".into()], 10)
        .await
        .unwrap();
    let want = memory
        .keyword_candidates(&sid, &["register".into()], 10)
        .await
        .unwrap();
    assert_eq!(got, want);
    assert_eq!(got.len(), 1, "only the mixed-case concept matches");
    assert_eq!(got[0].item, c3);
    assert_eq!(got[0].score, 1.0, "mixed-case content must score, not 0.0");

    // Empty / whitespace tokens match nothing; limit 0 matches nothing.
    assert!(sqlite
        .keyword_candidates(&sid, &["".into(), "  ".into()], 5)
        .await
        .unwrap()
        .is_empty());
    assert!(sqlite
        .keyword_candidates(&sid, &["schema".into()], 0)
        .await
        .unwrap()
        .is_empty());

    // Missing session errors (MemoryStore parity).
    let err = sqlite
        .keyword_candidates(&SessionId::from("ghost"), &["schema".into()], 5)
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::SessionNotFound(_)));
}

/// T3.6 three-way agreement matrix: EVERY node (concepts + interactions)
/// × min-age {0, 3600s} × both queries, each answer asserted EXACTLY
/// equal to MemoryStore's naive computation on the same snapshot.
/// Returns the number of equality assertions performed.
#[cfg(feature = "fixtures")]
async fn assert_structural_agreement_matrix(
    store: &SqliteStore,
    memory: &MemoryStore,
    sid: &SessionId,
    snap: &GraphSnapshot,
) -> usize {
    let node_ids: Vec<NodeId> = snap
        .concepts
        .iter()
        .map(|c| c.id)
        .chain(snap.interactions.iter().map(|i| i.id))
        .collect();
    let ages = [Duration::from_secs(0), Duration::from_secs(3600)];
    let mut assertions = 0;
    for node in &node_ids {
        for age in ages {
            let br = store
                .blast_radius(sid, *node, age, Timestamp::now())
                .await
                .unwrap();
            let br_want = memory
                .blast_radius(sid, *node, age, Timestamp::now())
                .await
                .unwrap();
            assert_eq!(br, br_want, "blast_radius {node} age {age:?}");

            let span = store
                .interaction_span(sid, *node, age, Timestamp::now())
                .await
                .unwrap();
            let span_want = memory
                .interaction_span(sid, *node, age, Timestamp::now())
                .await
                .unwrap();
            assert_eq!(span, span_want, "interaction_span {node} age {age:?}");
            assertions += 2;
        }
    }
    assertions
}

/// Acceptance (T3.6): the three-way agreement matrix on BOTH fixture
/// graphs — `session-rest-api` (the Canonical hub 1001, the Venerable
/// 1012, the D1–D8 orphans C1013–C1020, the P1/P2 peers C1021/C1022 and
/// C1002–C1007, 22 concepts) and `session-drift` (two interaction chains,
/// 9 concepts) — flushed into the store, every node × min-age {0, 3600s},
/// blast_radius + interaction_span (distinct AND coverage) exactly equal
/// to MemoryStore's answers on the same snapshot.
#[cfg(feature = "fixtures")]
#[tokio::test]
async fn structural_queries_agree_with_memory_on_both_fixtures() {
    let mut total_assertions = 0;
    for fixture in ["session-rest-api", "session-drift"] {
        let snap: GraphSnapshot = crate::fixtures::load_snapshot(fixture).unwrap();
        let sid = snap.session_id.clone();

        let batch = snapshot_to_batch(&snap);
        let sqlite = test_store();
        sqlite.init_schema().await.unwrap();
        sqlite.flush(&batch, None).await.unwrap();
        let memory = MemoryStore::new();
        memory.flush(&batch, None).await.unwrap();

        total_assertions += assert_structural_agreement_matrix(&sqlite, &memory, &sid, &snap).await;

        // Deterministic sanity anchors on rest-api (independent of the
        // oracle): fourteen concepts depend on the Canonical hub 1001 (six
        // Dependency sources plus eight Hierarchical children, #36); span
        // = 7 distinct interactions (its own origin excluded) over 30 of
        // 55 minutes.
        if fixture == "session-rest-api" {
            let hub: NodeId = snap
                .concepts
                .iter()
                .find(|c| c.id.0.to_string().ends_with("001001"))
                .unwrap()
                .id;
            assert_eq!(
                sqlite
                    .blast_radius(&sid, hub, Duration::from_secs(0), Timestamp::now())
                    .await
                    .unwrap(),
                14
            );
            let span = sqlite
                .interaction_span(&sid, hub, Duration::from_secs(0), Timestamp::now())
                .await
                .unwrap();
            assert_eq!(span.distinct, 7);
            assert!((span.coverage - 30.0 / 55.0).abs() < 1e-9, "{span:?}");
        }
    }
    // Matrix dimensions: rest-api 34 nodes (22 concepts + 12
    // interactions), drift 11 nodes (9 + 2); 2 ages; 2 queries each ->
    // 45 nodes × 2 × 2 = 180 equality assertions.
    assert_eq!(total_assertions, 180, "matrix dimensions drifted");
}

/// §4.1 errata probe (T3.6): mirror of MemoryStore's
/// `blast_radius_ignores_provenance_derives_edges` against the SQL
/// adapter. §5.7 requires every concept to carry a `Derives` edge
/// (interaction → concept); if blast_radius counted that inbound edge as
/// "another source", every concept would look non-orphaned and Stage-3
/// blast radius would collapse to ~0. The adapter must ignore provenance
/// (`Derives`/`Temporal`) edges exactly like MemoryStore — never
/// un-orphaning a concept through them.
#[cfg(feature = "store-memory")]
#[tokio::test]
async fn blast_radius_errata_derives_must_not_un_orphan() {
    let store = test_store();
    store.init_schema().await.unwrap();
    let sid = SessionId::from("errata-derives");
    let ts = Timestamp::from_ymd_hms(2026, 8, 10, 9, 0, 0).unwrap();
    let i1 = NodeId::new();
    let pillar = NodeId::new();
    let orphan = NodeId::new();
    let alone = NodeId::new();
    let batch = MutationBatch {
        mutation_epoch: 0,
        gc_mark: Default::default(),
        mutations: vec![
            plant_interaction(&sid, i1, None, ts),
            plant_concept(&sid, pillar, i1, "pillar", ConceptType::Entity, ts),
            plant_concept(&sid, orphan, i1, "orphan", ConceptType::Entity, ts),
            plant_concept(&sid, alone, i1, "alone", ConceptType::Entity, ts),
            // pillar -> orphan (Hierarchical): orphan is pillar's child, its
            // one dependent (#36).
            plant_edge(&sid, pillar, orphan, EdgeType::Hierarchical, ts),
            // orphan ALSO has the mandatory §5.7 Derives from its origin
            // interaction — counting it would un-orphan orphan.
            plant_edge(&sid, i1, orphan, EdgeType::Derives, ts),
            // alone has ONLY the Derives provenance: never an orphan of
            // anyone (no structural inbound edge exists at all).
            plant_edge(&sid, i1, alone, EdgeType::Derives, ts),
        ],
    };
    store.flush(&batch, None).await.unwrap();
    let memory = MemoryStore::new();
    memory.flush(&batch, None).await.unwrap();

    for min_age in [Duration::from_secs(0), Duration::from_secs(3600)] {
        let want = memory
            .blast_radius(&sid, pillar, min_age, Timestamp::now())
            .await
            .unwrap();
        assert_eq!(want, 1, "oracle sanity: Derives must not un-orphan");
        let got = store
            .blast_radius(&sid, pillar, min_age, Timestamp::now())
            .await
            .unwrap();
        assert_eq!(
            got, want,
            "SQLite must ignore provenance Derives exactly like MemoryStore (min_age {min_age:?})"
        );
    }
}

/// Issue #35: a dependent is reached through a **structural** edge from
/// the focus (`Dependency`/`Causal`/`Hierarchical`), as Postgres/Cockroach
/// (`BLAST_RADIUS_SQL`), MemoryStore and the graph's `blast_radii` define
/// it. SQLite's first `EXISTS` had no `edge_type` filter, so a concept the
/// focus only co-occurs with (`CoOccurrence`), resembles (`Semantic`) or
/// precedes (`Temporal`) counted as a dependent and inflated Stage 3.
#[cfg(feature = "store-memory")]
#[tokio::test]
async fn blast_radius_counts_only_structural_edges_from_the_focus() {
    let store = test_store();
    store.init_schema().await.unwrap();
    let sid = SessionId::from("structural-only");
    let ts = Timestamp::from_ymd_hms(2026, 8, 10, 9, 0, 0).unwrap();
    let i1 = NodeId::new();
    let pillar = NodeId::new();
    let dep = NodeId::new();
    let co = NodeId::new();
    let sem = NodeId::new();
    let tmp = NodeId::new();
    let made = NodeId::new();
    let maker = NodeId::new();
    let batch = MutationBatch {
        mutation_epoch: 0,
        gc_mark: Default::default(),
        mutations: vec![
            plant_interaction(&sid, i1, None, ts),
            plant_concept(&sid, pillar, i1, "pillar", ConceptType::Entity, ts),
            plant_concept(&sid, dep, i1, "dep", ConceptType::Entity, ts),
            plant_concept(&sid, co, i1, "co", ConceptType::Entity, ts),
            plant_concept(&sid, sem, i1, "sem", ConceptType::Entity, ts),
            plant_concept(&sid, tmp, i1, "tmp", ConceptType::Entity, ts),
            plant_concept(&sid, made, i1, "made", ConceptType::Resource, ts),
            plant_concept(&sid, maker, i1, "maker", ConceptType::Resource, ts),
            // The one real dependent: `dep` depends on the pillar.
            plant_edge(&sid, dep, pillar, EdgeType::Dependency, ts),
            // Causal is provenance in both directions (#36): the pillar
            // producing `made`, or `maker` producing the pillar, confers no
            // load.
            plant_edge(&sid, pillar, made, EdgeType::Causal, ts),
            plant_edge(&sid, maker, pillar, EdgeType::Causal, ts),
            // Non-structural edges from the focus: none of these targets
            // has any structural inbound edge, so a missing filter on the
            // first EXISTS would count each as an exclusive dependent.
            plant_edge(&sid, pillar, co, EdgeType::CoOccurrence, ts),
            plant_edge(&sid, pillar, sem, EdgeType::Semantic, ts),
            plant_edge(&sid, pillar, tmp, EdgeType::Temporal, ts),
        ],
    };
    store.flush(&batch, None).await.unwrap();
    let memory = MemoryStore::new();
    memory.flush(&batch, None).await.unwrap();

    for min_age in [Duration::from_secs(0), Duration::from_secs(3600)] {
        let want = memory
            .blast_radius(&sid, pillar, min_age, Timestamp::now())
            .await
            .unwrap();
        assert_eq!(want, 1, "oracle sanity: only the Dependency source counts");
        let got = store
            .blast_radius(&sid, pillar, min_age, Timestamp::now())
            .await
            .unwrap();
        assert_eq!(
            got, want,
            "SQLite must count structural dependents only, like MemoryStore (min_age {min_age:?})"
        );
    }
}

/// R2-3: `blast_radius` must be session-scoped on the **source** side of
/// both structural subqueries, exactly as Cockroach's `BLAST_RADIUS_SQL`
/// is and as MemoryStore is by construction (it walks one session's
/// snapshot, and its `concept_ids` set holds that session's concepts
/// only).
///
/// `hub -> dep` in session `here` makes `dep` an exclusive dependent, so
/// blast is 1. A second structural edge into `dep` whose **source concept
/// lives in another session** must not un-orphan it: MemoryStore skips
/// that source (not in `concept_ids`), and SQLite used to join `concepts`
/// with no session predicate, satisfy the `NOT EXISTS` arm, and answer 0
/// — under-counting blast, which suppresses Stage-3 promotions and
/// mis-ranks budget demotion. The session-local answer is the contract on
/// every backend.
#[cfg(feature = "store-memory")]
#[tokio::test]
async fn blast_radius_ignores_cross_session_sources_like_memory() {
    let store = test_store();
    store.init_schema().await.unwrap();
    let here = SessionId::from("here");
    let there = SessionId::from("there");
    let ts = Timestamp::from_ymd_hms(2026, 8, 10, 9, 0, 0).unwrap();
    let i1 = NodeId::new();
    let i2 = NodeId::new();
    let hub = NodeId::new();
    let dep = NodeId::new();
    let foreign = NodeId::new();

    let local = MutationBatch {
        mutation_epoch: 0,
        gc_mark: Default::default(),
        mutations: vec![
            plant_interaction(&here, i1, None, ts),
            plant_concept(&here, hub, i1, "hub", ConceptType::Entity, ts),
            plant_concept(&here, dep, i1, "dep", ConceptType::Entity, ts),
            // `dep` depends on `hub` (#36).
            plant_edge(&here, dep, hub, EdgeType::Dependency, ts),
            // An edge recorded in `here` whose source concept belongs to
            // `there` — the schema permits it (edges carry no FK) and
            // `GraphStore::flush` is public. It must not count as a
            // dependent of `hub`.
            plant_edge(&here, foreign, hub, EdgeType::Dependency, ts),
        ],
    };
    let elsewhere = MutationBatch {
        mutation_epoch: 0,
        gc_mark: Default::default(),
        mutations: vec![
            plant_interaction(&there, i2, None, ts),
            plant_concept(&there, foreign, i2, "foreign", ConceptType::Entity, ts),
        ],
    };
    store.flush(&local, None).await.unwrap();
    store.flush(&elsewhere, None).await.unwrap();
    let memory = MemoryStore::new();
    memory.flush(&local, None).await.unwrap();
    memory.flush(&elsewhere, None).await.unwrap();

    let want = memory
        .blast_radius(&here, hub, Duration::from_secs(0), Timestamp::now())
        .await
        .unwrap();
    assert_eq!(
        want, 1,
        "oracle sanity: a foreign-session concept is not a dependent"
    );
    let got = store
        .blast_radius(&here, hub, Duration::from_secs(0), Timestamp::now())
        .await
        .unwrap();
    assert_eq!(
        got, want,
        "SQLite must scope the structural sources to the session, like \
             MemoryStore and Cockroach"
    );
}

/// Edge-age interaction (T3.6 matrix; round-1 review F1 remediation): an
/// AGED inbound structural edge vs a freshly-created one. At min-age 0 the
/// fresh edge counts and un-orphans the target; at 3600s it is filtered
/// out and the orphan still counts. Both cutoffs must agree with
/// MemoryStore on every node.
///
/// Review F1: the span's TWO timestamp gates are discriminated
/// behaviorally, not just textually —
/// * **e-gate:** the fresh edge's source carries a DISTINCT origin
///   interaction (`i2`), so the span set genuinely shrinks at min_age =
///   3600s (aged edge included, fresh edge excluded): `span(orphan).distinct`
///   is 2 at min-age 0 and 1 at 1h. Dropping `e.created_at <= ?` would keep
///   `i2` in the span and fail the anchor (before the fix every origin was
///   `i1`, so the span was identical with or without either gate);
/// * **i-gate probe:** an AGED edge (`probe_src -> probe_victim`) whose
///   origin interaction `i3` is FRESH (created after the 1h cutoff) must be
///   excluded from the span — `span(probe_victim).distinct` is 1 at min-age
///   0 and 0 at 1h. Dropping `i.created_at <= ?` would keep `i3` in the span.
///
/// `blast_radius` is origin-agnostic by contrast: the aged probe edge counts
/// at both ages even though its origin is fresh (the i-gate is span-only,
/// matching MemoryStore).
#[cfg(feature = "store-memory")]
#[tokio::test]
async fn structural_queries_aged_vs_fresh_edge_agree_with_memory() {
    let store = test_store();
    store.init_schema().await.unwrap();
    let sid = SessionId::from("aged-vs-fresh");
    let old_ts = Timestamp::from_ymd_hms(2026, 8, 10, 9, 0, 0).unwrap();
    let now = Timestamp::now();
    let i1 = NodeId::new();
    let i2 = NodeId::new();
    let i3 = NodeId::new();
    let i4 = NodeId::new();
    let pillar = NodeId::new();
    let orphan = NodeId::new();
    let other = NodeId::new();
    let probe_src = NodeId::new();
    let probe_victim = NodeId::new();

    // Base: aged graph — pillar -> orphan (aged edge, aged origin i1) and
    // probe_src -> probe_victim (aged edge, FRESH origin i3: the i-gate
    // probe). `other`'s origin is DISTINCT i2 — the fresh edge's source.
    let base = MutationBatch {
        mutation_epoch: 0,
        gc_mark: Default::default(),
        mutations: vec![
            plant_interaction(&sid, i1, None, old_ts),
            plant_interaction(&sid, i2, None, old_ts),
            plant_interaction(&sid, i3, None, now),
            plant_interaction(&sid, i4, None, old_ts),
            plant_concept(&sid, pillar, i1, "pillar", ConceptType::Entity, old_ts),
            // `orphan` has its own origin (i4) so its dependents' origins
            // (i1, i2) are not excluded as its own (#36).
            plant_concept(&sid, orphan, i4, "orphan", ConceptType::Entity, old_ts),
            plant_concept(&sid, other, i2, "other", ConceptType::Entity, old_ts),
            plant_concept(
                &sid,
                probe_src,
                i3,
                "probe-src",
                ConceptType::Entity,
                old_ts,
            ),
            plant_concept(
                &sid,
                probe_victim,
                i1,
                "probe-victim",
                ConceptType::Entity,
                old_ts,
            ),
            plant_edge(&sid, pillar, orphan, EdgeType::Dependency, old_ts),
            plant_edge(&sid, probe_src, probe_victim, EdgeType::Dependency, old_ts),
        ],
    };
    store.flush(&base, None).await.unwrap();
    let memory = MemoryStore::new();
    memory.flush(&base, None).await.unwrap();
    // Then a genuinely FRESH other -> orphan dependency (created now).
    let fresh = MutationBatch {
        mutation_epoch: 0,
        gc_mark: Default::default(),
        mutations: vec![plant_edge(&sid, other, orphan, EdgeType::Dependency, now)],
    };
    store.flush(&fresh, None).await.unwrap();
    memory.flush(&fresh, None).await.unwrap();

    let one_hour = Duration::from_secs(3600);
    for node in [
        pillar,
        orphan,
        other,
        probe_src,
        probe_victim,
        i1,
        i2,
        i3,
        i4,
    ] {
        for min_age in [Duration::from_secs(0), one_hour] {
            let br = store
                .blast_radius(&sid, node, min_age, Timestamp::now())
                .await
                .unwrap();
            let br_want = memory
                .blast_radius(&sid, node, min_age, Timestamp::now())
                .await
                .unwrap();
            assert_eq!(br, br_want, "blast_radius {node} age {min_age:?}");
            let span = store
                .interaction_span(&sid, node, min_age, Timestamp::now())
                .await
                .unwrap();
            let span_want = memory
                .interaction_span(&sid, node, min_age, Timestamp::now())
                .await
                .unwrap();
            assert_eq!(span, span_want, "interaction_span {node} age {min_age:?}");
        }
    }
    // e-gate discrimination on the SPAN (independent of the oracle):
    // `other`'s DISTINCT origin i2 counts at min-age 0 and must vanish at
    // 1h when the fresh edge is filtered.
    assert_eq!(
        store
            .interaction_span(&sid, orphan, Duration::from_secs(0), Timestamp::now())
            .await
            .unwrap()
            .distinct,
        2,
        "e-gate: fresh edge's distinct origin counts at min_age=0"
    );
    assert_eq!(
        store
            .interaction_span(&sid, orphan, one_hour, Timestamp::now())
            .await
            .unwrap()
            .distinct,
        1,
        "e-gate: fresh edge's distinct origin filtered at min_age=1h"
    );
    // i-gate probe: the AGED probe_src -> probe_victim edge's origin i3 is
    // FRESH, so it is in the span at min-age 0 and must be excluded at 1h.
    assert_eq!(
        store
            .interaction_span(&sid, probe_victim, Duration::from_secs(0), Timestamp::now())
            .await
            .unwrap()
            .distinct,
        1,
        "i-gate: fresh origin counts at min_age=0"
    );
    assert_eq!(
        store
            .interaction_span(&sid, probe_victim, one_hour, Timestamp::now())
            .await
            .unwrap()
            .distinct,
        0,
        "i-gate: aged edge with fresh origin excluded at min_age=1h"
    );
    // blast_radius is origin-agnostic: probe_src's aged edge makes it a
    // dependent of probe_victim at 1h even though its origin is fresh
    // (span-only i-gate, MemoryStore parity).
    assert_eq!(
        store
            .blast_radius(&sid, probe_victim, one_hour, Timestamp::now())
            .await
            .unwrap(),
        1,
        "blast_radius ignores origin age"
    );
    // The age filter is doing real work for blast_radius (independent of
    // the oracle): pillar and other both depend on orphan (#36); with
    // min-age 0 the fresh edge counts, with min-age 1h it is filtered.
    assert_eq!(
        store
            .blast_radius(&sid, orphan, Duration::from_secs(0), Timestamp::now())
            .await
            .unwrap(),
        2,
        "fresh edge counts at min_age=0"
    );
    assert_eq!(
        store
            .blast_radius(&sid, orphan, one_hour, Timestamp::now())
            .await
            .unwrap(),
        1,
        "fresh edge filtered at min_age=1h"
    );
}

/// T3.6 round-1 review F1: text-level lock that the span SQL gates on BOTH
/// timestamps — the edge's AND the origin interaction's (spec §4.1 second
/// errata). Mirror of Cockroach's
/// `structural_query_placeholder_order_and_counts`: a future narrowing that
/// drops either clause fails here even while the fixtures keep every origin
/// older than the cutoff (the behavioral discrimination is covered by
/// [`structural_queries_aged_vs_fresh_edge_agree_with_memory`]).
#[test]
fn structural_span_sql_gates_both_timestamps() {
    // D: each gate resolves the stored instant through the fallback rule
    // (COALESCE(event_time, created_at)), so the assertion tracks the
    // about-time expression, not a bare column.
    let sql = with_dependents(INTERACTION_SPAN_SQL);
    assert!(
        sql.contains("COALESCE(e.event_time, e.created_at) <= ?"),
        "span SQL must gate the EDGE about-time"
    );
    assert!(
        sql.contains("COALESCE(i.event_time, i.created_at) <= ?"),
        "span SQL must gate the ORIGIN-INTERACTION about-time"
    );
    // #36: one dependents set (Dependency sources, Hierarchical children),
    // shared with blast radius, and never Causal or provenance.
    for sql in [sql, with_dependents(BLAST_RADIUS_SQL)] {
        assert!(sql.contains("e.edge_type = 'Dependency'"), "{sql}");
        assert!(sql.contains("e.edge_type = 'Hierarchical'"), "{sql}");
        for absent in [
            "Causal",
            "Derives",
            "Temporal",
            "CoOccurrence",
            "Semantic",
            "SuspectedSupersedes",
        ] {
            assert!(!sql.contains(absent), "{absent} in {sql}");
        }
        assert!(!sql.contains("{DEPENDENTS_CTE}"), "{sql}");
    }
}

/// F5: `concepts.origin_interaction` is a **global** FK, so a concept in
/// session S may legally point at an interaction in session S′. The span
/// CTE must scope the joined interaction to S (the extent CTE always was),
/// otherwise foreign interactions inflate `distinct` and — since their
/// timestamps sit outside S's extent — the coverage ratio, on a population
/// `MemoryStore` (which resolves origins inside the session snapshot only)
/// never sees. Pre-fix this returned `distinct = 3`, coverage clamped from
/// 200.0; MemoryStore returned `distinct = 0`.
#[cfg(feature = "store-memory")]
#[tokio::test]
async fn interaction_span_ignores_cross_session_origin_interactions() {
    let store = test_store();
    store.init_schema().await.unwrap();
    let here = SessionId::from("span-here");
    let there = SessionId::from("span-there");
    let t0 = Timestamp::from_ymd_hms(2026, 8, 10, 9, 0, 0).unwrap();
    let t = |secs: i64| t0 + crate::time::SignedDuration::from_secs(secs);

    // `here` extent is 100s; `there` straddles it by ±10000s, so an
    // unscoped ratio is 20000/100 = 200.0.
    let (h0, h1) = (NodeId::new(), NodeId::new());
    let (b0, b1, b2) = (NodeId::new(), NodeId::new(), NodeId::new());
    let target = NodeId::new();
    let (s0, s1, s2) = (NodeId::new(), NodeId::new(), NodeId::new());
    let mut mutations = vec![
        plant_interaction(&here, h0, None, t(0)),
        plant_interaction(&here, h1, Some(h0), t(100)),
        plant_interaction(&there, b0, None, t(-10_000)),
        plant_interaction(&there, b1, Some(b0), t(0)),
        plant_interaction(&there, b2, Some(b1), t(10_000)),
        plant_concept(&here, target, h0, "target", ConceptType::Entity, t(0)),
    ];
    // Supports live in `here` but their origins point across sessions.
    for (id, origin, name) in [(s0, b0, "s0"), (s1, b1, "s1"), (s2, b2, "s2")] {
        mutations.push(plant_concept(
            &here,
            id,
            origin,
            name,
            ConceptType::Entity,
            t(0),
        ));
        mutations.push(plant_edge(&here, id, target, EdgeType::Dependency, t(0)));
    }
    let batch = MutationBatch {
        mutation_epoch: 0,
        gc_mark: Default::default(),
        mutations,
    };
    store.flush(&batch, None).await.unwrap();
    let memory = MemoryStore::new();
    memory.flush(&batch, None).await.unwrap();

    let got = store
        .interaction_span(&here, target, Duration::from_secs(0), Timestamp::now())
        .await
        .unwrap();
    let want = memory
        .interaction_span(&here, target, Duration::from_secs(0), Timestamp::now())
        .await
        .unwrap();
    assert_eq!(
        got, want,
        "cross-session origins must not diverge from MemoryStore"
    );
    assert_eq!(
        got.distinct, 0,
        "foreign-session origin interactions must not count"
    );
    assert_eq!(got.coverage, 0.0);
    assert!(
        got.coverage <= 1.0,
        "coverage is a ratio of the session's own extent"
    );
}

/// F1: a single-interaction session (temporal extent is one point) with a
/// supported inbound dependency reports coverage 1.0, not 0.0 — parity
/// with MemoryStore and Cockroach (canonization Stage 2 in short
/// sessions), and agreement with MemoryStore's naive answer.
#[cfg(feature = "store-memory")]
#[tokio::test]
async fn interaction_span_single_point_session_coverage_is_one() {
    let store = test_store();
    store.init_schema().await.unwrap();
    let sid = SessionId::from("single-span");
    let ts = Timestamp::from_ymd_hms(2026, 8, 10, 9, 0, 0).unwrap();
    let i1 = NodeId::new();
    let i2 = NodeId::new();
    let pillar = NodeId::new();
    let orphan = NodeId::new();
    let batch = MutationBatch {
        mutation_epoch: 0,
        gc_mark: Default::default(),
        mutations: vec![
            // Two interactions at one instant: a single-point extent, and
            // `pillar` (which depends on `orphan`) is not from `orphan`'s
            // own origin (#36).
            plant_interaction(&sid, i1, None, ts),
            plant_interaction(&sid, i2, None, ts),
            plant_concept(&sid, pillar, i2, "pillar", ConceptType::Entity, ts),
            plant_concept(&sid, orphan, i1, "orphan", ConceptType::Entity, ts),
            Mutation::UpsertEdge {
                edge: Edge {
                    event_time: None,
                    id: NodeId::new(),
                    session_id: sid.clone(),
                    source: pillar,
                    target: orphan,
                    edge_type: EdgeType::Dependency,
                    weight: 1.0,
                    reinforcements: 1,
                    created_at: ts,
                    last_reinforced: ts,
                },
            },
        ],
    };
    store.flush(&batch, None).await.unwrap();
    let memory = MemoryStore::new();
    memory.flush(&batch, None).await.unwrap();

    let span = store
        .interaction_span(&sid, orphan, Duration::from_secs(0), Timestamp::now())
        .await
        .unwrap();
    let span_want = memory
        .interaction_span(&sid, orphan, Duration::from_secs(0), Timestamp::now())
        .await
        .unwrap();
    assert_eq!(span, span_want, "MemoryStore parity");
    assert_eq!(span.distinct, 1);
    assert_eq!(span.coverage, 1.0);

    // Unsupported target: no inbound structural edges -> 0.0 on both.
    let empty = store
        .interaction_span(&sid, pillar, Duration::from_secs(0), Timestamp::now())
        .await
        .unwrap();
    let empty_want = memory
        .interaction_span(&sid, pillar, Duration::from_secs(0), Timestamp::now())
        .await
        .unwrap();
    assert_eq!(empty, empty_want);
    assert_eq!(empty.distinct, 0);
    assert_eq!(empty.coverage, 0.0);
}

/// #36: SQLite answers the shared dependents case
/// (`crate::test_util::dependents`) exactly as MemoryStore does and as the
/// case expects, for every concept and both ages: `Dependency` sources and
/// `Hierarchical` children count (a shared dependent for each pillar);
/// `Causal`, provenance and association edges, a self-loop, a foreign
/// concept and a young edge do not; the span drops the node's own origin, a
/// foreign origin and a young interaction.
#[cfg(feature = "store-memory")]
#[tokio::test]
async fn structural_queries_follow_the_dependents_case_like_memory() {
    use crate::test_util::dependents as case;
    let store = test_store();
    store.init_schema().await.unwrap();
    let memory = MemoryStore::new();
    let batch = case::store_batch();
    store.flush(&batch, None).await.unwrap();
    memory.flush(&batch, None).await.unwrap();
    case::check_contradiction_persistence(&store).await;
    case::check_contradiction_persistence(&memory).await;
    let sid = case::session();
    for (name, age, blast, distinct, coverage) in case::expected_store() {
        let node = case::concept_id(name);
        let got = store
            .blast_radius(&sid, node, age, case::now())
            .await
            .unwrap();
        assert_eq!(got, blast, "blast_radius({name}, {age:?})");
        let span = store
            .interaction_span(&sid, node, age, case::now())
            .await
            .unwrap();
        assert_eq!(span.distinct, distinct, "span distinct({name}, {age:?})");
        assert!(
            (span.coverage - coverage).abs() < 1e-9,
            "span coverage({name}, {age:?}) = {} want {coverage}",
            span.coverage
        );
    }
    let snap = memory.load_session(&sid).await.unwrap();
    for c in &snap.concepts {
        for age in [std::time::Duration::ZERO, case::MIN_AGE] {
            assert_eq!(
                store
                    .blast_radius(&sid, c.id, age, case::now())
                    .await
                    .unwrap(),
                memory
                    .blast_radius(&sid, c.id, age, case::now())
                    .await
                    .unwrap(),
                "blast_radius {} {age:?}",
                c.content
            );
            assert_eq!(
                store
                    .interaction_span(&sid, c.id, age, case::now())
                    .await
                    .unwrap(),
                memory
                    .interaction_span(&sid, c.id, age, case::now())
                    .await
                    .unwrap(),
                "interaction_span {} {age:?}",
                c.content
            );
        }
    }
}

/// #20: the shared supersession case (accessors and audit columns).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn supersession_case() {
    let store = test_store();
    store.init_schema().await.unwrap();
    crate::test_util::supersession::check_accessors(&store).await;
    crate::test_util::supersession::check_reason_persistence(&store).await;
}

/// #198: the shared suspected-supersession edge case.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn suspected_supersession_case() {
    let store = test_store();
    store.init_schema().await.unwrap();
    crate::test_util::suspected::check_round_trip(&store).await;
}

#[tokio::test]
async fn capped_span_follows_window_case() {
    let store = test_store();
    store.init_schema().await.unwrap();
    crate::test_util::dependents::check_window_case(&store).await;
}

#[tokio::test]
async fn capped_span_follows_extents_case() {
    let store = test_store();
    store.init_schema().await.unwrap();
    crate::test_util::dependents::check_extents_case(&store).await;
}

/// #36 PR 3 parity: Stage 1's graph-side count of dependent interactions
/// (`canon::dependent_interaction_counts`, batched over the in-RAM graph) is
/// SQLite's Stage 2 `distinct` for every concept of the shared dependents
/// case, at both ages. The graph cannot hold `G` (foreign origin), whose
/// origin never counts anyway.
#[tokio::test]
async fn stage1_graph_counts_equal_sqlite_span_distinct() {
    use crate::test_util::dependents as case;
    let store = test_store();
    store.init_schema().await.unwrap();
    store.flush(&case::store_batch(), None).await.unwrap();
    let g = case::graph();
    for age in [case::MIN_AGE, std::time::Duration::ZERO] {
        let counts = crate::canon::dependent_interaction_counts(&g, age, case::now());
        for c in g.concepts() {
            let span = store
                .interaction_span(&case::session(), c.id, age, case::now())
                .await
                .unwrap();
            assert_eq!(
                counts.get(&c.id).copied().unwrap_or(0) as u64,
                span.distinct,
                "{} at {age:?}",
                c.content
            );
        }
    }
}

/// #36 PR 3 review L9: SQLite agrees with the graph-side count on rows
/// exactly at the age cutoff (count) and one second younger (do not).
#[tokio::test]
async fn stage1_graph_counts_equal_sqlite_at_the_exact_cutoff() {
    use crate::test_util::dependents as case;
    let store = test_store();
    store.init_schema().await.unwrap();
    store.flush(&case::cutoff_batch(), None).await.unwrap();
    let g = case::cutoff_graph();
    let pillar = case::cutoff_pillar();
    for (age, want) in [(case::MIN_AGE, 2u64), (std::time::Duration::ZERO, 4)] {
        let span = store
            .interaction_span(g.session_id(), pillar, age, case::now())
            .await
            .unwrap();
        assert_eq!(span.distinct, want, "{age:?}");
        assert_eq!(
            crate::canon::dependent_interactions(&g, pillar, age, case::now()) as u64,
            want
        );
    }
}

/// #129 review L5: the keyword leg matches a scoped concept by its content
/// only, never by the `RepoResource:v1:` prefix or JSON tuple of its key,
/// and ties order scoped keys by their tie form (lowercased prefix), not
/// all ahead of legacy keys. SQLite and MemoryStore agree.
#[cfg(feature = "store-memory")]
#[tokio::test]
async fn keyword_leg_matches_scoped_concepts_by_content_only() {
    use crate::graph::resource::scoped_resource_key;
    let sqlite = test_store();
    sqlite.init_schema().await.unwrap();
    let memory = MemoryStore::new();
    let sid = SessionId::from("kw-scoped");
    let i1 = NodeId::new();
    let ts = Timestamp::now();
    let keyed = |id: NodeId, content: &str, key: String| {
        let mut m = plant_concept(&sid, id, i1, content, ConceptType::Resource, ts);
        if let Mutation::UpsertNode {
            node: NodeKind::Concept(c),
        } = &mut m
        {
            c.canonical_key = key;
        }
        m
    };
    let (scoped, aaa, zzz) = (NodeId::new(), NodeId::new(), NodeId::new());
    let batch = MutationBatch {
        mutation_epoch: 0,
        gc_mark: Default::default(),
        mutations: vec![
            plant_interaction(&sid, i1, None, ts),
            keyed(
                scoped,
                "notes.md",
                scoped_resource_key("notes.md", Some("github.com/acme/widgets")).unwrap(),
            ),
            keyed(aaa, "aaa notes", "aaa notes".into()),
            keyed(zzz, "zzz notes", "zzz notes".into()),
        ],
    };
    sqlite.flush(&batch, None).await.unwrap();
    memory.flush(&batch, None).await.unwrap();
    // Tokens only the scoped key's text holds match nothing.
    for token in ["repo", "resource", "v1", "acme", "widgets"] {
        let tokens = vec![token.to_string()];
        let got = sqlite.keyword_candidates(&sid, &tokens, 10).await.unwrap();
        let want = memory.keyword_candidates(&sid, &tokens, 10).await.unwrap();
        assert_eq!(got, want, "{token}");
        assert!(got.is_empty(), "{token}: {got:?}");
    }
    // Content still matches; the three tie on one token, ordered by tie
    // form: "aaa notes" < "reporesource:v1:…" < "zzz notes".
    let tokens = vec!["notes".to_string()];
    let got = sqlite.keyword_candidates(&sid, &tokens, 10).await.unwrap();
    let want = memory.keyword_candidates(&sid, &tokens, 10).await.unwrap();
    assert_eq!(got, want);
    let order: Vec<NodeId> = got.iter().map(|s| s.item).collect();
    assert_eq!(order, [aaa, scoped, zzz]);
}

/// A `Resource` row for `content` under `key`.
#[cfg(feature = "store-memory")]
fn plant_resource(
    sid: &SessionId,
    id: NodeId,
    origin: NodeId,
    content: &str,
    key: String,
    ts: Timestamp,
) -> Mutation {
    let mut m = plant_concept(sid, id, origin, content, ConceptType::Resource, ts);
    if let Mutation::UpsertNode {
        node: NodeKind::Concept(c),
    } = &mut m
    {
        c.canonical_key = key;
    }
    m
}

/// #385: the keyword leg reads an action by its content and the canonical
/// half of its key, never by the `Action:v1:` prefix, so a search for
/// `action` or `v1` does not return every action. Ties order an action by
/// its canonical half, not ahead of every lowercase key as the raw key's
/// capital `A` would. SQLite and MemoryStore agree.
#[cfg(feature = "store-memory")]
#[tokio::test]
async fn keyword_leg_reads_an_action_by_its_text_and_never_by_its_key_prefix() {
    use crate::graph::canonical::{canonical_key, ordered_stems};
    use crate::graph::stored_key::action_key;
    let sqlite = test_store();
    sqlite.init_schema().await.unwrap();
    let memory = MemoryStore::new();
    let sid = SessionId::from("kw-action");
    let i1 = NodeId::new();
    let ts = Timestamp::now();
    let act = |id: NodeId, content: &str| {
        let key = action_key(&canonical_key(content, |_| None), &ordered_stems(content));
        plant_resource(&sid, id, i1, content, key, ts)
    };
    let (there, back, aaa, zzz) = (NodeId::new(), NodeId::new(), NodeId::new(), NodeId::new());
    let batch = MutationBatch {
        mutation_epoch: 0,
        gc_mark: Default::default(),
        mutations: vec![
            plant_interaction(&sid, i1, None, ts),
            act(there, "moved lease from store to graph"),
            act(back, "moved lease from graph to store"),
            plant_resource(&sid, aaa, i1, "aaa lease", "aaa leas".into(), ts),
            plant_resource(&sid, zzz, i1, "zzz lease", "zzz leas".into(), ts),
        ],
    };
    sqlite.flush(&batch, None).await.unwrap();
    memory.flush(&batch, None).await.unwrap();
    for token in ["action", "v1", "action:v1"] {
        let tokens = vec![token.to_string()];
        let got = sqlite.keyword_candidates(&sid, &tokens, 10).await.unwrap();
        let want = memory.keyword_candidates(&sid, &tokens, 10).await.unwrap();
        assert_eq!(got, want, "{token}");
        assert!(got.is_empty(), "{token}: {got:?}");
    }
    // A word of the text matches both actions and no more.
    let tokens = vec!["graph".to_string()];
    let got = sqlite.keyword_candidates(&sid, &tokens, 10).await.unwrap();
    let want = memory.keyword_candidates(&sid, &tokens, 10).await.unwrap();
    assert_eq!(got, want);
    let mut found: Vec<NodeId> = got.iter().map(|s| s.item).collect();
    found.sort_by_key(|id| id.0);
    let mut both = vec![there, back];
    both.sort_by_key(|id| id.0);
    assert_eq!(found, both);
    // A word all four hold: they tie on it, and the actions sort by their
    // canonical half `from graph leas move store`, between `aaa leas` and
    // `zzz leas`.
    let tokens = vec!["lease".to_string()];
    let got = sqlite.keyword_candidates(&sid, &tokens, 10).await.unwrap();
    let want = memory.keyword_candidates(&sid, &tokens, 10).await.unwrap();
    assert_eq!(got, want);
    let order: Vec<NodeId> = got.iter().map(|s| s.item).collect();
    assert_eq!(order.len(), 4, "{got:?}");
    assert_eq!((order[0], order[3]), (aaa, zzz), "{got:?}");
}

/// The SQL the stores use to read a stored key agrees with the Rust helper
/// (`stored_key::keyword_key`, `tie_form`, `lookup_key`) on every shape of
/// key: plain, scoped, an action, one with a NUL or a multi-byte character
/// in it, the action prefix with no tab (plain text), and a plain key that
/// holds a tab. The PostgreSQL and CockroachDB SQL runs here too, with the
/// two functions SQLite spells otherwise, on every key those stores can hold
/// (a text with a NUL they refuse).
#[tokio::test]
async fn the_key_sql_reads_a_stored_key_as_the_rust_helper_does() {
    use crate::graph::stored_key::{keyword_key, lookup_key, tie_form, KeySql};
    let store = test_store();
    store.init_schema().await.unwrap();
    let keys = [
        "leas store",
        "RepoResource:v1:[\"github.com/x/y\",\"src/main.rs\"]",
        "Action:v1:from graph leas move store\tmove leas from store graph",
        "Action:v1:./x\u{0}.rs fix\tfix ./x\u{0}.rs",
        "Action:v1:caf\u{e9} \u{79df}\t\u{79df} caf\u{e9}",
        "Action:v1:\t",
        "Action:v1:no tab here",
        "action:v1:lower\tcase",
        "plain\tkey with a tab",
        "",
    ];
    for dialect in [KeySql::Sqlite, KeySql::Postgres] {
        let sql = format!(
            "SELECT {}, {}, {} FROM (SELECT ?1 AS canonical_key)",
            dialect.keyword_key(),
            dialect.tie_form(),
            dialect.lookup_key_is("?2"),
        )
        .replace("strpos(", "instr(")
        .replace("chr(", "char(");
        for key in keys {
            if dialect == KeySql::Postgres && key.contains('\u{0}') {
                continue;
            }
            for probe in [lookup_key(key), key, "./x", "something else"] {
                let (keyword, tie, is): (String, String, bool) =
                    sqlx::query_as(sqlx::AssertSqlSafe(sql.clone()))
                        .bind(key)
                        .bind(probe)
                        .fetch_one(store.pool())
                        .await
                        .unwrap();
                assert_eq!(keyword, keyword_key(key).unwrap_or(""), "{key:?}");
                assert_eq!(tie, tie_form(key), "{key:?}");
                assert_eq!(is, probe == lookup_key(key), "{key:?} read as {probe:?}");
            }
        }
    }
}

/// #385: the unique index over labels still rejects a second row with one
/// action key, and takes two actions in reversed word orders, on SQLite as
/// in the graph's own insert gate. A reload returns the keys unchanged.
#[tokio::test]
async fn two_reversed_actions_flush_and_reload_and_a_second_row_with_one_action_key_does_not() {
    use crate::graph::canonical::{canonical_key, ordered_stems};
    use crate::graph::stored_key::action_key;
    let store = test_store();
    store.init_schema().await.unwrap();
    let sid = SessionId::from("action-unique");
    let i1 = NodeId::new();
    let ts = Timestamp::now();
    let key =
        |content: &str| action_key(&canonical_key(content, |_| None), &ordered_stems(content));
    let row = |id: NodeId, content: &str| {
        let mut m = plant_concept(&sid, id, i1, content, ConceptType::Resource, ts);
        if let Mutation::UpsertNode {
            node: NodeKind::Concept(c),
        } = &mut m
        {
            c.canonical_key = key(content);
        }
        m
    };
    let batch = |mutations| MutationBatch {
        mutation_epoch: 0,
        gc_mark: Default::default(),
        mutations,
    };
    const THERE: &str = "moved lease from store to graph";
    const BACK: &str = "moved lease from graph to store";
    let (there, back) = (NodeId::new(), NodeId::new());
    store
        .flush(
            &batch(vec![
                plant_interaction(&sid, i1, None, ts),
                row(there, THERE),
                row(back, BACK),
            ]),
            None,
        )
        .await
        .expect("two reversed actions");
    let err = store
        .flush(
            &batch(vec![row(
                NodeId::new(),
                "Moved the lease from store to graph",
            )]),
            None,
        )
        .await
        .expect_err("a second row with the first action's key");
    assert!(matches!(err, StoreError::Constraint(_)), "{err:?}");
    // What a build before #385 writes for the first action when it runs on
    // this store: a Resource under the plain key. The index reads the raw
    // key and takes it; the load check is what refuses the pair
    // (`graph::tests::structure`).
    let plain = NodeId::new();
    let mut old = plant_concept(&sid, plain, i1, THERE, ConceptType::Resource, ts);
    if let Mutation::UpsertNode {
        node: NodeKind::Concept(c),
    } = &mut old
    {
        c.canonical_key = canonical_key(THERE, |_| None);
    }
    store
        .flush(&batch(vec![old]), None)
        .await
        .expect("the index does not see the pair");
    store
        .flush(&batch(vec![Mutation::DeleteNode { id: plain }]), None)
        .await
        .unwrap();

    let snap = store.load_session(&sid).await.unwrap();
    let mut stored: Vec<(NodeId, String)> = snap
        .concepts
        .iter()
        .map(|c| (c.id, c.canonical_key.clone()))
        .collect();
    stored.sort_by_key(|(id, _)| id.0);
    let mut want = vec![(there, key(THERE)), (back, key(BACK))];
    want.sort_by_key(|(id, _)| id.0);
    assert_eq!(stored, want);
}

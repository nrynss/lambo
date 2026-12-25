//! Nodes, edges and invariants: inserts, reinforcement, adjacency,
//! removal and cycle detection.

use super::*;

#[test]
fn contradictions_are_directed_concept_edges_with_natural_key_replay() {
    let (mut g, iid, older) = small_graph();
    let c = concept(2, iid, "contrary assertion");
    let newer = c.id;
    g.insert_concept(c, iid).unwrap();
    g.upsert_edge(edge(1, newer, older, EdgeType::Contradicts, 0.5))
        .unwrap();
    g.upsert_edge(edge(2, newer, older, EdgeType::Contradicts, 0.5))
        .unwrap();
    assert_eq!(
        g.edge_count(),
        3,
        "two provenance edges plus one contradiction"
    );
    assert!(g
        .edge_between(older, newer, EdgeType::Contradicts)
        .is_none());
    for kinds in [CAUSAL_DEPENDENCY, HIERARCHICAL] {
        assert!(g.cycle_neighbors(newer, kinds).is_empty());
        assert!(g.cycle_neighbors(older, kinds).is_empty());
    }
    for (a, b) in [(iid, older), (older, iid)] {
        let err = g
            .upsert_edge(edge(3, a, b, EdgeType::Contradicts, 0.5))
            .unwrap_err();
        assert!(err.to_string().contains("Concept -> Concept"));
    }
    let restored = Graph::from_snapshot(g.snapshot()).unwrap();
    assert!(restored
        .edge_between(newer, older, EdgeType::Contradicts)
        .is_some());
    restored.assert_invariants().unwrap();
}

#[test]
fn empty_graph_is_consistent() {
    let g = Graph::new(sid());
    assert!(g.is_empty());
    assert_eq!(g.epoch(), 0);
    assert_eq!(g.log_len(), 0);
    g.assert_invariants().unwrap();
}

#[test]
fn insert_interaction_builds_chain_and_temporal_edge() {
    let mut g = Graph::new(sid());
    let i1 = interaction(1, None, 0);
    let i2 = interaction(2, Some(i1.id), 5);
    let i1_id = i1.id;
    let i2_id = i2.id;
    g.insert_interaction(i1).unwrap();
    assert_eq!(g.temporal_chain(), &[i1_id]);
    g.insert_interaction(i2).unwrap();
    assert_eq!(g.temporal_chain(), &[i1_id, i2_id]);
    // Structural Temporal edge exists: i2 -> i1.
    let e = g
        .edge_between(i2_id, i1_id, EdgeType::Temporal)
        .expect("temporal edge");
    assert_eq!(e.weight, 1.0);
    assert_eq!(g.edge_count(), 1);
    g.assert_invariants().unwrap();
}

#[test]
fn insert_interaction_rejects_bad_chain_positions() {
    let mut g = Graph::new(sid());
    // First interaction must have previous_id None.
    let i1 = interaction(1, Some(uid(99)), 0);
    assert!(g.insert_interaction(i1).is_err());
    g.assert_invariants().unwrap();

    let i1 = interaction(1, None, 0);
    let i1_id = i1.id;
    g.insert_interaction(i1).unwrap();

    // Non-first without previous_id.
    let bad = interaction(2, None, 5);
    assert!(g.insert_interaction(bad).is_err());
    // Non-first with a previous that is not the tail.
    let bad = interaction(2, Some(uid(999)), 5);
    assert!(g.insert_interaction(bad).is_err());
    // Chain unchanged after rejections.
    assert_eq!(g.temporal_chain(), &[i1_id]);
    assert_eq!(g.edge_count(), 0);
    g.assert_invariants().unwrap();
}

#[test]
fn reupsert_interaction_is_idempotent() {
    let mut g = Graph::new(sid());
    let i1 = interaction(1, None, 0);
    let i2 = interaction(2, Some(i1.id), 5);
    g.insert_interaction(i1.clone()).unwrap();
    g.insert_interaction(i2.clone()).unwrap();

    // Same position re-upsert: ok, single chain entry.
    g.insert_interaction(i2.clone()).unwrap();
    assert_eq!(g.temporal_chain(), &[i1.id, i2.id]);
    assert_eq!(g.node_count(), 2);
    g.assert_invariants().unwrap();

    // Changing position is rejected.
    let moved = interaction(2, None, 5);
    assert!(g.insert_interaction(moved).is_err());
}

#[test]
fn insert_concept_creates_derives_edge() {
    let (g, iid, cid) = small_graph();
    let d = g
        .edge_between(iid, cid, EdgeType::Derives)
        .expect("derives");
    assert_eq!(d.weight, 0.9);
    assert_eq!(g.edge_count(), 1);
    g.assert_invariants().unwrap();
}

#[test]
fn insert_concept_enforces_partial_canonical_key_uniqueness() {
    let mut g = Graph::new(sid());
    let i1 = interaction(1, None, 0);
    let iid = i1.id;
    g.insert_interaction(i1).unwrap();

    // Two labels with the same canonical key -> rejected in any word order
    // (#375; the statement cases are in `canonical/statement_tests.rs`).
    let mut c1 = concept(1, iid, "user schema");
    c1.canonical_key = "schema user".into();
    g.insert_concept(c1, iid).unwrap();
    let mut c2 = concept(2, iid, "schema user");
    c2.canonical_key = "schema user".into();
    let err = g.insert_concept(c2, iid).unwrap_err().to_string();
    assert!(err.contains("collides"), "{err}");
    // Rejection leaves the graph unchanged.
    assert_eq!(g.node_count(), 2);
    // Same-id re-upsert is idempotent and allowed (not a collision).
    let mut c1b = concept(1, iid, "user schema");
    c1b.canonical_key = "schema user".into();
    g.insert_concept(c1b, iid).unwrap();
    assert_eq!(g.node_count(), 2);

    // Observations are exempt (demote creates context-overflow duplicates
    // by design — muse-spark M2): two Observations sharing a key are fine.
    let mut o1 = concept(3, iid, "drift note");
    o1.concept_type = ConceptType::Observation;
    o1.canonical_key = "note".into();
    g.insert_concept(o1, iid).unwrap();
    let mut o2 = concept(4, iid, "drift note");
    o2.concept_type = ConceptType::Observation;
    o2.canonical_key = "note".into();
    g.insert_concept(o2, iid).unwrap();
    // Observation + Entity sharing a key: only one non-Observation row.
    let mut o3 = concept(5, iid, "schema user");
    o3.concept_type = ConceptType::Observation;
    o3.canonical_key = "schema user".into();
    g.insert_concept(o3, iid).unwrap();
    g.assert_invariants().unwrap();
}

/// #102: the canonical-key index follows every way a concept enters, changes
/// type, or leaves, and answers what the old whole-graph scan answered.
#[test]
fn the_canonical_key_index_follows_inserts_retypes_and_removals() {
    let mut g = Graph::new(sid());
    let i1 = interaction(1, None, 0);
    let iid = i1.id;
    g.insert_interaction(i1).unwrap();

    let mut c = concept(1, iid, "user schema");
    c.canonical_key = "schema user".into();
    let cid = c.id;
    g.insert_concept(c.clone(), iid).unwrap();
    assert_eq!(g.concept_by_key("schema user"), Some(cid));
    assert_eq!(g.concept_by_key("absent"), None);

    // Re-upserted as an Observation (a demotion): no longer matchable.
    let mut demoted = c.clone();
    demoted.concept_type = ConceptType::Observation;
    g.insert_concept(demoted, iid).unwrap();
    assert_eq!(g.concept_by_key("schema user"), None);
    g.assert_invariants().unwrap();

    // Back to an Entity under a new key: the old key is gone.
    let mut rekeyed = c.clone();
    rekeyed.canonical_key = "schema account".into();
    g.insert_concept(rekeyed, iid).unwrap();
    assert_eq!(g.concept_by_key("schema user"), None);
    assert_eq!(g.concept_by_key("schema account"), Some(cid));
    g.assert_invariants().unwrap();

    g.remove_node(cid).unwrap();
    assert_eq!(g.concept_by_key("schema account"), None);
    g.assert_invariants().unwrap();
}

#[cfg(feature = "fixtures")]
#[test]
fn assert_invariants_rejects_duplicate_canonical_keys_on_load() {
    // A loaded snapshot with two non-Observation concepts sharing a key
    // must fail assert_invariants (from_snapshot -> invariant check).
    let mut snap = crate::fixtures::load_snapshot("session-rest-api").unwrap();
    let mut clone = snap.concepts[0].clone();
    clone.id = NodeId::new();
    clone.content = "colliding clone".into();
    snap.concepts.push(clone);
    let err = Graph::from_snapshot(snap).unwrap_err().to_string();
    assert!(err.contains("canonical_key"), "{err}");
}

#[test]
fn insert_concept_rejects_missing_or_non_interaction_origin() {
    let mut g = Graph::new(sid());
    let i1 = interaction(1, None, 0);
    let iid = i1.id;
    g.insert_interaction(i1).unwrap();

    // Missing origin.
    let c = concept(1, uid(555), "orphan");
    assert!(g.insert_concept(c, uid(555)).is_err());
    // Origin that exists but is a concept, not an interaction.
    let c1 = concept(1, iid, "first");
    let c1_id = c1.id;
    g.insert_concept(c1, iid).unwrap();
    let c2 = concept(2, c1_id, "second");
    assert!(g.insert_concept(c2, c1_id).is_err());
    g.assert_invariants().unwrap();
}

#[test]
fn reupsert_concept_reinforces_derives() {
    let mut g = Graph::new(sid());
    let i1 = interaction(1, None, 0);
    let iid = i1.id;
    g.insert_interaction(i1).unwrap();
    let c = concept(1, iid, "user schema");
    let cid = c.id;
    g.insert_concept(c.clone(), iid).unwrap();
    g.insert_concept(c, iid).unwrap();

    assert_eq!(g.node_count(), 2);
    assert_eq!(g.edge_count(), 1);
    let d = g.edge_between(iid, cid, EdgeType::Derives).unwrap();
    assert_eq!(d.reinforcements, 2);
    assert_eq!(d.weight, (0.9 + REINFORCE_BUMP).min(MAX_EDGE_WEIGHT));
    g.assert_invariants().unwrap();
}

#[test]
fn duplicate_edge_reinforces_in_place() {
    let mut g = Graph::new(sid());
    let i1 = interaction(1, None, 0);
    let iid = i1.id;
    g.insert_interaction(i1).unwrap();
    let c1 = concept(1, iid, "user schema");
    let cid = c1.id;
    g.insert_concept(c1, iid).unwrap();
    let c2 = concept(2, iid, "auth middleware");
    let c2id = c2.id;
    g.insert_concept(c2, iid).unwrap();

    let e1 = edge(1, cid, c2id, EdgeType::CoOccurrence, 0.5);
    let e1_created = e1.created_at;
    g.upsert_edge(e1.clone()).unwrap();
    let mut e2 = edge(2, cid, c2id, EdgeType::CoOccurrence, 0.5);
    e2.last_reinforced = ts(99);
    g.upsert_edge(e2).unwrap();

    // Single edge, reinforced in place.
    assert_eq!(g.edge_count(), 3); // derives x2 + cooccurrence
    let e = g.edge_between(cid, c2id, EdgeType::CoOccurrence).unwrap();
    assert_eq!(e.reinforcements, 2);
    assert_eq!(e.weight, 0.5 + REINFORCE_BUMP);
    assert_eq!(e.created_at, e1_created);
    assert_eq!(e.last_reinforced, ts(99));
    // Original id wins.
    assert_eq!(e.id, e1.id);
    g.assert_invariants().unwrap();
}

/// D-R1-4: the reinforcement arm mutates only weight/reinforcements/
/// last_reinforced, so the ORIGINAL edge's event_time survives — but that
/// is three assignments away from copying incoming fields. Pin it: an
/// edge written under a historical (event-timed) interaction keeps its
/// stamp when reinforced from a differently-timed one; only the fields
/// reinforcement owns move.
#[test]
fn reinforcement_preserves_the_original_edge_event_time() {
    let mut g = Graph::new(sid());
    let i1 = interaction(1, None, 0);
    let iid = i1.id;
    g.insert_interaction(i1).unwrap();
    let c1 = concept(1, iid, "user schema");
    let cid = c1.id;
    g.insert_concept(c1, iid).unwrap();
    let c2 = concept(2, iid, "auth middleware");
    let c2id = c2.id;
    g.insert_concept(c2, iid).unwrap();

    // Written under a historical turn: about-time long before flush time.
    let original_about = ts(-100_000);
    let mut e1 = edge(1, cid, c2id, EdgeType::CoOccurrence, 0.5);
    e1.event_time = Some(original_about.into());
    g.upsert_edge(e1.clone()).unwrap();

    // Reinforced from a DIFFERENTLY-timed turn: incoming edge carries the
    // new interaction's event_time, which must be ignored.
    let reinforcer_about = ts(500);
    assert_ne!(reinforcer_about, original_about);
    let mut e2 = edge(2, cid, c2id, EdgeType::CoOccurrence, 0.9);
    e2.event_time = Some(reinforcer_about.into());
    e2.last_reinforced = ts(99);
    g.upsert_edge(e2).unwrap();

    let e = g.edge_between(cid, c2id, EdgeType::CoOccurrence).unwrap();
    assert_eq!(e.reinforcements, 2, "the duplicate reinforced in place");
    assert_eq!(
        e.event_time,
        Some(original_about.into()),
        "reinforcement must not re-age the edge onto the incoming turn's clock"
    );
    assert_eq!(e.created_at, e1.created_at, "original created_at preserved");
    assert_eq!(e.last_reinforced, ts(99));
    assert_eq!(e.weight, 0.5 + REINFORCE_BUMP, "incoming weight ignored");
    g.assert_invariants().unwrap();
}

#[test]
fn edge_weight_normalization() {
    let (mut g, iid, cid) = small_graph();
    let c2 = concept(2, iid, "auth middleware");
    let c2id = c2.id;
    g.insert_concept(c2, iid).unwrap();

    // NaN and +Inf clamp to 0.0.
    let nan = edge(1, cid, c2id, EdgeType::Semantic, f64::NAN);
    g.upsert_edge(nan).unwrap();
    let e = g.edge_between(cid, c2id, EdgeType::Semantic).unwrap();
    assert_eq!(e.weight, 0.0);

    let inf = edge(2, cid, c2id, EdgeType::Hierarchical, f64::INFINITY);
    g.upsert_edge(inf).unwrap();
    let e = g.edge_between(cid, c2id, EdgeType::Hierarchical).unwrap();
    assert_eq!(e.weight, 0.0);

    // Negative (and -Inf) rejected.
    let neg = edge(3, cid, c2id, EdgeType::Causal, -1.0);
    assert!(g.upsert_edge(neg).is_err());
    let neg_inf = edge(4, cid, c2id, EdgeType::Dependency, f64::NEG_INFINITY);
    assert!(g.upsert_edge(neg_inf).is_err());
    g.assert_invariants().unwrap();
}

#[test]
fn upsert_edge_validates_endpoints_and_session() {
    let (mut g, iid, cid) = small_graph();
    let c2 = concept(2, iid, "auth middleware");
    let c2id = c2.id;
    g.insert_concept(c2, iid).unwrap();

    // Missing source / target.
    assert!(g
        .upsert_edge(edge(1, uid(900), c2id, EdgeType::Causal, 0.5))
        .is_err());
    assert!(g
        .upsert_edge(edge(2, cid, uid(900), EdgeType::Causal, 0.5))
        .is_err());

    // Session mismatch.
    let mut bad = edge(3, cid, c2id, EdgeType::Causal, 0.5);
    bad.session_id = SessionId::from("other");
    assert!(g.upsert_edge(bad).is_err());
    g.assert_invariants().unwrap();
}

#[test]
fn record_edge_rejects_type_invalid_endpoints() {
    // GRAPH-2: spec §5 pins what each edge type connects; the write gate
    // must reject type-invalid endpoint pairs instead of storing them (they
    // would pollute recall BFS permanently).
    let (mut g, iid, cid) = small_graph();
    let c2 = concept(2, iid, "auth middleware");
    let c2id = c2.id;
    g.insert_concept(c2, iid).unwrap();

    // Concept-only edge types from/to an interaction.
    let err = g
        .upsert_edge(edge(1, iid, c2id, EdgeType::Semantic, 0.5))
        .unwrap_err()
        .to_string();
    assert!(err.contains("Concept -> Concept"), "{err}");
    let err = g
        .upsert_edge(edge(2, c2id, iid, EdgeType::Causal, 0.5))
        .unwrap_err()
        .to_string();
    assert!(err.contains("Concept -> Concept"), "{err}");
    // Temporal must connect interactions.
    let err = g
        .upsert_edge(edge(3, iid, cid, EdgeType::Temporal, 0.5))
        .unwrap_err()
        .to_string();
    assert!(err.contains("Interaction -> Interaction"), "{err}");
    // Derives must connect interaction -> concept.
    let err = g
        .upsert_edge(edge(4, cid, c2id, EdgeType::Derives, 0.5))
        .unwrap_err()
        .to_string();
    assert!(err.contains("Interaction -> Concept"), "{err}");
    // A legal Concept -> Concept edge still writes.
    g.upsert_edge(edge(5, cid, c2id, EdgeType::Semantic, 0.5))
        .unwrap();
    // Nothing was written by the rejected attempts (derives x2 + semantic).
    assert_eq!(g.edge_count(), 3);
    g.assert_invariants().unwrap();
}

#[test]
fn assert_invariants_flags_type_invalid_edges() {
    // GRAPH-2: assert_invariants must catch the class even if an edge got
    // into the graph another way (record_edge rejects it, so inject into the
    // private indexes directly — defense for future load-path bugs).
    let (mut g, iid, _) = small_graph();
    let c2 = concept(2, iid, "auth middleware");
    let c2id = c2.id;
    g.insert_concept(c2, iid).unwrap();
    let bad = edge(9, iid, c2id, EdgeType::Semantic, 0.5);
    g.edges.insert(bad.id, bad.clone());
    g.edge_keys
        .insert((bad.source, bad.target, bad.edge_type), bad.id);
    g.add_adjacency(bad.source, bad.target, bad.edge_type);
    let err = g.assert_invariants().unwrap_err().to_string();
    assert!(err.contains("Semantic edge must connect"), "{err}");
}

/// CONC-1: `incident_edges` must read the **adjacency index**, not scan the
/// edge set. Structural, not timing-based: an edge present in `edges` +
/// `edge_keys` but *absent* from the adjacency maps is invisible to an
/// index-backed lookup and visible to a `edges.values()` filter — so this
/// fails on the pre-fix implementation and passes on the index-backed one.
///
/// The daemon calls this per concept in every detector and in `rescore`, so
/// the scan made each pass `O(nodes × edges)` and held the graph lock for
/// hundreds of milliseconds per cycle at 4k concepts (§6.4's second clause).
#[test]
fn incident_edges_reads_the_adjacency_index_not_the_edge_map() {
    let (mut g, iid, cid) = small_graph();
    let c2 = concept(2, iid, "api layer");
    let c2id = c2.id;
    g.insert_concept(c2, iid).unwrap();
    g.upsert_edge(edge(1, cid, c2id, EdgeType::Dependency, 0.7))
        .unwrap();

    let via_index: Vec<NodeId> = g.incident_edges(cid).iter().map(|e| e.id).collect();
    // Ground truth for this graph: the Derives provenance edge + the
    // Dependency edge, id-ascending.
    let mut expected: Vec<NodeId> = g
        .edges
        .values()
        .filter(|e| e.source == cid || e.target == cid)
        .map(|e| e.id)
        .collect();
    expected.sort_by_key(|id| id.0);
    assert_eq!(via_index, expected, "index-backed lookup must be complete");

    // Now desynchronize: an edge in `edges`/`edge_keys` but not in the
    // adjacency maps. An index-backed reader cannot see it; a full scan can.
    let ghost = edge(99, c2id, cid, EdgeType::Causal, 0.6);
    let ghost_id = ghost.id;
    g.edges.insert(ghost_id, ghost.clone());
    g.edge_keys
        .insert((ghost.source, ghost.target, ghost.edge_type), ghost_id);

    assert!(
        !g.incident_edges(cid).iter().any(|e| e.id == ghost_id),
        "incident_edges must be sourced from the adjacency index — a scan of \
             the edge map would surface the un-indexed edge"
    );
    assert_eq!(
        g.incident_edges(cid).len(),
        expected.len(),
        "and the indexed set is unchanged"
    );
}

/// CONC-1: routing through the index must not change the id-ascending
/// contract existing callers rely on, including with a self-loop (which
/// appears in both the out and in maps and must appear once).
#[test]
fn incident_edges_stay_id_ascending_and_deduplicated() {
    let mut g = Graph::new(sid());
    let i1 = interaction(1, None, 0);
    let iid = i1.id;
    g.insert_interaction(i1).unwrap();
    let hub = concept(1, iid, "hub");
    let hub_id = hub.id;
    g.insert_concept(hub, iid).unwrap();
    // Spokes attached in descending id order so insertion order and id
    // order disagree.
    for n in (2..=6u64).rev() {
        let c = concept(n, iid, &format!("spoke {n}"));
        let cid = c.id;
        g.insert_concept(c, iid).unwrap();
        g.upsert_edge(edge(100 + n, hub_id, cid, EdgeType::Dependency, 0.7))
            .unwrap();
    }
    // A self-loop: present in both adjacency directions.
    g.edges.insert(
        uid(777),
        Edge {
            id: uid(777),
            ..edge(777, hub_id, hub_id, EdgeType::CoOccurrence, 0.6)
        },
    );
    g.edge_keys
        .insert((hub_id, hub_id, EdgeType::CoOccurrence), uid(777));
    g.add_adjacency(hub_id, hub_id, EdgeType::CoOccurrence);

    let ids: Vec<NodeId> = g.incident_edges(hub_id).iter().map(|e| e.id).collect();
    let mut sorted = ids.clone();
    sorted.sort_by_key(|id| id.0);
    assert_eq!(ids, sorted, "id-ascending order is part of the contract");
    assert_eq!(
        ids.iter().filter(|id| **id == uid(777)).count(),
        1,
        "a self-loop must appear exactly once"
    );
}

#[test]
fn remove_node_cleans_incident_edges() {
    let mut g = Graph::new(sid());
    let i1 = interaction(1, None, 0);
    let i2 = interaction(2, Some(i1.id), 5);
    let i2id = i2.id;
    g.insert_interaction(i1).unwrap();
    g.insert_interaction(i2).unwrap();
    let c = concept(1, i2id, "user schema");
    let cid = c.id;
    g.insert_concept(c, i2id).unwrap();

    // Extra concept-to-concept edge.
    let c2 = concept(2, i2id, "api layer");
    let c2id = c2.id;
    g.insert_concept(c2, i2id).unwrap();
    g.upsert_edge(edge(1, cid, c2id, EdgeType::Dependency, 0.7))
        .unwrap();
    g.upsert_edge(edge(2, c2id, cid, EdgeType::Dependency, 0.7))
        .unwrap();

    // Remove c2: both dependency edges must go; Derives (i2 -> c2) must go too.
    let edges_before = g.edge_count();
    g.remove_node(c2id).unwrap();
    assert_eq!(g.node_count(), 3); // i1, i2, c
    assert!(g.node(c2id).is_none());
    assert_eq!(g.edge_count(), edges_before - 3);
    assert!(g.edge_between(i2id, c2id, EdgeType::Derives).is_none());
    assert!(g.edge_between(cid, c2id, EdgeType::Dependency).is_none());
    assert!(g.out_neighbors(cid).is_empty());
    assert!(g.in_neighbors(c2id).is_empty());
    g.assert_invariants().unwrap();
}

#[test]
fn remove_missing_node_or_edge_errors() {
    let (mut g, _, _) = small_graph();
    assert!(g.remove_node(uid(999)).is_err());
    assert!(g.remove_edge(uid(999)).is_err());
    g.assert_invariants().unwrap();
}

#[test]
fn remove_node_rejects_interactions() {
    let (mut g, iid, _) = small_graph();
    // Interactions are append-only in v0.1 (spec §9: compaction is cut).
    // Removing one would leave a dangling previous_id in the chain — rejected
    // at write time, not detected lazily (adve-review T2.1 S2).
    let err = g.remove_node(iid).unwrap_err().to_string();
    assert!(err.contains("append-only"), "{err}");
    // Nothing changed.
    assert_eq!(g.node_count(), 2);
    assert_eq!(g.edge_count(), 1);
    g.assert_invariants().unwrap();
}

#[test]
fn cycle_is_detected_by_assert_invariants() {
    let (mut g, iid, cid) = small_graph();
    let c2 = concept(2, iid, "auth middleware");
    let c2id = c2.id;
    g.insert_concept(c2, iid).unwrap();

    // A -> B -> A dependency cycle. upsert_edge stores it; write-time rejection
    // is record_action's (T2.4); assert_invariants must flag it.
    g.upsert_edge(edge(1, cid, c2id, EdgeType::Dependency, 0.7))
        .unwrap();
    g.upsert_edge(edge(2, c2id, cid, EdgeType::Dependency, 0.7))
        .unwrap();
    let err = g.assert_invariants().unwrap_err().to_string();
    assert!(err.contains("cycle"), "{err}");
}

#[test]
fn hierarchical_cycle_is_detected_by_assert_invariants() {
    let (mut g, iid, cid) = small_graph();
    let c2 = concept(2, iid, "auth middleware");
    let c2id = c2.id;
    g.insert_concept(c2, iid).unwrap();

    // A parent-of B parent-of A is semantically nonsensical. upsert_edge stores
    // it; assert_invariants must flag it (adve-review T2.1 M1).
    g.upsert_edge(edge(1, cid, c2id, EdgeType::Hierarchical, 0.7))
        .unwrap();
    g.upsert_edge(edge(2, c2id, cid, EdgeType::Hierarchical, 0.7))
        .unwrap();
    let err = g.assert_invariants().unwrap_err().to_string();
    assert!(err.contains("cycle"), "{err}");
}

/// #325: a cycle that mixes `Hierarchical` with `Dependency` or `Causal`
/// is not a violation. The write gates check the two conditions
/// separately, and so does the load (`Cite.lean`: `LoadOk`,
/// `child_cites_parent_loadOk`).
#[test]
fn a_mixed_kind_cycle_is_not_a_violation() {
    let (mut g, iid, cid) = small_graph();
    let c2 = concept(2, iid, "auth middleware");
    let c2id = c2.id;
    g.insert_concept(c2, iid).unwrap();
    // cid parent-of c2, c2 depends on cid.
    g.upsert_edge(edge(1, cid, c2id, EdgeType::Hierarchical, 0.7))
        .unwrap();
    g.upsert_edge(edge(2, c2id, cid, EdgeType::Dependency, 0.7))
        .unwrap();
    g.assert_invariants().unwrap();
    // And with Causal in place of Dependency.
    g.upsert_edge(edge(3, c2id, cid, EdgeType::Causal, 0.7))
        .unwrap();
    g.assert_invariants().unwrap();
    // A second Dependency edge back closes a pure Causal/Dependency cycle.
    g.upsert_edge(edge(4, cid, c2id, EdgeType::Dependency, 0.7))
        .unwrap();
    let err = g.assert_invariants().unwrap_err().to_string();
    assert!(err.contains("Causal/Dependency cycle"), "{err}");
}

#[test]
fn self_loop_structural_edge_is_a_cycle() {
    let (mut g, _, cid) = small_graph();
    // Non-structural self-loop is legal.
    g.upsert_edge(edge(1, cid, cid, EdgeType::CoOccurrence, 0.3))
        .unwrap();
    g.assert_invariants().unwrap();
    // Structural self-loop (A -> A) is a cycle by definition.
    g.upsert_edge(edge(2, cid, cid, EdgeType::Dependency, 0.3))
        .unwrap();
    let err = g.assert_invariants().unwrap_err().to_string();
    assert!(err.contains("cycle"), "{err}");
}

#[test]
fn out_neighbors_dedup_across_edge_types() {
    let (mut g, iid, cid) = small_graph();
    let c2 = concept(2, iid, "auth middleware");
    let c2id = c2.id;
    g.insert_concept(c2, iid).unwrap();
    g.upsert_edge(edge(1, cid, c2id, EdgeType::CoOccurrence, 0.5))
        .unwrap();
    g.upsert_edge(edge(2, cid, c2id, EdgeType::Semantic, 0.5))
        .unwrap();
    // Two edge types to the same target -> one neighbor.
    assert_eq!(g.out_neighbors(cid), vec![c2id]);
}

#[test]
fn deep_chain_cycle_check_does_not_overflow_stack() {
    // GRAPH-3 regression: dfs_cycle was recursive — a ~10k-deep
    // Causal/Dependency chain overflowed the ~2 MiB worker-thread stack that
    // load_session materializes on (SIGABRT -> session permanently
    // unloadable). The check must be iterative. Exercise the full load path
    // (from_snapshot -> assert_invariants) on a small-stack thread, exactly
    // like load.rs does.
    const N: usize = 20_000;
    let i = interaction(1, None, 0);
    let iid = i.id;
    let mut snap = GraphSnapshot {
        names: Vec::new(),
        retired_aliases: Vec::new(),
        session_id: sid(),
        root_goal: None,
        created_at: None,
        closed_at: None,
        write_intents: Vec::new(),
        interactions: vec![i],
        concepts: (0..N)
            .map(|k| {
                let mut c = concept(k as u64 + 1, iid, "chain");
                c.content = format!("chain {k}");
                c.canonical_key = format!("chain{k}");
                c
            })
            .collect(),
        edges: Vec::with_capacity(2 * N),
        synonyms: vec![],
        reservations: vec![],
        canonization_events: vec![],
        embedding: None,
        mutation_epoch: 0,
        gc_mark: Default::default(),
    };
    // Every concept derives from the interaction (assert_invariants
    // requires it) plus a single Causal chain c0 -> c1 -> ... -> c(N-1).
    for k in 0..N {
        snap.edges.push(edge(
            k as u64 + 1,
            iid,
            NodeId(Uuid::from_u64_pair(2, k as u64 + 1)),
            EdgeType::Derives,
            0.9,
        ));
    }
    for k in 0..N - 1 {
        snap.edges.push(edge(
            N as u64 + k as u64 + 1,
            NodeId(Uuid::from_u64_pair(2, k as u64 + 1)),
            NodeId(Uuid::from_u64_pair(2, k as u64 + 2)),
            EdgeType::Causal,
            0.5,
        ));
    }
    let handle = std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(move || Graph::from_snapshot(snap))
        .expect("spawn small-stack thread");
    let g = handle.join().expect("no panic on the loader thread");
    g.expect("load + invariants pass")
        .assert_invariants()
        .unwrap();
}

#[test]
fn invariant_report_lists_every_violation() {
    let mut g = Graph::new(sid());
    // No interactions yet; add one concept whose origin does not exist.
    let c = concept(1, uid(999), "orphan");
    let err = g.insert_concept(c, uid(999)).unwrap_err().to_string();
    assert!(err.contains("not an interaction"), "{err}");
}

#[test]
fn insert_concept_refuses_an_id_that_names_an_interaction() {
    // #50 review F1: interactions are append-only and cannot be re-typed. A
    // concept that reuses an interaction's id must be refused at the write
    // gate before any node write or log append: otherwise the flush persists
    // both rows (separate id-keyed tables) and the next load fails.
    let mut g = Graph::new(sid());
    let i1 = interaction(1, None, 0);
    let i2 = interaction(2, Some(i1.id), 5);
    let (i1_id, i2_id) = (i1.id, i2.id);
    g.insert_interaction(i1).unwrap();
    g.insert_interaction(i2).unwrap();
    let epoch = g.epoch();
    let log_len = g.log_len();
    let chain = g.temporal_chain().to_vec();
    let nodes = g.node_count();
    let edges = g.edge_count();

    // Case A: the id of another interaction, derived from i1.
    let mut a = concept(1, i1_id, "reuses i2");
    a.id = i2_id;
    let err = g.insert_concept(a, i1_id).unwrap_err();
    assert!(
        matches!(err, LamboError::Store(StoreError::Invariant(_))),
        "{err:?}"
    );
    assert!(err.to_string().contains("names an interaction"), "{err}");

    // Case B: the id of the interaction it derives from (self-derive). Before
    // the fix this overwrote the node and logged an UpsertNode, then failed
    // on the Derives edge, leaving a partial mutation.
    let mut b = concept(2, i1_id, "reuses i1");
    b.id = i1_id;
    let err = g.insert_concept(b, i1_id).unwrap_err();
    assert!(
        matches!(err, LamboError::Store(StoreError::Invariant(_))),
        "{err:?}"
    );

    assert!(matches!(g.node(i1_id), Some(Node::Interaction(_))));
    assert!(matches!(g.node(i2_id), Some(Node::Interaction(_))));
    assert_eq!(g.epoch(), epoch);
    assert_eq!(g.log_len(), log_len);
    assert_eq!(g.temporal_chain(), chain.as_slice());
    assert_eq!(g.node_count(), nodes);
    assert_eq!(g.edge_count(), edges);
    g.assert_invariants().unwrap();
}

#[test]
fn insert_interaction_refuses_an_id_that_names_a_concept() {
    // #50 review F3: the refusal was already pre-mutation, but it read as
    // internal corruption ("missing from the temporal chain"). It is a caller
    // error and must say so.
    let (mut g, _iid, cid) = small_graph();
    let (epoch, log_len, nodes) = (g.epoch(), g.log_len(), g.node_count());
    let chain = g.temporal_chain().to_vec();
    let mut i = interaction(2, Some(chain[0]), 5);
    i.id = cid;
    let err = g.insert_interaction(i).unwrap_err();
    assert!(
        matches!(err, LamboError::Store(StoreError::Invariant(_))),
        "{err:?}"
    );
    assert!(err.to_string().contains("names a concept"), "{err}");
    assert!(matches!(g.node(cid), Some(Node::Concept(_))));
    assert_eq!(g.epoch(), epoch);
    assert_eq!(g.log_len(), log_len);
    assert_eq!(g.temporal_chain(), chain.as_slice());
    assert_eq!(g.node_count(), nodes);
    g.assert_invariants().unwrap();
}

/// An action row for `content`: a `Resource` under its action key (#385).
fn action(id: u64, origin: NodeId, content: &str) -> Concept {
    use crate::graph::canonical::{canonical_key, ordered_stems};
    let mut c = concept(id, origin, content);
    c.concept_type = crate::types::ConceptType::Resource;
    c.canonical_key = crate::graph::stored_key::action_key(
        &canonical_key(content, |_| None),
        &ordered_stems(content),
    );
    c
}

const THERE: &str = "moved lease from store to graph";
const BACK: &str = "moved lease from graph to store";

/// #385 at the insert gate: two actions in reversed word orders both go in
/// under their own keys and are found under the canonical key of their
/// text. A second concept in the word order of a stored action is refused,
/// whether it comes under an action key or under the plain key a build
/// before #385 would write, and the refusal names both ids. The plain row
/// for the reverse of the only stored action is taken: that is an action
/// stored before #385 beside a new one.
#[test]
fn insert_concept_takes_reversed_actions_and_refuses_a_second_in_one_word_order() {
    use crate::graph::canonical::canonical_key;
    let mut g = Graph::new(sid());
    let i1 = interaction(1, None, 0);
    let iid = i1.id;
    g.insert_interaction(i1).unwrap();
    let there = action(1, iid, THERE);
    let back = action(2, iid, BACK);
    assert_ne!(there.canonical_key, back.canonical_key);
    g.insert_concept(there.clone(), iid).unwrap();
    g.insert_concept(back.clone(), iid).unwrap();
    g.assert_invariants().unwrap();
    let key = canonical_key(THERE, |_| None);
    let mut held = g.concepts_by_key(&key).to_vec();
    held.sort_by_key(|id| id.0);
    assert_eq!(held, vec![there.id, back.id]);

    // The same action again under another id, in other case and stopwords.
    let again = action(3, iid, "Moved the lease from store to graph");
    assert_eq!(again.canonical_key, there.canonical_key);
    let err = g.insert_concept(again, iid).unwrap_err().to_string();
    assert!(err.contains("collides"), "{err}");
    assert!(err.contains(&there.id.to_string()), "{err}");
    assert!(
        !err.contains('\t'),
        "the key is shown without its order half: {err}"
    );
    // What a build before #385 would write for it: a plain-key Resource.
    let mut plain = concept(4, iid, THERE);
    plain.concept_type = crate::types::ConceptType::Resource;
    plain.canonical_key = key.clone();
    let err = g
        .insert_concept(plain.clone(), iid)
        .unwrap_err()
        .to_string();
    assert!(err.contains("collides"), "{err}");
    assert!(err.contains(&plain.id.to_string()), "{err}");
    assert!(err.contains(&there.id.to_string()), "{err}");
    assert_eq!(g.node_count(), 3, "a refusal leaves the graph unchanged");

    // An action stored before #385 beside the reverse stored after it.
    let mut g = Graph::new(sid());
    g.insert_interaction(interaction(1, None, 0)).unwrap();
    g.insert_concept(plain, iid).unwrap();
    g.insert_concept(back, iid).unwrap();
    g.assert_invariants().unwrap();
    // Re-upserting an action under its own id is not a collision.
    g.insert_concept(action(2, iid, BACK), iid).unwrap();
    assert_eq!(g.node_count(), 3);
}

/// #385 (a): an action key is on a `Resource`, and its order half is the
/// word order of the row's content, at the insert gate and at load; the
/// refusal names the concept. The canonical half is not compared: a legacy
/// synonym row may have given it, and the session still loads, and the
/// action can still be written, when the row is gone. The prefix without a
/// tab is an ordinary text key.
#[test]
fn an_action_key_that_disagrees_with_its_content_is_refused_at_insert_and_at_load() {
    use crate::graph::stored_key::action_key;
    let base = || {
        let mut g = Graph::new(sid());
        let i1 = interaction(1, None, 0);
        let iid = i1.id;
        g.insert_interaction(i1).unwrap();
        (g, iid)
    };
    let (_, iid) = base();
    let good = action(1, iid, THERE);
    let mut not_a_resource = good.clone();
    not_a_resource.concept_type = crate::types::ConceptType::Logic;
    let mut wrong_order = good.clone();
    wrong_order.canonical_key = action(9, iid, BACK).canonical_key;
    for (bad, why) in [
        (&not_a_resource, "only a Resource holds one"),
        (&wrong_order, "word order is not that of its content"),
    ] {
        let (mut g, iid) = base();
        let err = g.insert_concept(bad.clone(), iid).unwrap_err().to_string();
        assert!(err.contains(why), "{err}");
        assert!(err.contains(&bad.id.to_string()), "{err}");
        assert_eq!(g.node_count(), 1, "{why}");

        // The same row arriving from a store.
        g.insert_concept(good.clone(), iid).unwrap();
        let mut snap = g.snapshot();
        snap.concepts[0] = bad.clone();
        let err = Graph::from_snapshot(snap).unwrap_err().to_string();
        assert!(err.contains(why), "{err}");
        assert!(err.contains(&bad.id.to_string()), "{err}");
    }

    // A synonym row on the content: the canonical half is the row's target.
    let (mut g, iid) = base();
    g.declare_synonym(THERE, "lease relocation");
    let mut through_row = good.clone();
    through_row.canonical_key = action_key(
        &crate::graph::canonical::canonical_key("lease relocation", |_| None),
        &crate::graph::canonical::ordered_stems(THERE),
    );
    g.insert_concept(through_row.clone(), iid).unwrap();
    g.assert_invariants().unwrap();
    let mut snap = g.snapshot();
    Graph::from_snapshot(snap.clone()).unwrap();
    // The row is gone (one declared through the library is never stored).
    snap.synonyms.clear();
    let mut without_row = Graph::from_snapshot(snap).unwrap();
    without_row.insert_concept(through_row, iid).unwrap();

    // The prefix alone is text: an Entity may hold it.
    let (mut g, iid) = base();
    let mut text = concept(5, iid, "Action:v1:notes");
    text.canonical_key = "Action:v1:notes".into();
    g.insert_concept(text, iid).unwrap();
    g.assert_invariants().unwrap();
}

/// #385 (a) at load: a store that a build before #385 wrote to after the
/// upgrade can hold an action and a plain-key `Resource` with the same text.
/// The stores' unique index reads the raw keys and takes both; the load
/// check refuses them and names both ids. Two rows with one action key are
/// refused the same way.
#[test]
fn the_load_check_names_both_ids_of_an_action_and_its_plain_key_duplicate() {
    let mut g = Graph::new(sid());
    let i1 = interaction(1, None, 0);
    let iid = i1.id;
    g.insert_interaction(i1).unwrap();
    let there = action(1, iid, THERE);
    g.insert_concept(there.clone(), iid).unwrap();
    g.insert_concept(action(2, iid, BACK), iid).unwrap();
    let clean = g.snapshot();
    Graph::from_snapshot(clean.clone()).expect("two reversed actions load");

    let mut plain = concept(4, iid, THERE);
    plain.concept_type = crate::types::ConceptType::Resource;
    plain.canonical_key = crate::graph::canonical::canonical_key(THERE, |_| None);
    let mut twin = action(5, iid, THERE);
    twin.content = "Moved the lease from store to graph".into();
    // Only a plain key beside an action key is an older build's doing.
    for (dup, older_build) in [(plain, true), (twin, false)] {
        let mut snap = clean.clone();
        snap.concepts.push(dup.clone());
        let err = Graph::from_snapshot(snap).unwrap_err().to_string();
        assert!(err.contains("have the same word order"), "{err}");
        assert!(err.contains(&there.id.to_string()), "{err}");
        assert!(err.contains(&dup.id.to_string()), "{err}");
        assert_eq!(
            err.contains("lambo 0.17.0 or earlier"),
            older_build,
            "{err}"
        );
        assert!(err.contains("`lambo provision --rekey`"), "{err}");
        assert!(!err.contains('\t'), "{err}");
    }
}

use super::*;
use crate::test_util::citations::{concept, graph};
use crate::types::{CanonizationStatus, Edge, GraphSnapshot};

fn related(g: &mut Graph, source: NodeId, target: NodeId, kind: EdgeType) -> Edge {
    let now = g.logical_now();
    let edge = Edge {
        id: NodeId::new(),
        session_id: g.session_id().clone(),
        source,
        target,
        edge_type: kind,
        weight: 0.7,
        reinforcements: 3,
        created_at: now,
        event_time: Some((now - crate::time::days(2)).into()),
        last_reinforced: now,
    };
    g.upsert_edge(edge.clone()).unwrap();
    edge
}

#[test]
fn names_normalize_survive_restart_and_remain_reserved_after_collection() {
    let (mut g, i) = graph("name-restart");
    let target = concept(
        &mut g,
        i,
        "the writer keeps its lease",
        ConceptType::Constraint,
    );
    assert!(g.declare_name("Caf\u{e9} lease rule", target).unwrap());
    assert!(!g.declare_name("RULE cafe\u{301} LEASE", target).unwrap());
    let mut g = Graph::from_snapshot(g.snapshot()).unwrap();
    assert_eq!(g.name_target("cafe\u{301} lease rule"), Some(target));
    // The name's words reach the target as a label; as a sentence they are
    // not in the target's word order and are refused (#402).
    assert_eq!(
        crate::graph::canonical::canonicalize("Caf\u{e9} lease rule", ConceptType::Entity, &g)
            .unwrap(),
        crate::graph::canonical::CanonicalizeResult::Matched {
            key: crate::graph::canonical::canonical_key("the writer keeps its lease", |_| None),
            node: target
        }
    );
    match crate::graph::canonical::canonicalize("Caf\u{e9} lease rule", ConceptType::Constraint, &g)
    {
        Err(LamboError::Reference(r)) => {
            assert!(matches!(r.kind, ReferenceRefusalKind::NameOrder { .. }))
        }
        other => panic!("{other:?}"),
    }
    g.remove_node(target).unwrap();
    let mut g = Graph::from_snapshot(g.snapshot()).unwrap();
    let other = concept(&mut g, i, "some other constraint", ConceptType::Constraint);
    assert!(g.declare_name("Caf\u{e9} lease rule", other).is_err());
    assert!(crate::graph::canonical::canonicalize(
        "Caf\u{e9} lease rule",
        ConceptType::Constraint,
        &g
    )
    .is_err());
    assert_eq!(g.name_target("Caf\u{e9} lease rule"), Some(target));
}

#[test]
fn names_cannot_shadow_concepts_observations_or_identifiers() {
    let (mut g, i) = graph("name-namespace");
    let target = concept(&mut g, i, "a durable ruling", ConceptType::Logic);
    concept(&mut g, i, "existing name", ConceptType::Observation);
    assert!(g.declare_name("Existing Name", target).is_err());
    assert!(g.declare_name("the and of", target).is_err());
    assert!(g.declare_name("deadbeef", target).is_err());
    assert!(g.declare_name(&target.to_string(), target).is_err());
    assert!(g.declare_name("invisible\u{202e} name", target).is_err());
}

#[test]
fn rollback_and_panic_undo_name_map_epoch_and_log() {
    let (mut g, i) = graph("name-undo");
    let target = concept(&mut g, i, "a durable ruling", ConceptType::Logic);
    let before = g.snapshot();
    let len = g.log_len();
    let error: Result<(), _> = g.transaction(|g| {
        g.declare_name("rule name", target)?;
        Err(invariant("later refusal"))
    });
    assert!(error.is_err());
    assert_eq!(g.snapshot(), before);
    assert_eq!(g.log_len(), len);
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _: Result<(), LamboError> = g.transaction(|g| {
            g.declare_name("rule name", target)?;
            panic!("after binding")
        });
    }));
    assert!(panicked.is_err());
    assert_eq!(g.snapshot(), before);
    assert_eq!(g.log_len(), len);
}

#[test]
fn snapshot_refuses_duplicate_normalized_names_and_cross_session_records() {
    let (mut g, i) = graph("name-snapshot");
    let target = concept(&mut g, i, "a durable ruling", ConceptType::Logic);
    g.declare_name("writer rule", target).unwrap();
    let mut duplicate = g.snapshot();
    let mut n = duplicate.names[0].clone();
    n.name = "RULE WRITER".into();
    duplicate.names.push(n);
    assert!(Graph::from_snapshot(duplicate).is_err());
    let mut wrong = g.snapshot();
    wrong.names[0].session_id = "other".into();
    // The refusal names the row, so an operator can find it.
    let err = Graph::from_snapshot(wrong).unwrap_err().to_string();
    assert!(
        err.contains("\"writer rule\"") && err.contains("session other"),
        "{err}"
    );
}

/// #301: a stored name whose key held an empty stem refuses the load, and the
/// error names the name, its session and its target, so the operator can
/// find the row to repair.
#[test]
fn a_stored_name_with_an_empty_stem_names_itself_in_the_load_error() {
    let (mut g, i) = graph("name-empty-stem");
    let target = concept(&mut g, i, "a durable ruling", ConceptType::Logic);
    g.declare_name("writer rule", target).unwrap();
    // As a build before #301 stored them.
    for (name, key) in [("''s-lease", " leas"), ("''s ''s", " ")] {
        let mut snap = g.snapshot();
        snap.names[0].name = name.into();
        snap.names[0].name_key = key.into();
        let err = Graph::from_snapshot(snap).unwrap_err().to_string();
        assert!(err.contains(&format!("{name:?}")), "{err}");
        assert!(err.contains("name-empty-stem"), "{err}");
        assert!(err.contains(&target.to_string()), "{err}");
    }
}

#[test]
fn migration_imports_surviving_unicode_spellings_without_new_concepts() {
    let (mut g, i) = graph("name-import");
    let target = concept(&mut g, i, "a durable ruling", ConceptType::Logic);
    g.declare_synonym("Caf\u{e9} rule", "a durable ruling");
    g.declare_synonym("RULE cafe\u{301}", "a durable ruling");
    let count = g.concepts().count();
    let report = upgrade(&mut g, &[]).unwrap();
    assert_eq!(report.names_migrated, 1);
    assert_eq!(g.concepts().count(), count);
    assert_eq!(g.name_target("cafe\u{301} rule"), Some(target));
    let before = g.snapshot();
    let report = upgrade(&mut g, &[]).unwrap();
    assert_eq!(report.names_migrated, 0);
    assert_eq!(g.snapshot(), before);
}

/// Rows are older than action keys (#385), so an action with the target's
/// words in another order does not make a row ambiguous. Alone under the
/// key, it is the target, as any concept there was.
#[test]
fn an_action_beside_a_legacy_rows_target_does_not_block_the_import() {
    use crate::graph::canonical::{canonical_key, ordered_stems};
    use crate::graph::stored_key::action_key;
    for beside in [true, false] {
        let (mut g, i) = graph("name-import-action");
        let entity = beside.then(|| concept(&mut g, i, "user schema", ConceptType::Entity));
        let text = "schema user";
        let action = concept(&mut g, i, "an action", ConceptType::Resource);
        let mut c = match g.node(action) {
            Some(Node::Concept(c)) => c.clone(),
            _ => unreachable!(),
        };
        c.content = text.into();
        c.canonical_key = action_key(&canonical_key(text, |_| None), &ordered_stems(text));
        g.insert_concept(c, i).unwrap();
        g.declare_synonym("us", text);
        assert_eq!(upgrade(&mut g, &[]).unwrap().names_migrated, 1);
        assert_eq!(g.name_target("us"), Some(entity.unwrap_or(action)));
    }
}

/// An Observation does not settle what a legacy row names, beside an action
/// as beside any other concept: the row is refused as ambiguous, and nothing
/// is bound.
#[test]
fn an_action_and_an_observation_under_a_legacy_row_are_refused() {
    use crate::graph::canonical::{canonical_key, ordered_stems};
    use crate::graph::stored_key::action_key;
    let text = "schema user";
    let (key, order) = (canonical_key(text, |_| None), ordered_stems(text));
    for canonical in [action_key(&key, &order), key.clone()] {
        let (mut g, i) = graph("name-import-observation");
        concept(&mut g, i, "user schema", ConceptType::Observation);
        let other = concept(&mut g, i, "another concept", ConceptType::Resource);
        let mut c = match g.node(other) {
            Some(Node::Concept(c)) => c.clone(),
            _ => unreachable!(),
        };
        c.content = text.into();
        c.canonical_key = canonical;
        g.insert_concept(c, i).unwrap();
        g.declare_synonym("us", text);
        let before = g.snapshot();
        upgrade(&mut g, &[]).unwrap_err();
        assert_eq!(g.snapshot(), before);
    }
}

#[test]
fn ambiguous_legacy_spellings_fail_atomically() {
    let (mut g, i) = graph("name-import-conflict");
    concept(&mut g, i, "first ruling", ConceptType::Logic);
    concept(&mut g, i, "second ruling", ConceptType::Logic);
    g.declare_synonym("lease rule", "first ruling");
    g.declare_synonym("RULE LEASE", "second ruling");
    let before = g.snapshot();
    assert!(upgrade(&mut g, &[]).is_err());
    assert_eq!(g.snapshot(), before);
}

#[test]
fn explicit_assignments_resolve_legacy_missing_and_conflicting_targets() {
    let (mut g, i) = graph("name-legacy-reviewed-choice");
    let target = concept(
        &mut g,
        i,
        "the reviewed existing ruling",
        ConceptType::Logic,
    );
    g.declare_synonym("lease rule", "lost target");
    g.declare_synonym("RULE LEASE", "another lost target");
    assert!(upgrade(&mut g, &[]).is_err());
    g.declare_name("Lease rule", target).unwrap();
    let before = g.snapshot();
    assert_eq!(upgrade(&mut g, &[]).unwrap().names_migrated, 0);
    assert_eq!(g.snapshot(), before);
    assert_eq!(g.name_target("rule lease"), Some(target));
}

#[test]
fn legacy_target_keys_are_not_assumed_to_normalize_idempotently() {
    let (mut g, i) = graph("name-legacy-key");
    let target = concept(&mut g, i, "a writer releases its lease", ConceptType::Logic);
    let key = match g.node(target).unwrap() {
        Node::Concept(c) => c.canonical_key.clone(),
        _ => unreachable!(),
    };
    g.declare_synonym("existing lease name", &key);
    upgrade(&mut g, &[]).unwrap();
    assert_eq!(g.name_target("existing lease name"), Some(target));
}

fn repair_graph() -> (Graph, NodeId, NodeId, NodeId, Edge) {
    let (mut g, i) = graph("name-repair");
    let alias = concept(&mut g, i, "writer lease", ConceptType::Entity);
    let target = concept(
        &mut g,
        i,
        "the writer keeps its lease until released",
        ConceptType::Logic,
    );
    let citer = concept(
        &mut g,
        i,
        "implemented fenced writes",
        ConceptType::Resource,
    );
    let original = related(&mut g, citer, alias, EdgeType::Dependency);
    let mut snap = g.snapshot();
    snap.concepts
        .iter_mut()
        .find(|c| c.id == alias)
        .unwrap()
        .canonization_status = CanonizationStatus::Venerable;
    (
        Graph::from_snapshot(snap).unwrap(),
        alias,
        target,
        citer,
        original,
    )
}

#[test]
fn reviewed_repair_preserves_history_moves_support_and_releases_namespace() {
    let (mut g, alias, target, citer, original) = repair_graph();
    let report = upgrade(&mut g, &[(alias, target)]).unwrap();
    assert_eq!((report.aliases_retired, report.citations_moved), (1, 1));
    assert!(g.node(alias).is_none());
    assert_eq!(g.name_target("WRITER LEASE"), Some(target));
    let moved = g.edge_between(citer, target, EdgeType::Dependency).unwrap();
    assert_eq!(
        (
            moved.created_at,
            moved.event_time,
            moved.last_reinforced,
            moved.reinforcements,
            moved.weight
        ),
        (
            original.created_at,
            original.event_time,
            original.last_reinforced,
            original.reinforcements,
            original.weight
        )
    );
    let archived = g.retired_alias(alias).unwrap();
    assert_eq!(
        archived.concept.canonization_status,
        CanonizationStatus::Venerable
    );
    assert!(archived.edges.contains(&original));
    assert!(archived
        .edges
        .iter()
        .any(|e| e.edge_type == EdgeType::Derives));
    assert!(matches!(
        crate::surface::resolve::resolve_reference(&g, &alias.to_string()),
        crate::surface::resolve::Resolved::Retired { .. }
    ));
    g.assert_invariants().unwrap();
    let mut g = Graph::from_snapshot(g.snapshot()).unwrap();
    let before = g.snapshot();
    assert_eq!(
        upgrade(&mut g, &[(alias, target)]).unwrap().already_applied,
        1
    );
    assert_eq!(g.snapshot(), before);
    let archived = archived_concept(&before, alias);
    let origin = archived.origin_interaction;
    assert!(g.insert_concept(archived, origin).is_err());
}

/// #325: the citer is the target's `parent_of` child. Moving its citation
/// onto the target closes a cycle that mixes `Hierarchical` and
/// `Dependency`, which the write gates and the load check allow, so the
/// repair applies and the result loads.
#[test]
fn repair_moves_a_citation_from_the_targets_child() {
    let (mut g, alias, target, citer, _) = repair_graph();
    related(&mut g, target, citer, EdgeType::Hierarchical);
    let report = upgrade(&mut g, &[(alias, target)]).unwrap();
    assert_eq!(report.citations_moved, 1);
    assert!(g
        .edge_between(citer, target, EdgeType::Dependency)
        .is_some());
    Graph::from_snapshot(g.snapshot()).unwrap();
}

fn archived_concept(s: &GraphSnapshot, id: NodeId) -> crate::types::Concept {
    s.retired_aliases
        .iter()
        .find(|a| a.concept.id == id)
        .unwrap()
        .concept
        .clone()
}

#[test]
fn repair_deduplicates_existing_citations_and_refuses_substantive_relations() {
    let (mut g, alias, target, citer, _) = repair_graph();
    related(&mut g, citer, target, EdgeType::Dependency);
    upgrade(&mut g, &[(alias, target)]).unwrap();
    assert_eq!(
        g.edges()
            .filter(|e| e.source == citer
                && e.target == target
                && e.edge_type == EdgeType::Dependency)
            .count(),
        1
    );
    let (mut g, alias, target, citer, _) = repair_graph();
    related(&mut g, alias, citer, EdgeType::Hierarchical);
    let before = g.snapshot();
    assert!(upgrade(&mut g, &[(alias, target)]).is_err());
    assert_eq!(g.snapshot(), before);
}

#[test]
fn repair_refuses_cycle_and_rolls_back_all_prior_changes() {
    // The target depends on the citer: moving the citation onto the target
    // would close a Dependency cycle.
    let (mut g, alias, target, citer, _) = repair_graph();
    related(&mut g, target, citer, EdgeType::Dependency);
    let before = g.snapshot();
    assert!(upgrade(&mut g, &[(alias, target)]).is_err());
    assert_eq!(g.snapshot(), before);
    let (mut g, alias, target, _, _) = repair_graph();
    g.declare_synonym("unrecoverable name", "missing target");
    let before = g.snapshot();
    assert!(upgrade(&mut g, &[(alias, target)]).is_err());
    assert_eq!(g.snapshot(), before);
}

#[test]
fn old_mixed_action_pins_replay_text_but_still_enforce_id_identity() {
    use crate::graph::action::{
        legacy_replay_pins, record_action_pinned, Action, ActionEmbeddings,
    };
    let (mut g, i) = graph("legacy-action-name-upgrade");
    let id_target = concept(&mut g, i, "the id dependency", ConceptType::Logic);
    let text_target = concept(&mut g, i, "the text dependency", ConceptType::Logic);
    let reference = id_target.to_string();
    let deps = [reference.as_str(), "the text dependency"];
    let action = Action {
        repo_scope: None,
        event_time: None,
        action: "completed legacy work",
        produces: &[],
        modifies: &[],
        depends_on: &deps,
    };
    // This is the actual on-disk meaning of a mixed pre-#146 action:
    // None text meant unpinned, while the id pin was authoritative.
    let old_pins = [Some(id_target), None];
    let effective = legacy_replay_pins(&g, &action, &old_pins).unwrap();
    let result = record_action_pinned(
        &mut g,
        i,
        &crate::types::AgentId::new("legacy-agent"),
        &action,
        &ActionEmbeddings::new(),
        &effective,
    )
    .unwrap();
    assert!(g
        .edge_between(result.action_node, text_target, EdgeType::Dependency)
        .is_some());
    assert!(g
        .edge_between(result.action_node, id_target, EdgeType::Dependency)
        .is_some());
    let before = g.snapshot();
    let stale = legacy_replay_pins(&g, &action, &[Some(NodeId::new()), None]).unwrap();
    assert!(record_action_pinned(
        &mut g,
        i,
        &crate::types::AgentId::new("legacy-agent"),
        &action,
        &ActionEmbeddings::new(),
        &stale
    )
    .is_err());
    assert_eq!(g.snapshot(), before);
}

#[test]
fn a_name_created_after_ack_cannot_redirect_new_action_text() {
    use crate::graph::action::{record_action_pinned, validate_pinned, Action, ActionEmbeddings};
    let (mut g, i) = graph("new-action-name-race");
    let target = concept(
        &mut g,
        i,
        "the actual ownership constraint",
        ConceptType::Logic,
    );
    let deps = ["ownership name"];
    let action = Action {
        repo_scope: None,
        event_time: None,
        action: "queued ownership work",
        produces: &[],
        modifies: &[],
        depends_on: &deps,
    };
    let pins = validate_pinned(&g, &action).unwrap();
    assert_eq!(pins, vec![None]);
    g.declare_name("ownership name", target).unwrap();
    let before = g.snapshot();
    assert!(record_action_pinned(
        &mut g,
        i,
        &crate::types::AgentId::new("new-agent"),
        &action,
        &ActionEmbeddings::new(),
        &pins
    )
    .is_err());
    assert_eq!(g.snapshot(), before);
}

// ---------------------------------------------------------------------------
// #375, #402: the durable name a text reaches and the word-order rule
// (`Graph::name_for_text`, `Graph::name_accepts`). The cases are
// `formal/LamboProofs/Statement/Examples.lean`'s.
// ---------------------------------------------------------------------------

use crate::graph::canonical::ordered_stems;
use crate::types::{OwnWords, ReferenceRefusal};
use ConceptType::{Constraint, Entity, Logic, Observation, Resource};

const FORWARD: &str = "the store depends on the embedder";
const REVERSE: &str = "the embedder depends on the store";

/// Insert a concept under a chosen stored key, past the write path.
fn planted(g: &mut Graph, i: NodeId, content: &str, key: &str, kind: ConceptType) -> NodeId {
    let id = crate::test_util::citations::concept_with_id(g, i, NodeId::new(), "placeholder", kind);
    let mut c = match g.node(id) {
        Some(Node::Concept(c)) => c.clone(),
        _ => unreachable!(),
    };
    c.content = content.to_string();
    c.canonical_key = key.to_string();
    g.insert_concept(c, i).unwrap();
    id
}

/// What the name a text reaches answers: `None` when it reaches no name,
/// else the name's target and whether the name accepts the text.
fn asked(g: &Graph, kind: ConceptType, text: &str) -> Option<(NodeId, bool)> {
    let entry = g.name_for_text(text)?;
    Some((
        entry.node_id,
        g.name_accepts(kind, &ordered_stems(text), entry),
    ))
}

fn refusal_of(g: &Graph, kind: ConceptType, text: &str) -> ReferenceRefusal {
    let entry = g.name_for_text(text).expect("the text reaches a name");
    match g.name_order_refusal(kind, text, entry) {
        LamboError::Reference(r) => *r,
        other => panic!("not a reference refusal: {other}"),
    }
}

/// Whether the refusal of `text` offers the target's own words.
fn own_words(g: &Graph, kind: ConceptType, text: &str) -> OwnWords {
    match refusal_of(g, kind, text).kind {
        ReferenceRefusalKind::NameOrder { own_words, .. } => own_words,
        other => panic!("{other:?}"),
    }
}

/// `named_reorder_refused`: a sentence that reaches a name is its target
/// only in the word order of the target's own content; a label is in any
/// order. Since #402 the name's own words are refused as a sentence too.
#[test]
fn a_name_refuses_a_sentence_in_another_word_order() {
    let (mut g, i) = graph("name-order");
    let t = concept(&mut g, i, FORWARD, Logic);
    assert_eq!(asked(&g, Logic, REVERSE), None, "no name yet");
    assert!(g.declare_name("store-depends-embedder", t).unwrap());
    for kind in [Logic, Constraint, Observation] {
        assert_eq!(asked(&g, kind, REVERSE), Some((t, false)), "{kind:?}");
    }
    // Never refused: the target's own content, a restatement in the same
    // order with other case, articles and endings (the name's spelling is
    // one here), and the reversed text as a label.
    for (kind, text) in [
        (Logic, "store-depends-embedder"),
        (Constraint, "Store Depends Embedder"),
        (Logic, FORWARD),
        (Observation, "Store depending on embedders"),
        (Entity, REVERSE),
        (Resource, REVERSE),
        (Entity, "depends embedder store"),
    ] {
        assert_eq!(asked(&g, kind, text), Some((t, true)), "{kind:?} {text:?}");
    }
    // A text with another key reaches no name.
    assert_eq!(asked(&g, Logic, "the store depends on the index"), None);

    // A name whose target has other text: no sentence with the name's key
    // is the target, the name's own words included (#402). A label is.
    let (mut g, i) = graph("name-order-other-text");
    let t = concept(&mut g, i, "embedder ruling", Logic);
    g.declare_name("store-depends-embedder", t).unwrap();
    for kind in [Logic, Constraint, Observation] {
        assert_eq!(asked(&g, kind, REVERSE), Some((t, false)), "{kind:?}");
        assert_eq!(asked(&g, kind, FORWARD), Some((t, false)), "{kind:?}");
        assert_eq!(
            asked(&g, kind, "store-depends-embedder"),
            Some((t, false)),
            "{kind:?}: the name's own words"
        );
    }
    assert_eq!(asked(&g, Entity, REVERSE), Some((t, true)), "a label");
    // The target's own text reaches no name, and is matched by its text.
    assert_eq!(asked(&g, Logic, "embedder ruling"), None);
}

/// The refusal: a `Name` reference refusal of kind `NameOrder` that holds
/// the registered spelling and the target, says the text cannot be stored
/// while the name holds its key, and gives only ways out that work.
#[test]
fn the_name_order_refusal_names_the_name_and_its_target() {
    let (mut g, i) = graph("name-order-refusal");
    let t = concept(&mut g, i, "one holder at a time", Logic);
    g.declare_name("Writer-Lease", t).unwrap();
    // A harmless reordering of the name's words is refused too (a cost).
    assert_eq!(asked(&g, Logic, "lease of the writer"), Some((t, false)));
    let before = g.snapshot();
    let r = refusal_of(&g, Logic, "lease of the writer");
    assert_eq!(g.snapshot(), before, "building a refusal writes nothing");
    assert_eq!(r.field, ReferenceField::Name);
    assert_eq!(r.reference, "\"lease of the writer\"");
    match &r.kind {
        ReferenceRefusalKind::NameOrder {
            name,
            target,
            stored_as,
            own_words,
        } => {
            assert_eq!(name, "\"Writer-Lease\"", "the registered spelling");
            assert_eq!(target.node, t);
            assert_eq!(target.content, "\"one holder at a time\"");
            assert_eq!(*stored_as, None);
            assert_eq!(*own_words, OwnWords::Shown);
        }
        other => panic!("{other:?}"),
    }
    let short = &t.0.simple().to_string()[..8];
    assert_eq!(
        r.to_string(),
        format!(
            "concept text \"lease of the writer\" reaches the durable name \"Writer-Lease\", \
             which belongs to concept {short} \"one holder at a time\", and is not written in \
             that concept's word order, so it is not taken as the same statement; to restate \
             that concept, write it as \"one holder at a time\"; to say something \
             else, reword this text; to rest on that concept or contradict it, cite that id in the \
             reworded concept's depends_on or against; this text cannot be stored as a separate concept \
             while the name holds its key; nothing was written"
        )
    );
    // The way out it gives works: the target's words are the target.
    assert_eq!(
        g.match_concept(
            Logic,
            &crate::graph::canonical::text_key("one holder at a time", &g),
            &ordered_stems("one holder at a time"),
            &Default::default()
        ),
        crate::graph::ConceptMatch::One(t)
    );
    // A replay settles a reference refusal as failed, not as an outage.
    assert!(matches!(
        g.name_order_refusal(
            Logic,
            "lease of the writer",
            g.name_for_text("writer lease").unwrap()
        ),
        LamboError::Reference(_)
    ));
}

/// The refusal offers the target's own words only where sending them is
/// the target: never text that was cut or escaped for display, never for a
/// text declared `Observation`, never when the target is an `Observation`
/// the name's key does not reach, and never when a legacy synonym row gives
/// the target's text another key.
#[test]
fn the_refusal_offers_the_targets_words_only_where_they_reach_it() {
    // Cut for display: the words are not shown as text to send.
    let long = format!("one holder at a time {}", "and no other ".repeat(10));
    let (mut g, i) = graph("own-words-cut");
    let t = concept(&mut g, i, &long, Logic);
    g.declare_name("writer-lease", t).unwrap();
    assert_eq!(own_words(&g, Logic, "lease writer"), OwnWords::Inspect);
    let msg = refusal_of(&g, Logic, "lease writer").to_string();
    assert!(
        msg.contains(
            "to restate that concept, write it exactly as that concept is written (inspect \
             that id for the full text); "
        ),
        "{msg}"
    );
    assert!(!msg.contains("write it as "), "{msg}");

    // Escaped for display.
    let (mut g, i) = graph("own-words-escaped");
    let t = concept(&mut g, i, "one \"holder\" at a time", Constraint);
    g.declare_name("writer-lease", t).unwrap();
    assert_eq!(own_words(&g, Constraint, "lease writer"), OwnWords::Inspect);

    // Declared Observation: `Canonical` refuses a repeat of the target.
    let (mut g, i) = graph("own-words-observation");
    let t = concept(&mut g, i, "one holder at a time", Observation);
    g.declare_name("writer-lease", t).unwrap();
    assert_eq!(own_words(&g, Observation, "lease writer"), OwnWords::No);
    // An Observation target under another key than the name's: no text
    // matches a stored Observation, so its words would be a new concept.
    assert_eq!(own_words(&g, Logic, "lease writer"), OwnWords::No);
    let msg = refusal_of(&g, Logic, "lease writer").to_string();
    assert!(!msg.contains("restate"), "{msg}");
    assert!(
        msg.contains("statement; to say something else, reword this text; to rest on"),
        "{msg}"
    );
    // An Observation target named by its own words is reached through the
    // name, in its own order.
    let (mut g, i) = graph("own-words-observation-named");
    let t = concept(&mut g, i, FORWARD, Observation);
    g.declare_name("store-depends-embedder", t).unwrap();
    assert_eq!(asked(&g, Logic, FORWARD), Some((t, true)));
    assert_eq!(own_words(&g, Logic, REVERSE), OwnWords::Shown);

    // A legacy synonym row on the target's own text gives that text another
    // key, so writing it is not the target.
    let (mut g, i) = graph("own-words-row");
    let t = concept(&mut g, i, "one holder at a time", Logic);
    g.declare_name("writer-lease", t).unwrap();
    assert_eq!(own_words(&g, Logic, "lease writer"), OwnWords::Shown);
    g.declare_synonym("one holder at a time", "signup ruling");
    assert_eq!(own_words(&g, Logic, "lease writer"), OwnWords::No);

    // The target's text reaches another concept's name.
    let (mut g, i) = graph("own-words-other-name");
    let other = concept(&mut g, i, "signup ruling", Logic);
    let t = planted(&mut g, i, "register_user", "creat user", Logic);
    g.declare_name("user-register", other).unwrap();
    g.declare_name("writer-lease", t).unwrap();
    assert_eq!(own_words(&g, Logic, "lease writer"), OwnWords::No);

    // A text from before MCP and the CLI refused invisible characters.
    let (mut g, i) = graph("own-words-invisible");
    let t = concept(&mut g, i, "one holder\u{202E} at a time", Logic);
    g.declare_name("writer-lease", t).unwrap();
    assert_eq!(own_words(&g, Logic, "lease writer"), OwnWords::No);

    // An image concept: MCP and the CLI refuse its text.
    let (mut g, i) = graph("own-words-image");
    let t = concept(&mut g, i, "one holder at a time [image:r17]", Resource);
    g.declare_name("writer-lease", t).unwrap();
    assert_eq!(own_words(&g, Logic, "lease writer"), OwnWords::No);
}

/// The import follows a legacy row to a concept that a reviewed repair has
/// retired, and binds the row's text to the repair's target.
#[test]
fn an_import_follows_a_row_onto_a_retired_alias() {
    let (mut g, i) = graph("upgrade-row-retired");
    let t = concept(&mut g, i, FORWARD, Logic);
    let alias = concept(&mut g, i, "old lease label", Entity);
    g.declare_synonym("signup text", "old lease label");
    let report = upgrade(&mut g, &[(alias, t)]).unwrap();
    assert_eq!((report.aliases_retired, report.names_migrated), (1, 2));
    assert_eq!(g.name_target("signup text"), Some(t));
}

/// `strict_name_costs`, the capital `A`: a restatement that differs in a
/// capital `A` after the first word has another order sequence than the
/// target, so it is refused whatever the name spells. Before #402 the name
/// `store-holds-lease` accepted it.
#[test]
fn a_restatement_that_differs_in_a_capital_a_is_refused_whatever_the_name() {
    for name in ["lease-store-holds", "store-holds-lease"] {
        let (mut g, i) = graph("name-order-article");
        let t = concept(&mut g, i, "STORE HOLDS A LEASE", Logic);
        g.declare_name(name, t).unwrap();
        assert_eq!(
            asked(&g, Logic, "store holds a lease"),
            Some((t, false)),
            "{name}"
        );
        assert_eq!(asked(&g, Logic, "STORE HOLDS A LEASE"), Some((t, true)));
    }
}

/// `issue402` (#402; before it, the known gaps of
/// `name_in_reverse_order_folds`): a name spelled in the reverse order of
/// its statement refuses the reversed sentence, and so does a synonym row
/// that leads to the statement, whatever the row spells.
#[test]
fn a_reversed_name_or_a_row_refuses_the_reverse() {
    let (mut g, i) = graph("name-order-gap");
    let t = concept(&mut g, i, FORWARD, Logic);
    g.declare_name("embedder-depends-store", t).unwrap();
    for kind in [Logic, Constraint, Observation] {
        assert_eq!(asked(&g, kind, REVERSE), Some((t, false)), "{kind:?}");
        // The same order still is the target.
        assert_eq!(asked(&g, kind, FORWARD), Some((t, true)), "{kind:?}");
    }
    assert_eq!(asked(&g, Entity, REVERSE), Some((t, true)), "a label");
    // An unrelated name changes nothing: the reverse reaches no name.
    let (mut g, i) = graph("name-order-unrelated");
    let t = concept(&mut g, i, FORWARD, Logic);
    g.declare_name("retry-policy", t).unwrap();
    assert_eq!(asked(&g, Logic, REVERSE), None);

    let (mut g, i) = graph("name-order-gap-row");
    let t = concept(&mut g, i, FORWARD, Logic);
    g.declare_name("store-depends-embedder", t).unwrap();
    assert_eq!(asked(&g, Logic, REVERSE), Some((t, false)));
    g.declare_synonym(REVERSE, FORWARD);
    for kind in [Logic, Constraint, Observation] {
        assert_eq!(asked(&g, kind, REVERSE), Some((t, false)), "{kind:?}");
    }

    // A row's key no longer vouches either: with `X replaces Y` naming one
    // statement and a row from `Y replaces X` onto the opposite statement,
    // the text is refused, whether or not the opposite statement is stored.
    for opposite_stored in [false, true] {
        let (mut g, i) = graph("name-order-gap-key");
        let t = concept(&mut g, i, REVERSE, Logic);
        if opposite_stored {
            planted(
                &mut g,
                i,
                FORWARD,
                &crate::graph::canonical::canonical_key(FORWARD, |_| None),
                Logic,
            );
            g.assert_invariants().unwrap();
        }
        g.declare_name("X replaces Y", t).unwrap();
        g.declare_synonym("Y replaces X", FORWARD);
        for kind in [Logic, Constraint, Observation] {
            assert_eq!(
                asked(&g, kind, "Y replaces X"),
                Some((t, false)),
                "{opposite_stored} {kind:?}"
            );
        }
        // The name's own words as a sentence are refused as well.
        assert_eq!(asked(&g, Logic, "X replaces Y"), Some((t, false)));
        assert_eq!(asked(&g, Logic, REVERSE), None, "matched by its text");
    }
}

/// `synonym_onto_name`: the registry is asked with the synonym's key too,
/// so a sentence that is a synonym of a named statement gets the typed
/// refusal, and a label is the target. `name_target` still does not follow
/// synonyms.
#[test]
fn a_synonym_of_a_named_statement_reaches_the_name() {
    for target_text in ["create_user", "signup ruling"] {
        let (mut g, i) = graph("name-synonym");
        let t = concept(&mut g, i, target_text, Logic);
        g.declare_name("create-user", t).unwrap();
        assert_eq!(g.name_for_text("register_user").map(|n| n.node_id), None);
        g.declare_synonym("register_user", "create_user");
        assert_eq!(g.name_target("register_user"), None, "unchanged");
        let entry = g
            .name_for_text(" register_user ")
            .expect("through the synonym");
        assert_eq!((entry.node_id, entry.name.as_str()), (t, "create-user"));
        // Its words are not the target's: the row no longer vouches (#402).
        for kind in [Logic, Constraint, Observation] {
            assert_eq!(
                asked(&g, kind, "register_user"),
                Some((t, false)),
                "{target_text:?} {kind:?}"
            );
        }
        assert_eq!(asked(&g, Entity, "register_user"), Some((t, true)));
        // The synonym-free key is asked first.
        assert_eq!(g.name_for_text("user create").map(|n| n.node_id), Some(t));
        // With the target gone the entry still answers, for the typed
        // `Retired` refusal the caller gives.
        g.remove_node(t).unwrap();
        let entry = g.name_for_text("register_user").expect("a reserved name");
        assert_eq!(entry.node_id, t);
        assert!(g.node(entry.node_id).is_none());
    }
}

/// `strict_name_costs`, the rows (before #402, `second_row_spelling`): a
/// legacy row's text is refused as a sentence, whatever the row leads to,
/// and the import of rows is unchanged.
#[test]
fn a_row_spelling_is_refused_as_a_sentence_and_the_import_is_unchanged() {
    let key = crate::graph::canonical::canonical_key(FORWARD, |_| None);
    let (mut g, i) = graph("name-second-row");
    let t = concept(&mut g, i, FORWARD, Logic);
    g.declare_synonym("lease rule", FORWARD);
    g.declare_synonym("RULE LEASE", FORWARD);
    assert_eq!(upgrade(&mut g, &[]).unwrap().names_migrated, 1);
    assert_eq!(g.synonyms().count(), 2, "the import removes no row");
    for text in ["lease rule", "RULE LEASE"] {
        assert_eq!(asked(&g, Logic, text), Some((t, false)), "{text}");
        assert_eq!(asked(&g, Entity, text), Some((t, true)), "{text}");
    }
    // What else holds the row's key changes nothing.
    planted(&mut g, i, REVERSE, &key, Logic);
    assert_eq!(asked(&g, Logic, "RULE LEASE"), Some((t, false)));
    planted(&mut g, i, FORWARD, &key, Observation);
    assert_eq!(asked(&g, Logic, "RULE LEASE"), Some((t, false)));
    assert_eq!(asked(&g, Logic, FORWARD), None, "matched by its text");
    g.assert_invariants().unwrap();
    // `upgrade` still has to choose, so an unnamed row onto that key is
    // ambiguous and the import changes nothing.
    g.declare_synonym("embedder rule", FORWARD);
    let before = g.snapshot();
    let err = upgrade(&mut g, &[]).unwrap_err().to_string();
    assert!(err.contains("ambiguous"), "{err}");
    assert_eq!(g.snapshot(), before);
}

/// A surviving row beside an assigned name, with a target key that is a
/// canonical key, a lost target, another concept, or no row at all: the
/// row's text is refused as a sentence in each.
#[test]
fn no_row_vouches_for_a_sentence_whatever_it_holds() {
    let key = crate::graph::canonical::canonical_key(FORWARD, |_| None);
    // The row holds the target's canonical key, whose words are sorted.
    let (mut g, i) = graph("name-row-key");
    let t = concept(&mut g, i, FORWARD, Logic);
    g.declare_synonym("lease rule", &key);
    assert_eq!(upgrade(&mut g, &[]).unwrap().names_migrated, 1);
    assert_eq!(asked(&g, Logic, "lease rule"), Some((t, false)));
    assert_eq!(asked(&g, Entity, "lease rule"), Some((t, true)));

    // The row names a target that is gone, beside an assigned name.
    let (mut g, i) = graph("name-row-lost");
    let t = concept(&mut g, i, FORWARD, Logic);
    g.declare_synonym("lease rule", "lost target");
    g.declare_synonym("RULE LEASE", "lost target");
    g.declare_name("lease rule", t).unwrap();
    assert_eq!(upgrade(&mut g, &[]).unwrap().names_migrated, 0);
    assert_eq!(asked(&g, Logic, "lease rule"), Some((t, false)));
    assert_eq!(asked(&g, Logic, "RULE LEASE"), Some((t, false)));

    // A row that leads to another concept.
    let (mut g, i) = graph("name-row-elsewhere");
    let t = concept(&mut g, i, FORWARD, Logic);
    concept(&mut g, i, "signup ruling", Logic);
    g.declare_name("lease rule", t).unwrap();
    g.declare_synonym("RULE LEASE", "signup ruling");
    assert_eq!(asked(&g, Logic, "RULE LEASE"), Some((t, false)));

    // A second spelling declared for the name stores nothing; neither
    // spelling is the target as a sentence, both are as a label.
    let (mut g, i) = graph("name-second-spelling");
    let t = concept(&mut g, i, FORWARD, Logic);
    assert!(g.declare_name("lease rule", t).unwrap());
    assert!(!g.declare_name("RULE LEASE", t).unwrap());
    for text in ["lease rule", "RULE LEASE"] {
        assert_eq!(asked(&g, Logic, text), Some((t, false)), "{text}");
        assert_eq!(asked(&g, Entity, text), Some((t, true)), "{text}");
    }
}

/// A row held verbatim: the target's stored key does not normalize to
/// itself and the row holds that key. The same for a retired alias of the
/// target under the row's key. Neither row vouches for a sentence.
#[test]
fn a_verbatim_row_or_a_retired_alias_does_not_vouch_for_a_sentence() {
    let stored = "stored key";
    assert_ne!(
        crate::graph::canonical::canonical_key(stored, |_| None),
        stored,
        "the stored key must not normalize to itself"
    );
    let (mut g, i) = graph("name-row-verbatim");
    let t = planted(&mut g, i, FORWARD, stored, Logic);
    g.declare_name("lease rule", t).unwrap();
    g.declare_synonym("RULE LEASE", stored);
    assert_eq!(asked(&g, Logic, "RULE LEASE"), Some((t, false)));

    let (mut g, i) = graph("name-row-retired");
    let t = concept(&mut g, i, FORWARD, Logic);
    let alias = planted(&mut g, i, "old lease label", stored, Entity);
    upgrade(&mut g, &[(alias, t)]).unwrap();
    assert!(g.retired_alias(alias).is_some());
    g.declare_name("lease rule", t).unwrap();
    g.declare_synonym("RULE LEASE", stored);
    assert_eq!(asked(&g, Logic, "RULE LEASE"), Some((t, false)));
    assert_eq!(asked(&g, Entity, "RULE LEASE"), Some((t, true)));
}

/// A row onto a Logic named by its own words, before any import, where the
/// row holds the Logic's canonical key: the row's text reaches the name and
/// is refused as a sentence. A row that chains through another row reaches
/// no name.
#[test]
fn a_row_holding_a_sorted_key_reaches_the_name_and_is_refused() {
    let key = crate::graph::canonical::canonical_key(FORWARD, |_| None);
    assert_eq!(crate::graph::canonical::canonical_key(&key, |_| None), key);
    assert_ne!(ordered_stems(&key), ordered_stems(FORWARD));
    let (mut g, i) = graph("name-row-sorted");
    let t = concept(&mut g, i, FORWARD, Logic);
    g.declare_name("store-depends-embedder", t).unwrap();
    g.declare_synonym("lease rule", &key);
    assert_eq!(asked(&g, Logic, "lease rule"), Some((t, false)));
    assert_eq!(asked(&g, Entity, "lease rule"), Some((t, true)));
    // One hop only.
    g.declare_synonym("chained rule", "lease rule");
    assert_eq!(g.name_for_text("chained rule").map(|n| n.node_id), None);
}

/// The legacy-row cost: a stored statement's own text is refused when a
/// name bound to another ruling holds its synonym-free key, and the
/// refusal says where the text is stored instead of claiming it cannot be.
#[test]
fn a_stored_statement_keyed_apart_by_a_row_is_refused_with_stored_as() {
    for kind in [Logic, Observation] {
        let (mut g, i) = graph("name-stored-as");
        g.declare_synonym("register_user", "create_user");
        let key = crate::graph::canonical::canonical_key("create_user", |_| None);
        let first = planted(&mut g, i, "register_user", &key, kind);
        let other = concept(&mut g, i, "signup ruling", Logic);
        g.declare_name("user-register", other).unwrap();
        g.assert_invariants().unwrap();
        assert_eq!(asked(&g, kind, "register_user"), Some((other, false)));
        let r = refusal_of(&g, kind, "register_user");
        match &r.kind {
            ReferenceRefusalKind::NameOrder {
                target, stored_as, ..
            } => {
                assert_eq!(target.node, other);
                assert_eq!(*stored_as, Some(first), "{kind:?}");
            }
            other => panic!("{other:?}"),
        }
        let msg = r.to_string();
        assert!(msg.contains("already stored as concept"), "{msg}");
        assert!(msg.contains(&first.0.simple().to_string()[..8]), "{msg}");
        assert!(!msg.contains("cannot be stored"), "{msg}");
        assert!(msg.ends_with("; nothing was written"), "{msg}");
    }
}

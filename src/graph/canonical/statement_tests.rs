//! Statement identity (#375): the order sequence, `same_concept`, the insert
//! gate, `Graph::match_concept` and the load check. The strings are the ones
//! `formal/LamboProofs/Statement/Examples.lean` decides.

use std::collections::HashSet;

use super::*;
use crate::test_util::citations::graph;
use crate::time::Timestamp;
use crate::types::{AgentId, CanonizationStatus};

fn none(_: &str) -> Option<&str> {
    None
}

/// A concept of `g`'s session, not yet inserted.
fn row(g: &Graph, i: NodeId, id: u128, content: &str, concept_type: ConceptType) -> Concept {
    Concept {
        id: NodeId(uuid::Uuid::from_u128(id)),
        session_id: g.session_id().clone(),
        content: content.to_string(),
        canonical_key: canonical_key(content, none),
        concept_type,
        origin_interaction: i,
        origin_agent: AgentId::from("agent-a"),
        created_at: Timestamp::new(1_752_000_060, 0).unwrap(),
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
    }
}

/// Insert through the gate; the id, or the gate's refusal.
fn put(
    g: &mut Graph,
    i: NodeId,
    id: u128,
    content: &str,
    concept_type: ConceptType,
) -> Result<NodeId, LamboError> {
    let c = row(g, i, id, content, concept_type);
    let node = c.id;
    g.insert_concept(c, i).map(|()| node)
}

/// Whether text `a` of type `ka` is the same concept as a stored `b` of type
/// `kb`, as `Examples.lean`'s `same1` asks it.
fn same(ka: ConceptType, a: &str, kb: ConceptType, b: &str) -> bool {
    let (g, i) = graph("same");
    let stored = row(&g, i, 1, b, kb);
    same_concept(ka, &canonical_key(a, none), &ordered_stems(a), &stored)
}

/// [`Graph::match_concept`]'s whole answer.
fn asked(
    g: &Graph,
    kind: ConceptType,
    text: &str,
    created: &HashSet<NodeId>,
) -> crate::graph::ConceptMatch {
    g.match_concept(
        kind,
        &canonical_key(text, none),
        &ordered_stems(text),
        created,
    )
}

/// The one concept the text is, or `None` for a new one. An ambiguous
/// answer fails the test: the cases that expect one use [`asked`].
fn found(g: &Graph, kind: ConceptType, text: &str, created: &HashSet<NodeId>) -> Option<NodeId> {
    match asked(g, kind, text, created) {
        crate::graph::ConceptMatch::One(node) => Some(node),
        crate::graph::ConceptMatch::None => None,
        ambiguous => panic!("{kind:?} {text:?}: {ambiguous:?}"),
    }
}

use ConceptType::{Constraint, Entity, Logic, Observation, Resource};

#[test]
fn ordered_stems_keeps_the_written_order_and_a_later_capital_a() {
    let cases: [(&str, &[&str]); 22] = [
        // The issue's four pairs.
        (
            "the store depends on the embedder",
            &["store", "depend", "embedd"],
        ),
        (
            "the embedder depends on the store",
            &["embedd", "depend", "store"],
        ),
        ("X replaces Y", &["x", "replac", "y"]),
        ("Y replaces X", &["y", "replac", "x"]),
        ("retry before failover", &["retri", "befor", "failov"]),
        ("failover before retry", &["failov", "befor", "retri"]),
        ("migrate A to B", &["migrat", "a", "b"]),
        ("migrate B to A", &["migrat", "b", "a"]),
        // Stopwords, a lowercase article and a first-word `A` are dropped.
        ("the lease", &["leas"]),
        ("lease", &["leas"]),
        ("store holds a lease", &["store", "hold", "leas"]),
        ("store holds the lease", &["store", "hold", "leas"]),
        ("store holds lease", &["store", "hold", "leas"]),
        ("A lease expires", &["leas", "expir"]),
        ("A replaces B", &["replac", "b"]),
        // `a` used as a name in lower case still merges.
        ("migrate a to b", &["migrat", "b"]),
        ("migrate b to a", &["migrat", "b"]),
        // An article written `A` after the first word counts.
        ("STORE HOLDS A LEASE", &["store", "hold", "a", "leas"]),
        (
            "It fails. A retry follows",
            &["it", "fails.", "a", "retri", "follow"],
        ),
        (
            "It fails. The retry follows",
            &["it", "fails.", "retri", "follow"],
        ),
        // Another stopword used as a term is dropped wherever it stands.
        ("switch on to off", &["switch", "off"]),
        ("switch off to on", &["switch", "off"]),
    ];
    for (text, want) in cases {
        assert_eq!(ordered_stems(text), want, "{text:?}");
    }
    // Only stopwords: no stems, as the key is empty.
    assert!(ordered_stems("the").is_empty());
    assert!(ordered_stems("").is_empty());
    assert!(
        ordered_stems("A").is_empty(),
        "a lone first-word A is dropped"
    );
    assert_eq!(ordered_stems("the A"), ["a"], "A is not the first word");
    // Separators, case, camelCase, NFC and invisible characters are read as
    // the key reads them.
    assert_eq!(
        ordered_stems("Store_depending-on  Embedders"),
        ordered_stems("the store depends on the embedder")
    );
    assert_eq!(ordered_stems("UserSchema"), ["user", "schema"]);
    assert_eq!(
        ordered_stems("Caf\u{e9} rule"),
        ordered_stems("cafe\u{301}\u{200b} RULE")
    );
    // The camelCase split comes first, so an `A` it cuts off is a word.
    assert_eq!(ordered_stems("planA wins"), ["plan", "a", "win"]);
    // Empty stems are dropped, identifiers are not stemmed.
    assert_eq!(
        ordered_stems("''s-lease v2 Releases"),
        ["leas", "v2", "releas"]
    );
}

/// Without an `A` after the first word the sequence is `normalize_tokens`
/// (Lean `Statement.orderF_eq_tokensF`), and sorted it is always a superset
/// of the key's stems.
#[test]
fn ordered_stems_is_normalize_tokens_without_a_later_capital_a() {
    for text in [
        "the store depends on the embedder",
        "A lease expires",
        "single-writer-lease",
        "release 2122de39e47e for src/main.rs",
        "''s-lease of the writer",
        "",
    ] {
        assert_eq!(ordered_stems(text), normalize_tokens(text), "{text:?}");
    }
    assert_ne!(
        ordered_stems("migrate A to B"),
        normalize_tokens("migrate A to B")
    );
}

/// The synonym table is never read: the sequence is a function of the
/// content alone.
#[test]
fn ordered_stems_does_not_follow_synonyms() {
    let (mut g, _) = graph("order-syn");
    g.declare_synonym("Y replaces X", "X replaces Y");
    assert_eq!(ordered_stems("Y replaces X"), ["y", "replac", "x"]);
    assert_eq!(
        canonical_key("Y replaces X", none),
        canonical_key("X replaces Y", none)
    );
}

/// `Examples.lean`'s `stemTable1`, written there by hand: the real stemmer
/// agrees on every word.
#[test]
fn the_models_example_stems_are_the_real_stemmers() {
    for (word, stem) in [
        ("depends", "depend"),
        ("depending", "depend"),
        ("embedder", "embedd"),
        ("embedders", "embedd"),
        ("stores", "store"),
        ("replaces", "replac"),
        ("migrate", "migrat"),
        ("expires", "expir"),
        ("holds", "hold"),
    ] {
        assert_eq!(STEMMER.stem(word), stem, "{word}");
    }
}

#[test]
fn labels_are_entity_and_resource() {
    assert!(is_label(Entity) && is_label(Resource));
    assert!(!is_label(Logic) && !is_label(Constraint) && !is_label(Observation));
}

/// `issue375_pairs`: each pair shares a key and is two Logic concepts.
#[test]
fn a_reordered_statement_is_another_concept() {
    for (a, b) in [
        (
            "the store depends on the embedder",
            "the embedder depends on the store",
        ),
        ("X replaces Y", "Y replaces X"),
        ("retry before failover", "failover before retry"),
        ("migrate A to B", "migrate B to A"),
    ] {
        assert_eq!(canonical_key(a, none), canonical_key(b, none), "{a:?}");
        for kind in [Logic, Constraint, Observation] {
            assert!(!same(kind, a, kind, b), "{kind:?} {a:?} / {b:?}");
            assert!(same(kind, a, kind, a), "{kind:?} {a:?} is itself");
        }
        // As two labels they are one concept, as before (3b of the design).
        assert!(same(Entity, a, Resource, b), "{a:?} / {b:?} as labels");
    }
}

/// `restatements_match`, `labels_ignore_order`, `order_rule_merges` and
/// `order_rule_splits`.
#[test]
fn same_concept_follows_the_model_examples() {
    let the_same = [
        (
            Logic,
            "the store depends on the embedder",
            Logic,
            "Store depending on embedders",
        ),
        (Constraint, "the lease", Constraint, "lease"),
        (Logic, "A lease expires", Logic, "the lease expires"),
        (Logic, "A lease expires", Observation, "lease-expires"),
        (
            Logic,
            "store_depends on embedder",
            Entity,
            "store depends embedder",
        ),
        (Logic, "store holds a lease", Logic, "store holds the lease"),
        (Logic, "store holds a lease", Logic, "store holds lease"),
        (Entity, "user schema", Entity, "schema user"),
        (Entity, "user schema", Resource, "schema of the user"),
        (Entity, "user schema", Logic, "user schema"),
        // What the order rule still merges.
        (Logic, "switch on to off", Logic, "switch off to on"),
        (Logic, "retry and fail", Logic, "retry or fail"),
        (Logic, "copy X to Y", Logic, "copy X for Y"),
        (Logic, "A replaces B", Logic, "replaces B"),
        (Logic, "migrate a to b", Logic, "migrate b to a"),
    ];
    for (ka, a, kb, b) in the_same {
        assert!(same(ka, a, kb, b), "{ka:?} {a:?} is {kb:?} {b:?}");
        assert!(same(kb, b, ka, a), "{kb:?} {b:?} is {ka:?} {a:?}");
    }
    let different = [
        (Entity, "user schema", Logic, "schema user"),
        // What it newly splits: a capital `A` after the first word.
        (Logic, "STORE HOLDS A LEASE", Logic, "store holds a lease"),
        (
            Logic,
            "It fails. A retry follows",
            Logic,
            "It fails. The retry follows",
        ),
        // Another key is never the same concept.
        (Entity, "user schema", Entity, "user table"),
    ];
    for (ka, a, kb, b) in different {
        assert!(!same(ka, a, kb, b), "{ka:?} {a:?} is not {kb:?} {b:?}");
        assert!(!same(kb, b, ka, a), "{kb:?} {b:?} is not {ka:?} {a:?}");
    }
    // Both splits share a key, so today's key alone would merge them.
    assert_eq!(
        canonical_key("STORE HOLDS A LEASE", none),
        canonical_key("store holds a lease", none)
    );
}

/// `same_not_transitive`: a label is the same concept as a label in another
/// order and as a statement in its own, which are not each other.
#[test]
fn same_concept_is_not_transitive_across_types() {
    assert!(same(Entity, "schema user", Entity, "user schema"));
    assert!(same(Entity, "user schema", Logic, "user schema"));
    assert!(!same(Entity, "schema user", Logic, "user schema"));
}

/// The insert gate (`Statement.insert_uniq`): a non-Observation enters
/// unless another non-Observation is the same concept.
#[test]
fn the_insert_gate_takes_a_reordered_statement_and_refuses_the_same_concept() {
    let (mut g, i) = graph("gate");
    let l1 = put(&mut g, i, 1, "the store depends on the embedder", Logic).unwrap();
    // The reverse, as a Logic and as a Constraint, is another concept.
    let l2 = put(&mut g, i, 2, "the embedder depends on the store", Logic).unwrap();
    assert_ne!(l1, l2);
    put(
        &mut g,
        i,
        3,
        "depends the embedder on the store",
        Constraint,
    )
    .unwrap();
    // The same order again is refused, whatever the type or spelling.
    for (id, text, kind) in [
        (4, "Store depending on embedders", Logic),
        (5, "the store depends on the embedder", Constraint),
        (6, "store depends embedder", Entity),
    ] {
        let err = put(&mut g, i, id, text, kind).unwrap_err().to_string();
        assert!(err.contains("collides with concept"), "{text:?}: {err}");
        assert!(!err.contains("  "), "{text:?}: {err}");
    }
    // A label in an order no statement has may share the key.
    let e = put(&mut g, i, 7, "depends store embedder", Entity).unwrap();
    // A second label may not, in any order, Entity or Resource.
    assert!(put(&mut g, i, 8, "embedder store depends", Entity).is_err());
    assert!(put(&mut g, i, 9, "store embedder depends", Resource).is_err());
    // Observations are exempt, in any order and any number.
    put(
        &mut g,
        i,
        10,
        "the store depends on the embedder",
        Observation,
    )
    .unwrap();
    put(
        &mut g,
        i,
        11,
        "the store depends on the embedder",
        Observation,
    )
    .unwrap();
    // A re-upsert of the same concept passes; one that rewrites its content
    // into another concept's order is refused, and changes nothing.
    put(&mut g, i, 1, "The store depends on the embedder", Logic).unwrap();
    let before = g.snapshot();
    assert!(put(&mut g, i, 7, "the embedder depends on the store", Entity).is_err());
    assert_eq!(g.snapshot(), before);
    g.assert_invariants().unwrap();
    assert_eq!(
        g.concepts_by_key(&canonical_key("store depends embedder", none))
            .len(),
        4,
        "{l1} {l2} {e}"
    );
}

/// `Statement.matchText`: the concept in the text's own order; otherwise, for a
/// label, the label with its key.
#[test]
fn match_concept_takes_the_text_own_order_then_a_label() {
    let (mut g, i) = graph("match");
    let no = HashSet::new();
    let fwd = put(&mut g, i, 5, "the store depends on the embedder", Logic).unwrap();
    // A restatement in the same order matches, whatever its type.
    for kind in [Logic, Constraint, Observation, Entity, Resource] {
        assert_eq!(
            found(&g, kind, "Store depending on embedders", &no),
            Some(fwd)
        );
    }
    // The reverse matches nothing: not as a sentence, and not as a label,
    // because no label holds the key.
    for kind in [Logic, Constraint, Observation, Entity, Resource] {
        assert_eq!(
            found(&g, kind, "the embedder depends on the store", &no),
            None
        );
    }
    let rev = put(&mut g, i, 4, "the embedder depends on the store", Logic).unwrap();
    assert_eq!(
        found(&g, Logic, "embedder depends on store", &no),
        Some(rev)
    );
    assert_eq!(
        found(&g, Logic, "store depends on embedder", &no),
        Some(fwd)
    );
    assert_eq!(found(&g, Logic, "depends store embedder", &no), None);
    // Another key matches nothing.
    assert_eq!(found(&g, Entity, "store depends on the index", &no), None);
}

/// `label_has_two_matches` and #403: a label text that is the same concept
/// as a label in another order and as a statement in its own is ambiguous,
/// whichever has the lower id and whichever was stored first. Before #403
/// it took the statement, so the text moved from the label to the statement
/// when the statement was written.
#[test]
fn a_label_between_a_label_and_a_statement_is_ambiguous_whatever_the_ids() {
    use crate::graph::ConceptMatch::Ambiguous;
    for (label_id, statement_id) in [(1, 2), (2, 1)] {
        for label_first in [true, false] {
            let what = format!("ids {label_id}/{statement_id}, label first: {label_first}");
            let (mut g, i) = graph("two-matches");
            let no = HashSet::new();
            let (label, statement) = if label_first {
                let label = put(&mut g, i, label_id, "schema user", Entity).unwrap();
                // Alone, the label answers on the key in any order.
                assert_eq!(found(&g, Entity, "user schema", &no), Some(label), "{what}");
                assert_eq!(
                    found(&g, Resource, "schema of the user", &no),
                    Some(label),
                    "{what}"
                );
                // A sentence in another order does not match a label.
                assert_eq!(found(&g, Logic, "user schema", &no), None, "{what}");
                let statement = put(&mut g, i, statement_id, "user schema", Logic).unwrap();
                (label, statement)
            } else {
                // The mirror history: the statement first. Alone, it is what
                // the label text in its order is.
                let statement = put(&mut g, i, statement_id, "user schema", Logic).unwrap();
                assert_eq!(
                    found(&g, Entity, "user schema", &no),
                    Some(statement),
                    "{what}"
                );
                assert_eq!(found(&g, Entity, "schema user", &no), None, "{what}");
                let label = put(&mut g, i, label_id, "schema user", Entity).unwrap();
                (label, statement)
            };
            g.assert_invariants().unwrap();
            // With both stored the label text in the statement's order is
            // neither: it never moves from one to the other.
            for kind in [Entity, Resource] {
                assert_eq!(
                    asked(&g, kind, "user schema", &no),
                    Ambiguous { label, statement },
                    "{what} {kind:?}"
                );
                assert_eq!(
                    asked(&g, kind, "User Schemas", &no),
                    Ambiguous { label, statement },
                    "{what} {kind:?}"
                );
                // The label's own spelling, and any third order, is the label.
                assert_eq!(found(&g, kind, "schema user", &no), Some(label), "{what}");
                assert_eq!(
                    found(&g, kind, "schema of the user", &no),
                    Some(label),
                    "{what}"
                );
            }
            // A sentence is never ambiguous.
            for kind in [Logic, Constraint, Observation] {
                assert_eq!(
                    found(&g, kind, "user schema", &no),
                    Some(statement),
                    "{what}"
                );
                assert_eq!(found(&g, kind, "schema user", &no), Some(label), "{what}");
            }
            // `canonicalize` refuses it with both concepts, and writes nothing.
            let before = g.snapshot();
            let err = canonicalize("user schema", Entity, &g).unwrap_err();
            let LamboError::Reference(r) = &err else {
                panic!("{err}")
            };
            assert_eq!(r.field, crate::types::ReferenceField::ConceptText, "{err}");
            match &r.kind {
                crate::types::ReferenceRefusalKind::AmbiguousText {
                    label: l,
                    statement: st,
                } => {
                    assert_eq!((l.node, l.concept_type), (Some(label), Entity), "{err}");
                    assert_eq!(
                        (st.node, st.concept_type),
                        (Some(statement), Logic),
                        "{err}"
                    );
                }
                other => panic!("{other:?}"),
            }
            assert_eq!(g.snapshot(), before, "{what}");
        }
    }
}

/// #403 with an Observation of the text's own call as the statement: the
/// created set makes it a match in the text's word order, and a stored label
/// in another order then makes the label text ambiguous.
#[test]
fn a_label_between_a_label_and_the_calls_own_observation_is_ambiguous() {
    let (mut g, i) = graph("two-matches-observation");
    let label = put(&mut g, i, 1, "schema user", Entity).unwrap();
    let obs = put(&mut g, i, 2, "user schema", Observation).unwrap();
    // A stored Observation is never matched, so the text is the label.
    assert_eq!(
        found(&g, Entity, "user schema", &HashSet::new()),
        Some(label)
    );
    assert_eq!(
        asked(&g, Entity, "user schema", &HashSet::from([obs])),
        crate::graph::ConceptMatch::Ambiguous {
            label,
            statement: obs
        }
    );
}

/// `call_holds_created_only`: a stored Observation is never matched; one the
/// call created is, by key and order, through the set.
#[test]
fn match_concept_finds_an_observation_only_when_the_call_created_it() {
    let (mut g, i) = graph("created");
    let no = HashSet::new();
    let obs = put(&mut g, i, 1, "retry before failover", Observation).unwrap();
    let rev = put(&mut g, i, 2, "failover before retry", Observation).unwrap();
    for kind in [Observation, Logic, Entity] {
        assert_eq!(
            found(&g, kind, "retry before failover", &no),
            None,
            "{kind:?}"
        );
    }
    for created in [HashSet::from([obs, rev]), HashSet::from([rev, obs])] {
        for kind in [Observation, Logic, Entity] {
            assert_eq!(
                found(&g, kind, "Retry before the failover", &created),
                Some(obs),
                "{kind:?}"
            );
            assert_eq!(
                found(&g, kind, "failover before retry", &created),
                Some(rev),
                "{kind:?}"
            );
        }
        // Not by key alone: an Observation is a sentence, so a label in a
        // third order does not fall back to it.
        assert_eq!(found(&g, Entity, "before retry failover", &created), None);
    }
    // A created node with another key, or an interaction id, is not a match.
    assert_eq!(
        found(
            &g,
            Observation,
            "retry after failover",
            &HashSet::from([obs, i])
        ),
        None
    );
    // A stored non-Observation is found with or without the set.
    let logic = put(&mut g, i, 3, "retry before failover", Logic).unwrap();
    assert_eq!(
        found(&g, Observation, "retry before failover", &no),
        Some(logic)
    );
}

/// The load check (`Statement.LoadOk`): two statements with one key load
/// when their orders differ; the same order, or two labels, do not.
#[test]
fn the_load_check_is_one_concept_per_key_and_word_order() {
    let (mut g, i) = graph("load");
    put(&mut g, i, 1, "the store depends on the embedder", Logic).unwrap();
    put(&mut g, i, 2, "the embedder depends on the store", Logic).unwrap();
    put(&mut g, i, 3, "depends store embedder", Entity).unwrap();
    put(&mut g, i, 4, "an unrelated ruling", Logic).unwrap();
    put(
        &mut g,
        i,
        5,
        "the store depends on the embedder",
        Observation,
    )
    .unwrap();
    let snap = g.snapshot();
    let loaded = Graph::from_snapshot(snap.clone()).expect("a reversed pair loads");
    assert_eq!(loaded.concepts().count(), 5);

    let rewrite = |id: u128, content: &str, concept_type: ConceptType| {
        let mut snap = snap.clone();
        let c = snap
            .concepts
            .iter_mut()
            .find(|c| c.id.0 == uuid::Uuid::from_u128(id))
            .unwrap();
        c.content = content.to_string();
        c.canonical_key = canonical_key(content, none);
        c.concept_type = concept_type;
        Graph::from_snapshot(snap)
            .map(|_| ())
            .map_err(|e| e.to_string())
    };
    // Two Logic rows with one key and one order.
    let err = rewrite(4, "Store depending on embedders", Logic).unwrap_err();
    assert!(!err.contains("  "), "{err}");
    assert!(err.contains("have the same word order"), "{err}");
    // A statement in a label's order.
    let err = rewrite(4, "depends store embedder", Constraint).unwrap_err();
    assert!(err.contains("have the same word order"), "{err}");
    // Two labels with one key, in different orders.
    let err = rewrite(4, "embedder store depends", Resource).unwrap_err();
    assert!(err.contains("are both labels"), "{err}");
    // A third order, and an Observation in a taken order, load.
    rewrite(4, "embedder store depends", Logic).unwrap();
    rewrite(4, "the store depends on the embedder", Observation).unwrap();
}

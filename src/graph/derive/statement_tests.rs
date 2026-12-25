//! #375 and #402 on the graph-level write path: the dry run ([`plan_ends`]), the
//! synchronous derive, `record_action`, and the legacy synonym rows a
//! durable name may sit beside. The `Memory`-level cases, over both match
//! strategies and the asynchronous ack, are in
//! `memory::tests::statement_order`.

use super::*;
use crate::graph::action::{record_action, Action};
use crate::graph::canonical::canonical_key;
use crate::graph::names::upgrade;
use crate::test_util::citations::{concept, graph};
use crate::types::{EdgeType, Node, ReferenceField, ReferenceRefusalKind};
use ConceptType::{Constraint, Entity, Logic, Observation, Resource};

const FORWARD: &str = "the store depends on the embedder";
const REVERSE: &str = "the embedder depends on the store";

fn agent() -> AgentId {
    AgentId::new("agent-a")
}

/// What one text, declared alone as `kind`, is: the dry run's answer, then
/// the write's. They must agree: the ack is the first and the commit the
/// second.
#[derive(Debug, PartialEq, Eq)]
enum Is {
    Matched(NodeId),
    New,
    /// Refused by the name rule: the name's target and `stored_as`.
    NameOrder(NodeId, Option<NodeId>),
    Retired,
    /// Refused as a label that matches two concepts (#403): the label and
    /// the statement.
    Ambiguous(Option<NodeId>, Option<NodeId>),
}

fn refused(err: &LamboError) -> Is {
    let LamboError::Reference(r) = err else {
        panic!("not a reference refusal: {err}")
    };
    if let ReferenceRefusalKind::AmbiguousText { label, statement } = &r.kind {
        assert_eq!(r.field, ReferenceField::ConceptText, "{err}");
        return Is::Ambiguous(label.node, statement.node);
    }
    assert_eq!(r.field, ReferenceField::Name, "{err}");
    match &r.kind {
        ReferenceRefusalKind::NameOrder {
            target, stored_as, ..
        } => Is::NameOrder(target.node, *stored_as),
        ReferenceRefusalKind::Retired { .. } => Is::Retired,
        other => panic!("{other:?}"),
    }
}

/// The dry run's answer and the write's, on a copy of `g`, asserted equal.
fn asked(g: &Graph, i: NodeId, kind: ConceptType, text: &str) -> Is {
    let none = ParentOf::none();
    let planned = match plan_ends(g, &[(text, kind)], &none) {
        Ok(plan) => match plan.concepts[0].end {
            End::Node(id) => Is::Matched(id),
            End::New(_) => Is::New,
        },
        Err(e) => refused(&e),
    };
    let mut copy = g.clone();
    let before = copy.snapshot();
    let written = match derive(&mut copy, i, &agent(), &[(text, kind)], &none, 10) {
        Ok(out) if out.created.is_empty() => Is::Matched(out.matched[0]),
        Ok(_) => Is::New,
        // A repeated Observation is not the name rule's refusal: the text
        // is the stored Observation, and the write refuses to repeat it. Any
        // other refusal is unexpected and fails in `refused`.
        Err(LamboError::Store(e))
            if kind == Observation
                && e.is_input_refusal()
                && e.to_string().contains("is declared as an Observation") =>
        {
            assert_eq!(copy.snapshot(), before);
            return planned;
        }
        Err(e) => {
            assert_eq!(copy.snapshot(), before, "a refusal writes nothing");
            refused(&e)
        }
    };
    assert_eq!(
        planned, written,
        "ack and commit disagree on {text:?} {kind:?}"
    );
    planned
}

fn nodes_with_key(g: &Graph, text: &str) -> usize {
    let key = canonical_key(text, |_| None);
    g.concepts().filter(|c| c.canonical_key == key).count()
}

/// The dry run folds two spellings of one new concept into one entry and
/// keeps two word orders apart, for declared concepts and `parent_of` ends
/// alike, and reports which entries the call declares.
#[test]
fn the_dry_run_plans_one_new_concept_per_statement() {
    let (g, _) = graph("plan-ends");
    let declared = [(FORWARD, Observation), (FORWARD, Logic)];
    let restated = ParentOf::from_pairs(&[("a doc", "Store depending on embedders")]);
    let plan = plan_ends(&g, &declared, &restated).unwrap();
    assert_eq!(plan.concepts[0].end, plan.concepts[1].end);
    assert_eq!(plan.new.len(), 2, "the statement and the doc");
    assert_eq!(
        plan.new[0].kind, Observation,
        "the first declaration creates it"
    );
    // A restatement as an end is the declared concept.
    assert_eq!(plan.pairs[0][1].end, plan.concepts[0].end);
    let declared_new: Vec<bool> = plan.new.iter().map(|n| n.declared).collect();
    assert_eq!(declared_new, [true, false]);

    // The reverse as an end is a label (the call does not declare it), and
    // a label in another order is not a statement: a third new concept.
    let reversed = ParentOf::from_pairs(&[("a doc", REVERSE)]);
    let plan = plan_ends(&g, &declared, &reversed).unwrap();
    assert_eq!(plan.new.len(), 3, "the statement, the doc, the reverse");
    assert_ne!(plan.pairs[0][1].end, plan.concepts[0].end);
    assert!(matches!(plan.pairs[0][1].end, End::New(_)));

    // Both ends in one call (#403): the restatement would then be the
    // declared statement and the new label at once, so the call is refused,
    // in either order of the pairs.
    for pairs in [
        [
            ("a doc", "Store depending on embedders"),
            ("a doc", REVERSE),
        ],
        [
            ("a doc", REVERSE),
            ("a doc", "Store depending on embedders"),
        ],
    ] {
        let err = plan_ends(&g, &declared, &ParentOf::from_pairs(&pairs)).unwrap_err();
        let LamboError::Reference(r) = &err else {
            panic!("{err}")
        };
        let ReferenceRefusalKind::AmbiguousText { label, statement } = &r.kind else {
            panic!("{err}")
        };
        assert_eq!((label.node, label.concept_type), (None, Entity), "{err}");
        assert_eq!(
            (statement.node, statement.concept_type),
            (None, Observation),
            "{err}"
        );
    }

    // Declared in both orders, each end takes its own.
    let plan = plan_ends(
        &g,
        &[(FORWARD, Logic), (REVERSE, Logic)],
        &ParentOf::from_pairs(&[(FORWARD, REVERSE)]),
    )
    .unwrap();
    assert_ne!(plan.concepts[0].end, plan.concepts[1].end);
    assert_eq!(plan.pairs[0][0].end, plan.concepts[0].end);
    assert_eq!(plan.pairs[0][1].end, plan.concepts[1].end);
    assert_eq!(plan.new.len(), 2);
    assert!(plan.concepts.iter().all(|c| !c.named));
}

/// The dry run and the write agree on stored concepts: a statement in its
/// order, a label by key, a stored Observation never, and a named target
/// through its name, with `named` set: a label in any order, a sentence
/// only in the target's own (#402).
#[test]
fn the_dry_run_and_the_write_agree_on_stored_concepts() {
    let (mut g, i) = graph("plan-agree");
    let forward = concept(&mut g, i, FORWARD, Logic);
    let noted = concept(&mut g, i, "the disk filled at noon", Observation);
    assert_eq!(
        asked(&g, i, Logic, "Store depending on embedders"),
        Is::Matched(forward)
    );
    assert_eq!(asked(&g, i, Constraint, FORWARD), Is::Matched(forward));
    assert_eq!(asked(&g, i, Logic, REVERSE), Is::New);
    // A label is a statement only in the statement's own order.
    assert_eq!(asked(&g, i, Entity, FORWARD), Is::Matched(forward));
    assert_eq!(asked(&g, i, Entity, REVERSE), Is::New);
    assert_eq!(asked(&g, i, Logic, "the disk filled at noon"), Is::New);
    assert_eq!(asked(&g, i, Entity, "the disk filled at noon"), Is::New);

    g.declare_name("noon disk note", noted).unwrap();
    let plan = plan_ends(&g, &[("noon disk note", Entity)], &ParentOf::none()).unwrap();
    assert_eq!(plan.concepts[0].end, End::Node(noted));
    assert!(plan.concepts[0].named);
    // The name's words are not the Observation's: no sentence is it.
    for text in ["noon disk note", "disk note noon"] {
        for kind in [Logic, Constraint, Observation] {
            assert_eq!(
                asked(&g, i, kind, text),
                Is::NameOrder(noted, None),
                "{text} {kind:?}"
            );
        }
    }
    assert_eq!(asked(&g, i, Resource, "disk note noon"), Is::Matched(noted));
    assert_eq!(asked(&g, i, Logic, "the disk filled at noon"), Is::New);

    // A name with the target's own key: a sentence in the target's order
    // is the target through the name, a stored Observation included.
    let said = concept(&mut g, i, "retry before failover", Observation);
    g.declare_name("retry-before-failover", said).unwrap();
    let plan = plan_ends(&g, &[("Retry before failover", Logic)], &ParentOf::none()).unwrap();
    assert_eq!(plan.concepts[0].end, End::Node(said));
    assert!(plan.concepts[0].named);
    assert_eq!(
        asked(&g, i, Logic, "Retry before failover"),
        Is::Matched(said)
    );
    assert_eq!(
        asked(&g, i, Logic, "failover before retry"),
        Is::NameOrder(said, None)
    );
}

/// A synonym row (whole text onto whole text) joins two labels. It does not
/// make two statements one: the row gives them one key, and the word orders
/// are compared on the words as written.
#[test]
fn a_synonym_joins_labels_and_not_statements() {
    let (mut g, i) = graph("synonym-labels");
    g.declare_synonym("signup flow", "registration flow");
    let label = concept(&mut g, i, "registration flow", Entity);
    assert_eq!(asked(&g, i, Entity, "signup flow"), Is::Matched(label));
    assert_eq!(asked(&g, i, Resource, "signup flow"), Is::Matched(label));

    let (mut g, i) = graph("synonym-statements");
    g.declare_synonym("signup needs email", "registration needs email");
    let ruling = concept(&mut g, i, "registration needs email", Logic);
    assert_eq!(asked(&g, i, Logic, "signup needs email"), Is::New);
    assert_eq!(asked(&g, i, Entity, "signup needs email"), Is::New);
    assert_eq!(
        asked(&g, i, Logic, "Registration needs emails"),
        Is::Matched(ruling)
    );
}

/// A synonym onto a named statement: the text reaches the name through the
/// row. As a label it is the name's target, on a derive, as `record_action`
/// text and as a `depends_on` text; as a sentence it is refused, because
/// the row does not vouch for it (#402). With the target removed it is
/// refused as retired, and creates nothing.
#[test]
fn a_synonym_onto_a_named_statement_reaches_the_name_until_it_is_removed() {
    for target_text in ["create_user", "signup ruling"] {
        let (mut g, i) = graph("synonym-named");
        let t = concept(&mut g, i, target_text, Logic);
        g.declare_name("create-user", t).unwrap();
        g.declare_synonym("register_user", "create_user");
        for kind in [Logic, Constraint, Observation] {
            assert_eq!(
                asked(&g, i, kind, "register_user"),
                Is::NameOrder(t, None),
                "{kind:?}"
            );
        }
        for kind in [Entity, Resource] {
            assert_eq!(
                asked(&g, i, kind, "register_user"),
                Is::Matched(t),
                "{kind:?}"
            );
        }
        let mut acted = g.clone();
        let out = record_action(
            &mut acted,
            i,
            &agent(),
            &Action {
                repo_scope: None,
                event_time: None,
                action: "shipped the signup form",
                produces: &[],
                modifies: &[],
                depends_on: &["register_user"],
            },
        )
        .unwrap();
        assert!(acted
            .edge_between(out.action_node, t, EdgeType::Dependency)
            .is_some());
        assert_eq!(out.created, vec![out.action_node], "{target_text}");
        // #385: an action's text is a sentence, so the name takes it only
        // in its target's word order, which a synonym row does not give.
        let mut acted = g.clone();
        let before = acted.snapshot();
        let err = record_action(
            &mut acted,
            i,
            &agent(),
            &Action {
                repo_scope: None,
                event_time: None,
                action: "register_user",
                produces: &["a signup form"],
                modifies: &[],
                depends_on: &[],
            },
        )
        .unwrap_err();
        match err {
            LamboError::Reference(r) => {
                assert_eq!(r.field, crate::types::ReferenceField::ActionText);
                assert!(
                    matches!(r.kind, ReferenceRefusalKind::NameOrder { .. }),
                    "{target_text}: {r}"
                );
            }
            other => panic!("{target_text}: {other}"),
        }
        assert_eq!(acted.snapshot(), before, "{target_text}");

        g.remove_node(t).unwrap();
        for kind in [Logic, Entity] {
            assert_eq!(asked(&g, i, kind, "register_user"), Is::Retired, "{kind:?}");
        }
    }
}

/// Imported synonym rows. A row's spelling is refused as a sentence and is
/// the named statement as a label, in both the dry run and the write,
/// whatever is written afterwards (#402; before it the row made the
/// sentence the statement). The reverse statement, which #375 lets be
/// stored when no name holds the key, changes neither answer.
#[test]
fn an_imported_rows_text_is_refused_as_a_sentence_whatever_is_stored() {
    for swapped in [false, true] {
        let (mut g, i) = graph("rows-import");
        let t = concept(&mut g, i, FORWARD, Logic);
        g.declare_synonym("lease rule", FORWARD);
        g.declare_synonym("RULE LEASE", FORWARD);
        assert_eq!(upgrade(&mut g, &[]).unwrap().names_migrated, 1);
        let spellings = if swapped {
            ["RULE LEASE", "lease rule"]
        } else {
            ["lease rule", "RULE LEASE"]
        };
        for text in spellings {
            assert_eq!(asked(&g, i, Logic, text), Is::NameOrder(t, None), "{text}");
            assert_eq!(asked(&g, i, Entity, text), Is::Matched(t), "{text}");
        }
        // The name is `lease rule`, not the statement's key: the reverse is
        // free to be stored, and is.
        assert_eq!(asked(&g, i, Logic, REVERSE), Is::New);
        let out = derive(
            &mut g,
            i,
            &agent(),
            &[(REVERSE, Logic)],
            &ParentOf::none(),
            10,
        )
        .unwrap();
        let reverse = out.created[0];
        assert_ne!(reverse, t);
        for text in spellings {
            for kind in [Logic, Constraint, Observation] {
                assert_eq!(
                    asked(&g, i, kind, text),
                    Is::NameOrder(t, None),
                    "{text} {kind:?} after"
                );
            }
            assert_eq!(asked(&g, i, Entity, text), Is::Matched(t), "{text} after");
        }
        assert_eq!(asked(&g, i, Logic, FORWARD), Is::Matched(t));
        assert_eq!(asked(&g, i, Logic, REVERSE), Is::Matched(reverse));
        g.assert_invariants().unwrap();

        // An import after the write has to choose between the two, cannot,
        // and changes nothing.
        g.declare_synonym("embedder rule", FORWARD);
        let before = g.snapshot();
        let err = upgrade(&mut g, &[]).unwrap_err().to_string();
        assert!(err.contains("ambiguous"), "{err}");
        assert_eq!(g.snapshot(), before);
    }
}

/// A legacy import that runs after a row's text was written as its own
/// concept (design section 2). Rows `register_user` and `signup_user` lead
/// onto the unnamed Logic `create_user`; the Logic `register_user` is then
/// derived and becomes a second concept with `create_user`'s key. Every
/// row onto that key is now ambiguous: the import refuses and changes
/// nothing until each has a name, one `declare_name` per row.
#[test]
fn an_import_after_a_rows_text_was_written_needs_a_name_per_row() {
    let (mut g, i) = graph("rows-import-late");
    let first = concept(&mut g, i, "create_user", Logic);
    g.declare_synonym("register_user", "create_user");
    g.declare_synonym("signup_user", "create_user");
    // The row gives the text the Logic's key and not its word order.
    assert_eq!(asked(&g, i, Logic, "register_user"), Is::New);
    let second = concept(&mut g, i, "register_user", Logic);
    assert_ne!(second, first);
    let key_of = |g: &Graph, id| match g.node(id) {
        Some(Node::Concept(c)) => c.canonical_key.clone(),
        _ => unreachable!(),
    };
    assert_eq!(key_of(&g, second), key_of(&g, first));
    g.assert_invariants().unwrap();

    let refused_unchanged = |g: &mut Graph| {
        let before = g.snapshot();
        let err = upgrade(g, &[]).unwrap_err().to_string();
        assert!(err.contains("ambiguous"), "{err}");
        assert_eq!(g.snapshot(), before, "a refused import changes nothing");
        err
    };
    refused_unchanged(&mut g);
    // One assignment covers its own row and no other.
    assert!(g.declare_name("register_user", first).unwrap());
    let err = refused_unchanged(&mut g);
    assert!(err.contains("signup_user"), "{err}");
    assert!(g.declare_name("signup_user", first).unwrap());
    upgrade(&mut g, &[]).unwrap();
    // Both texts now reach the first concept as labels. As sentences they
    // are refused (#402): `register_user` is the extra concept's own text,
    // which the refusal points at, and is no longer folded into the first.
    for text in ["register_user", "signup_user"] {
        assert_eq!(asked(&g, i, Entity, text), Is::Matched(first), "{text}");
    }
    assert_eq!(
        asked(&g, i, Logic, "register_user"),
        Is::NameOrder(first, Some(second))
    );
    assert_eq!(
        asked(&g, i, Logic, "signup_user"),
        Is::NameOrder(first, None)
    );
    // The extra concept stays as it is.
    assert!(g.node(second).is_some());
    g.assert_invariants().unwrap();
}

/// The same late import when the row's own words are the named concept's in
/// another order: the extra concept then holds the key the row's name needs,
/// so the assignment is refused, naming it, until it is retracted.
#[test]
fn a_late_import_of_a_reversed_row_needs_the_extra_concept_retracted_first() {
    let (mut g, i) = graph("rows-import-late-reversed");
    let first = concept(&mut g, i, FORWARD, Logic);
    g.declare_synonym(REVERSE, FORWARD);
    let extra = concept(&mut g, i, REVERSE, Logic);
    assert_ne!(extra, first);
    match g.declare_name(REVERSE, first).unwrap_err() {
        LamboError::Reference(r) => {
            assert_eq!(r.kind, ReferenceRefusalKind::NameTaken { target: extra });
        }
        other => panic!("{other}"),
    }
    g.remove_node(extra).unwrap();
    assert!(g.declare_name(REVERSE, first).unwrap());
    upgrade(&mut g, &[]).unwrap();
    // The name is the statement's reverse: as a sentence it is refused
    // (#402), where the name's own words used to fold it into the statement.
    assert_eq!(asked(&g, i, Logic, REVERSE), Is::NameOrder(first, None));
    assert_eq!(asked(&g, i, Entity, REVERSE), Is::Matched(first));
    assert_eq!(asked(&g, i, Logic, FORWARD), Is::Matched(first));
    g.assert_invariants().unwrap();
}

/// A synonym declared between two stored statements that are each other's
/// reverse makes them nothing new: the row is never read for word order,
/// so the graph still passes its invariants and still loads (Lean
/// `Statement.synonym_order_breaks_uniq` is the model of what reading it
/// would break).
#[test]
fn a_synonym_between_two_stored_reversed_statements_keeps_the_invariants() {
    let (mut g, i) = graph("synonym-reversed-pair");
    let forward = concept(&mut g, i, FORWARD, Logic);
    let reverse = concept(&mut g, i, REVERSE, Logic);
    assert_ne!(forward, reverse);
    for (from, to) in [(REVERSE, FORWARD), (FORWARD, REVERSE)] {
        g.declare_synonym(from, to);
        g.assert_invariants().unwrap();
        Graph::from_snapshot(g.snapshot()).unwrap();
        assert_eq!(asked(&g, i, Logic, FORWARD), Is::Matched(forward));
        assert_eq!(asked(&g, i, Logic, REVERSE), Is::Matched(reverse));
    }
    assert_eq!(nodes_with_key(&g, FORWARD), 2);
}

/// The costs of the name rule, pinned: the name's own words and a harmless
/// reordering of them are refused as a sentence on a concept with other
/// text, and so is a restatement that differs in a later capital `A`,
/// whatever the name spells. And #402 itself: a name in the reverse order
/// of its statement refuses the reversed sentence.
#[test]
fn the_costs_of_the_name_rule() {
    let (mut g, i) = graph("name-costs");
    let lease = concept(&mut g, i, "writes go through the holder", Logic);
    g.declare_name("writer-lease", lease).unwrap();
    for text in ["writer lease", "writer-lease", "lease of the writer"] {
        assert_eq!(
            asked(&g, i, Logic, text),
            Is::NameOrder(lease, None),
            "{text}"
        );
        assert_eq!(asked(&g, i, Entity, text), Is::Matched(lease), "{text}");
    }
    assert_eq!(
        asked(&g, i, Logic, "Writes go through the holder"),
        Is::Matched(lease)
    );

    // A restatement that differs in a later capital `A`, which the order
    // sequence keeps: refused, also when the name is the statement's words
    // in order, which took it before #402.
    for name in ["store-holds-lease", "lease-store-holds"] {
        let (mut g, i) = graph("name-costs-case");
        let t = concept(&mut g, i, "STORE HOLDS A LEASE", Logic);
        g.declare_name(name, t).unwrap();
        assert_eq!(asked(&g, i, Logic, "STORE HOLDS A LEASE"), Is::Matched(t));
        assert_eq!(
            asked(&g, i, Logic, "store holds a lease"),
            Is::NameOrder(t, None),
            "{name}"
        );
        assert_eq!(nodes_with_key(&g, "store holds a lease"), 1);
    }
    // #402: a name in the reverse order of its statement no longer takes
    // the reversed sentence as the statement, of any sentence type.
    let (mut g, i) = graph("name-costs-gap");
    let t = concept(&mut g, i, FORWARD, Logic);
    g.declare_name("embedder-depends-store", t).unwrap();
    for kind in [Logic, Constraint, Observation] {
        assert_eq!(
            asked(&g, i, kind, REVERSE),
            Is::NameOrder(t, None),
            "{kind:?}"
        );
    }
    assert_eq!(asked(&g, i, Logic, FORWARD), Is::Matched(t));
    assert_eq!(nodes_with_key(&g, FORWARD), 1);
}

/// The legacy-row cost: a stored statement whose row keys it apart from its
/// own words is refused under a name that holds those words' key, and the
/// refusal points at the stored concept.
#[test]
fn a_statement_keyed_apart_by_a_row_is_refused_with_where_it_is_stored() {
    let (mut g, i) = graph("rows-stored-as");
    g.declare_synonym("register_user", "create_user");
    // Derived while the row was in force: stored under the row's key.
    let first = concept(&mut g, i, "register_user", Logic);
    let other = concept(&mut g, i, "signup ruling", Logic);
    g.declare_name("user-register", other).unwrap();
    g.assert_invariants().unwrap();
    assert_eq!(
        asked(&g, i, Logic, "register_user"),
        Is::NameOrder(other, Some(first))
    );
    let err = derive(
        &mut g.clone(),
        i,
        &agent(),
        &[("register_user", Logic)],
        &ParentOf::none(),
        10,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("already stored as concept"), "{err}");
    assert!(!err.contains("cannot be stored"), "{err}");
}

/// A call's own writes: a concept it created is found again by a later
/// spelling, with the type it was created with, and a second declaration
/// does not retype it or write a second `Derives` edge.
#[test]
fn a_call_finds_what_it_created_and_only_that() {
    let (mut g, i) = graph("call-set");
    let out = derive(
        &mut g,
        i,
        &agent(),
        &[
            ("retry before failover", Observation),
            ("Retry before the failover", Logic),
            ("failover before retry", Observation),
        ],
        &ParentOf::from_pairs(&[("runbook", "RETRY BEFORE FAILOVER")]),
        10,
    )
    .unwrap();
    assert_eq!(out.created.len(), 3, "two Observations and the runbook");
    assert_eq!(nodes_with_key(&g, "retry before failover"), 2);
    let first = out.created[0];
    let Some(Node::Concept(c)) = g.node(first) else {
        unreachable!()
    };
    assert_eq!(
        (c.content.as_str(), c.concept_type),
        ("retry before failover", Observation)
    );
    let derives = g
        .edges()
        .filter(|e| e.edge_type == EdgeType::Derives && e.target == first)
        .count();
    assert_eq!(derives, 1);
    let runbook = g.concepts().find(|c| c.content == "runbook").unwrap().id;
    assert!(g
        .edge_between(runbook, first, EdgeType::Hierarchical)
        .is_some());
    g.assert_invariants().unwrap();
    // The next call creates nothing it can find here: both are Observations.
    assert_eq!(asked(&g, i, Logic, "retry before failover"), Is::New);
}

/// Under a repository scope the dry run infers an undeclared `parent_of`
/// end's identity with the call's own planned concepts beside the graph, as
/// the commit does once it has written them. It used to read the graph
/// alone, so these calls passed the ack and failed at every apply.
#[test]
fn a_scoped_end_that_is_a_concept_of_the_same_call_is_seen_by_the_dry_run() {
    fn both<'a>(
        g: &Graph,
        i: NodeId,
        concepts: &[(&'a str, ConceptType)],
        pairs: &'a [(&'a str, &'a str)],
    ) -> (
        Result<CallPlan<'a>, LamboError>,
        Result<DeriveOutcome, LamboError>,
        Graph,
    ) {
        let parent_of = ParentOf::from_pairs(pairs).with_repo_scope(Some("github.com/x/y"));
        let plan = plan_ends(g, concepts, &parent_of);
        let mut copy = g.clone();
        let before = copy.snapshot();
        let written = derive(&mut copy, i, &agent(), concepts, &parent_of, 10);
        if written.is_err() {
            assert_eq!(copy.snapshot(), before, "a refusal writes nothing");
        }
        (plan, written, copy)
    }
    let (g, i) = graph("scoped-planned");
    let scope = Some("github.com/x/y");
    // The end is a concept the call declares, in another spelling: a pair
    // of one concept with itself, refused before the write.
    for (concepts, pair) in [
        (("src/main.rs", Logic), ("src/main.rs", "SRC/main.rs")),
        (
            ("scripts/build", Resource),
            ("scripts/build", " scripts/build"),
        ),
        (
            ("scripts/build", Resource),
            ("scripts/build", "scripts/build:12"),
        ),
    ] {
        let (plan, written, _) = both(&g, i, &[concepts], std::slice::from_ref(&pair));
        let [p, c] = &plan.unwrap().pairs[0];
        assert_eq!(p.end, c.end, "{pair:?}");
        let err = written.unwrap_err().to_string();
        assert!(err.contains("resolves to the same concept"), "{err}");
        let parent_of = ParentOf::from_pairs(std::slice::from_ref(&pair));
        let parent_of = parent_of.with_repo_scope(scope);
        for refused in [
            validate(&g, &[concepts], &parent_of),
            crate::graph::hybrid::validate_graph_inputs_scoped(&g, &parent_of, &[concepts])
                .map(|_| ()),
        ] {
            assert!(
                matches!(&refused, Err(LamboError::Store(e)) if e.is_input_refusal()),
                "{refused:?}"
            );
        }
    }
    // The end joins the planned concept under another parent, and the write
    // agrees: one node, no second one for the end.
    let (plan, written, copy) = both(
        &g,
        i,
        &[("the plan", Entity), ("src/main.rs", Logic)],
        &[("the plan", "SRC/main.rs")],
    );
    let plan = plan.unwrap();
    assert_eq!(plan.pairs[0][1].end, plan.concepts[1].end);
    assert_eq!(plan.new.len(), written.unwrap().created.len());
    assert_eq!(copy.concepts().count(), 2);
    // A planned Observation is not one the inference reads, at either step:
    // the text is a new path.
    let (plan, written, copy) = both(
        &g,
        i,
        &[("the plan", Entity), ("src/main.rs", Observation)],
        &[("the plan", "SRC/main.rs")],
    );
    assert_eq!(plan.unwrap().new.len(), 3);
    assert_eq!(written.unwrap().created.len(), 3);
    assert_eq!(copy.concepts().count(), 3);
    // Both a path and a statement the call creates answer to the end: the
    // refusal cannot offer an id, and says what to do instead.
    let (plan, written, _) = both(
        &g,
        i,
        &[
            ("src/main.rs", Resource),
            ("SRC/main.rs", Logic),
            ("the plan", Entity),
        ],
        &[("the plan", " src/main.rs")],
    );
    for err in [
        plan.map(|_| ()).unwrap_err(),
        written.map(|_| ()).unwrap_err(),
    ] {
        let LamboError::Reference(r) = &err else {
            panic!("{err}")
        };
        assert_eq!(r.field, ReferenceField::ParentOf);
        assert_eq!(r.kind, ReferenceRefusalKind::AmbiguousInCall);
        let msg = err.to_string();
        assert!(
            msg.contains("this call creates at least one of them; add it to concepts"),
            "{msg}"
        );
    }
}

fn act<'a>(
    repo_scope: Option<&'a str>,
    action: &'a str,
    produces: &'a [&'a str],
    depends_on: &'a [&'a str],
) -> Action<'a> {
    Action {
        repo_scope,
        event_time: None,
        action,
        produces,
        modifies: &[],
        depends_on,
    }
}

/// #403: the dry run and the write agree on a label text that matches two
/// concepts. Both refuse it, with the same two concepts, and the label's
/// own spelling and the statement declared as a statement are still each
/// one concept.
#[test]
fn the_dry_run_and_the_write_agree_on_an_ambiguous_label() {
    let (mut g, i) = graph("plan-ambiguous");
    let label = concept(&mut g, i, "schema user", Entity);
    assert_eq!(asked(&g, i, Entity, "user schema"), Is::Matched(label));
    assert_eq!(asked(&g, i, Logic, "user schema"), Is::New);
    let logic = concept(&mut g, i, "user schema", Logic);
    assert_ne!(label, logic);
    for kind in [Entity, Resource] {
        for text in ["user schema", "User schemas", "the schema of a user"] {
            let expected = if text.starts_with("the") {
                Is::Matched(label)
            } else {
                Is::Ambiguous(Some(label), Some(logic))
            };
            assert_eq!(asked(&g, i, kind, text), expected, "{kind:?} {text:?}");
        }
        assert_eq!(asked(&g, i, kind, "schema user"), Is::Matched(label));
    }
    for kind in [Logic, Constraint] {
        assert_eq!(asked(&g, i, kind, "User schemas"), Is::Matched(logic));
        assert_eq!(asked(&g, i, kind, "schema user"), Is::Matched(label));
    }
}

/// #403, the race in the synchronous path: a write that passed the pre-pass
/// while only the label existed is refused by the write itself once the
/// statement is stored, and leaves the graph as it was. `record_action`
/// likewise, for `produces` and for a `depends_on` entry pinned at the ack.
#[test]
fn a_write_accepted_before_the_second_match_is_refused_at_the_commit() {
    use crate::graph::action::{record_action_pinned, validate_pinned, ActionEmbeddings};
    let (mut g, i) = graph("commit-ambiguous");
    let label = concept(&mut g, i, "schema user", Entity);
    let concepts = [("user schema", Entity), ("beside it", Entity)];
    let pairs = [("a doc", "User schemas")];
    let parent_of = ParentOf::from_pairs(&pairs);
    validate(&g, &concepts, &ParentOf::none()).expect("one match at the ack");
    validate(&g, &[], &parent_of).expect("one match at the ack");
    let produces = act(None, "ran the migration", &["user schema"], &[]);
    let depends = act(None, "ran the migration", &[], &["user schema"]);
    assert!(validate_pinned(&g, &produces).unwrap().is_empty());
    let pins = validate_pinned(&g, &depends).unwrap();
    assert_eq!(pins, vec![Some(label)]);

    let logic = concept(&mut g, i, "user schema", Logic);
    let before = g.snapshot();
    let both = Is::Ambiguous(Some(label), Some(logic));
    let err = derive(&mut g, i, &agent(), &concepts, &ParentOf::none(), 10).unwrap_err();
    assert_eq!(refused(&err), both);
    let err = derive(&mut g, i, &agent(), &[], &parent_of, 10).unwrap_err();
    assert_eq!(refused(&err), both);
    let none = ActionEmbeddings::new();
    let err = record_action_pinned(&mut g, i, &agent(), &produces, &none, &[]).unwrap_err();
    assert_eq!(refused(&err), both);
    let err = record_action_pinned(&mut g, i, &agent(), &depends, &none, &pins).unwrap_err();
    let LamboError::Reference(r) = &err else {
        panic!("{err}")
    };
    assert_eq!(r.field, ReferenceField::ActionDependsOn, "{err}");
    match &r.kind {
        ReferenceRefusalKind::Ambiguous { candidates } => {
            let mut ids: Vec<NodeId> = candidates.iter().map(|c| c.node).collect();
            ids.sort_by_key(|id| id.0);
            let mut expected = vec![label, logic];
            expected.sort_by_key(|id| id.0);
            assert_eq!(ids, expected, "{err}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(g.snapshot(), before, "a refusal writes nothing");
}

/// The cases the reference docs list under "Where a match can still move":
/// none of them is refused, and each really moves. An Observation of the
/// text's own call, a legacy synonym row beside a later name, inferred text
/// under a repository scope, and a removed concept.
#[test]
fn the_cases_where_a_match_still_moves_are_not_refused() {
    // An Observation is matched only in the call that created it.
    let (mut g, i) = graph("moves-observation");
    let out = derive(
        &mut g,
        i,
        &agent(),
        &[("user schema", Observation), ("User schemas", Entity)],
        &ParentOf::none(),
        10,
    )
    .unwrap();
    assert_eq!(out.created.len(), 1);
    let observed = out.created[0];
    assert_eq!(out.matched, vec![observed]);
    let label = concept(&mut g, i, "schema user", Entity);
    assert_ne!(label, observed);
    assert_eq!(asked(&g, i, Entity, "User schemas"), Is::Matched(label));

    // A synonym row gives the text another text's key; a name declared
    // later on the text's own words takes it.
    let (mut g, i) = graph("moves-row");
    g.declare_synonym("register_user", "create_user");
    let created = concept(&mut g, i, "create_user", Entity);
    assert_eq!(asked(&g, i, Entity, "register_user"), Is::Matched(created));
    let other = concept(&mut g, i, "accounts are opened by an admin", Logic);
    g.declare_name("register-user", other).unwrap();
    assert_eq!(asked(&g, i, Entity, "register_user"), Is::Matched(other));

    // Under a repository scope, inferred text that is not clearly a path is
    // the unscoped concept until a scoped path of that spelling exists.
    let (mut g, i) = graph("moves-scope");
    let scope = Some("github.com/x/y");
    let unscoped = concept(&mut g, i, "docs/reference", Resource);
    let path = ["docs/reference"];
    let read = record_action(
        &mut g,
        i,
        &agent(),
        &act(scope, "read the docs", &[], &path),
    )
    .unwrap();
    assert!(g
        .edge_between(read.action_node, unscoped, EdgeType::Dependency)
        .is_some());
    let wrote = record_action(
        &mut g,
        i,
        &agent(),
        &act(scope, "wrote the docs", &path, &[]),
    )
    .unwrap();
    assert_eq!(wrote.created.len(), 2, "the action and the scoped path");
    let scoped = wrote.created[1];
    assert_ne!(scoped, unscoped);
    let again = record_action(
        &mut g,
        i,
        &agent(),
        &act(scope, "read the docs again", &[], &path),
    )
    .unwrap();
    assert!(g
        .edge_between(again.action_node, scoped, EdgeType::Dependency)
        .is_some());
    assert!(g
        .edge_between(again.action_node, unscoped, EdgeType::Dependency)
        .is_none());
    // Only an unscoped Resource is passed over: beside a concept of another
    // type the scoped path makes the text ambiguous, so it does not move.
    let (mut g, i) = graph("moves-scope-entity");
    let unscoped = concept(&mut g, i, "docs/reference", Entity);
    let read = act(scope, "read the docs", &[], &path);
    let out = record_action(&mut g, i, &agent(), &read).unwrap();
    assert!(g
        .edge_between(out.action_node, unscoped, EdgeType::Dependency)
        .is_some());
    record_action(
        &mut g,
        i,
        &agent(),
        &act(scope, "wrote the docs", &path, &[]),
    )
    .unwrap();
    let err = record_action(&mut g, i, &agent(), &read).unwrap_err();
    assert!(err.to_string().contains("matches 2 concepts"), "{err}");

    // Removing one of two matches leaves the other.
    let (mut g, i) = graph("moves-removal");
    let label = concept(&mut g, i, "schema user", Entity);
    let logic = concept(&mut g, i, "user schema", Logic);
    assert_eq!(
        asked(&g, i, Entity, "user schema"),
        Is::Ambiguous(Some(label), Some(logic))
    );
    g.remove_node(logic).unwrap();
    assert_eq!(asked(&g, i, Entity, "user schema"), Is::Matched(label));
}

/// The repeat check of a text a durable name took is on the key of the name's
/// target, in any word order (`Statement.repeatsObservation_iff`). A legacy
/// synonym row can give the target a key that an Observation in other words
/// holds too: declaring the target's text as an Observation is then refused
/// as a repeat, and without that Observation it is the target.
#[test]
fn an_observation_with_the_named_targets_key_counts_as_a_repeat_in_any_order() {
    for stored in [false, true] {
        let (mut g, i) = graph("named-repeat-key");
        g.declare_synonym("register_user", "create_user");
        let target = concept(&mut g, i, "register_user", Logic);
        let other = stored.then(|| concept(&mut g, i, "user create", Observation));
        g.declare_name("user-register", target).unwrap();
        let texts = [("register_user", Observation)];
        let out = derive(&mut g, i, &agent(), &texts, &ParentOf::none(), 10);
        match other {
            None => assert_eq!(out.unwrap().matched, vec![target]),
            Some(other) => {
                let key = |id| match g.node(id) {
                    Some(Node::Concept(c)) => c.canonical_key.clone(),
                    _ => unreachable!(),
                };
                assert_eq!(key(other), key(target));
                let err = out.unwrap_err();
                assert!(err.to_string().contains("already exists"), "{err}");
            }
        }
    }
}

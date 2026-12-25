//! #403 on the `Memory` surface: a label text (`Entity`, `Resource`, or text
//! whose type is inferred) that matches both a label in another word order
//! and a statement in its own is refused, whole, at the ack and again at the
//! commit, in both match strategies.
//!
//! Before #403 such a text was the stored label until the statement was
//! written and the statement after that, so a write's edges moved from one
//! concept to the other with no error. The graph-level cases (both id
//! orders, the dry run against the write) are in
//! `graph::canonical::statement_tests` and `graph::derive::statement_tests`.

use super::citations::GatedEmbedder;
use super::statement_order::{
    agent, ambiguous, cite, derive, derive_async, edge, kind_of, memory_with, refusal_kind, rig,
    settle, sorted, stored, wait_entered, with_content, with_key_of, RIGS,
};
use super::*;
use crate::test_util::VectorSearchable;
use crate::types::{Edge, EdgeType, ReferenceField, ReferenceRefusalKind};
use crate::writeq::ReceiptAnswer;
use ConceptType::{Entity, Logic, Observation, Resource};

/// The stored label.
const LABEL: &str = "schema user";
/// The label's words in another order: the stored statement, and the text
/// that is refused as a label.
const TEXT: &str = "user schema";
/// `TEXT` in its word order, in another spelling.
const RESPELLED: &str = "User schemas";

const SCOPES: [Option<&str>; 2] = [None, Some("github.com/x/y")];

/// The two sides of an `AmbiguousText` refusal: `(label, statement)`, each
/// with its id (`None`: the refused call creates it) and type.
type Sides = ((Option<NodeId>, ConceptType), (Option<NodeId>, ConceptType));

fn sides(err: &LamboError) -> Sides {
    match refusal_kind(err, ReferenceField::ConceptText) {
        ReferenceRefusalKind::AmbiguousText { label, statement } => (
            (label.node, label.concept_type),
            (statement.node, statement.concept_type),
        ),
        other => panic!("expected AmbiguousText, got {other:?}"),
    }
}

/// The stored pair as an `AmbiguousText` reports it.
fn both(label: NodeId, statement: NodeId) -> Sides {
    ((Some(label), Entity), (Some(statement), Logic))
}

fn act<'a>(
    repo_scope: Option<&'a str>,
    action: &'a str,
    produces: &'a [&'a str],
    modifies: &'a [&'a str],
    depends_on: &'a [&'a str],
) -> Action<'a> {
    Action {
        repo_scope,
        event_time: None,
        action,
        produces,
        modifies,
        depends_on,
    }
}

/// The issue's four commands. The fourth, the Entity `user schema` citing
/// the second evidence once the Logic `user schema` exists, is refused with
/// both concepts named, and each concept keeps exactly the edges it had.
/// The controls from the issue's acceptance list follow.
#[tokio::test]
async fn the_issues_four_commands_refuse_the_last_and_move_no_edge() {
    for r in RIGS {
        let mem = rig(r, "ambiguous-issue").await;
        let one = |content: &str| {
            let ids = with_content(&mem, content);
            assert_eq!(ids.len(), 1, "{r:?}: {content:?}");
            ids[0]
        };
        // 1. The Entity and the two pieces of evidence.
        derive(
            &mem,
            &[
                (LABEL, Entity),
                ("first evidence", Logic),
                ("second evidence", Logic),
            ],
            &[],
        )
        .await
        .unwrap();
        let (label, first, second) = (one(LABEL), one("first evidence"), one("second evidence"));
        // 2. The Entity in another word order is the stored Entity.
        let out = mem
            .derive_cited_as(
                &agent(),
                &[(TEXT, Entity)],
                &ParentOf::none(),
                &[cite(TEXT, &["first evidence"])],
            )
            .await
            .unwrap();
        assert_eq!(
            (out.created.len(), out.matched.clone(), out.cited),
            (0, vec![label], 1),
            "{r:?}"
        );
        // 3. The Logic in that order is a second concept.
        let logic = stored(&mem, TEXT, Logic).await;
        // 4. The same Entity text again: refused, sync and async.
        let before = mem.graph.read().snapshot();
        let citations = [cite(TEXT, &["second evidence"])];
        let err = mem
            .derive_cited_as(&agent(), &[(TEXT, Entity)], &ParentOf::none(), &citations)
            .await
            .unwrap_err();
        assert_eq!(sides(&err), both(label, logic), "{r:?}");
        let shown = err.to_string();
        for part in [
            &label.0.simple().to_string()[..8],
            &logic.0.simple().to_string()[..8],
            "matches two concepts",
            "write it as \"schema user\"",
            "declare the text as logic",
            "nothing was written",
        ] {
            assert!(shown.contains(part), "{r:?}: {part:?} in {shown}");
        }
        let err = mem
            .derive_cited_async_as(
                &agent(),
                &[(TEXT, Entity)],
                &ParentOf::none(),
                &citations,
                None,
            )
            .await
            .expect_err("refused before a receipt exists");
        assert_eq!(sides(&err), both(label, logic), "{r:?}");
        // No concept, edge, reinforcement or interaction.
        assert_eq!(mem.graph.read().snapshot(), before, "{r:?}");
        assert!(edge(&mem, label, first, EdgeType::Dependency), "{r:?}");
        for (source, target) in [(logic, second), (label, second), (logic, first)] {
            assert!(!edge(&mem, source, target, EdgeType::Dependency), "{r:?}");
        }

        // The label's own spelling is the label, and the statement declared
        // as a statement is the statement.
        let out = mem
            .derive_cited_as(
                &agent(),
                &[(LABEL, Entity)],
                &ParentOf::none(),
                &[cite(LABEL, &["second evidence"])],
            )
            .await
            .unwrap();
        assert_eq!((out.created.len(), out.matched), (0, vec![label]), "{r:?}");
        assert!(edge(&mem, label, second, EdgeType::Dependency), "{r:?}");
        let out = derive(&mem, &[(RESPELLED, Logic)], &[]).await.unwrap();
        assert_eq!((out.created.len(), out.matched), (0, vec![logic]), "{r:?}");

        // A content reference to the same text is still refused as
        // ambiguous, and a full id selects either concept.
        let err = mem
            .derive_cited_as(
                &agent(),
                &[("a ruling that cites", Logic)],
                &ParentOf::none(),
                &[cite("a ruling that cites", &[TEXT])],
            )
            .await
            .unwrap_err();
        assert_eq!(
            ambiguous(&err, ReferenceField::DependsOn),
            sorted(vec![label, logic]),
            "{r:?}"
        );
        for target in [label, logic] {
            let id = target.to_string();
            mem.derive_cited_as(
                &agent(),
                &[("a ruling that cites", Logic)],
                &ParentOf::none(),
                &[cite("a ruling that cites", &[&id])],
            )
            .await
            .unwrap();
            let citing = one("a ruling that cites");
            assert!(edge(&mem, citing, target, EdgeType::Dependency), "{r:?}");
        }
        // The reverse order has one candidate, the label.
        let out = mem
            .derive_cited_as(
                &agent(),
                &[("another ruling that cites", Logic)],
                &ParentOf::none(),
                &[cite("another ruling that cites", &[LABEL])],
            )
            .await
            .unwrap();
        assert!(
            edge(&mem, out.created[0], label, EdgeType::Dependency),
            "{r:?}"
        );
        mem.graph.read().assert_invariants().unwrap();
        mem.close().await.unwrap();
    }
}

/// Whichever of the two was stored first, the label text is refused once
/// both exist, and it is refused again after the writer restarts on SQLite.
/// Until the second arrives the text is the one that is stored.
#[cfg(feature = "store-sqlite")]
#[tokio::test]
async fn both_history_orders_refuse_and_still_do_after_a_restart_on_sqlite() {
    for strategy in [MatchStrategy::Canonical, MatchStrategy::Hybrid] {
        for label_first in [true, false] {
            let what = format!("{strategy:?}, label first: {label_first}");
            let dir = crate::test_util::ScratchDir::new("ambiguous-restart");
            let path = dir.join("memory.db");
            let open = |path: std::path::PathBuf| async move {
                let store = crate::store::SqliteStore::connect(path.to_str().unwrap()).unwrap();
                store.init_schema().await.unwrap();
                Arc::new(store) as Arc<dyn GraphStore>
            };
            let build = |store: Arc<dyn GraphStore>| async move {
                memory_with(
                    store,
                    "ambiguous-restart",
                    strategy,
                    Arc::new(FixtureEmbedder::new()),
                )
                .await
            };
            let mem = build(open(path.clone()).await).await;
            let (label, logic) = if label_first {
                let label = stored(&mem, LABEL, Entity).await;
                let out = derive(&mem, &[(TEXT, Entity)], &[]).await.unwrap();
                assert_eq!(out.matched, vec![label], "{what}");
                (label, stored(&mem, TEXT, Logic).await)
            } else {
                let logic = stored(&mem, TEXT, Logic).await;
                let out = derive(&mem, &[(TEXT, Entity)], &[]).await.unwrap();
                assert_eq!(out.matched, vec![logic], "{what}");
                (stored(&mem, LABEL, Entity).await, logic)
            };
            let before = mem.graph.read().snapshot();
            for kind in [Entity, Resource] {
                let err = derive(&mem, &[(TEXT, kind)], &[]).await.unwrap_err();
                assert_eq!(sides(&err), both(label, logic), "{what}");
            }
            assert_eq!(mem.graph.read().snapshot(), before, "{what}");
            mem.close().await.unwrap();

            let again = build(open(path).await).await;
            again.graph.read().assert_invariants().unwrap();
            let before = again.graph.read().snapshot();
            for kind in [Entity, Resource] {
                let err = derive(&again, &[(RESPELLED, kind)], &[]).await.unwrap_err();
                assert_eq!(sides(&err), both(label, logic), "{what}");
                derive_async(&again, &[(TEXT, kind)], &[])
                    .await
                    .expect_err("refused before a receipt exists");
            }
            assert_eq!(again.graph.read().snapshot(), before, "{what}");
            let out = derive(&again, &[(LABEL, Entity)], &[]).await.unwrap();
            assert_eq!(out.matched, vec![label], "{what}");
            again.close().await.unwrap();
        }
    }
}

/// Every field that takes a label text refuses it, with and without a
/// repository scope: a declared `Entity` or `Resource`, an undeclared
/// `parent_of` end, and `record_action`'s `produces` and `modifies`.
/// An action's `depends_on` is refused as an ambiguous citation, which a
/// full node id resolves. Nothing is written by any of them. The action's
/// own text is a sentence (#385): it is the statement, and never refused
/// as ambiguous.
#[tokio::test]
async fn every_field_that_takes_a_label_text_refuses_it() {
    for r in RIGS {
        for scope in SCOPES {
            let what = format!("{r:?}, scope {scope:?}");
            let mem = rig(r, &format!("ambiguous-fields-{}", scope.is_some())).await;
            let label = stored(&mem, LABEL, Entity).await;
            let logic = stored(&mem, TEXT, Logic).await;
            let before = mem.graph.read().snapshot();

            type Concepts<'a> = &'a [(&'a str, ConceptType)];
            type Pairs<'a> = &'a [(&'a str, &'a str)];
            let derives: [(Concepts, Pairs); 4] = [
                (&[(TEXT, Entity)], &[]),
                (&[(TEXT, Resource)], &[]),
                (&[], &[(TEXT, "a section")]),
                (&[], &[("a doc", RESPELLED)]),
            ];
            for (concepts, pairs) in derives {
                let parent_of = ParentOf::from_pairs(pairs).with_repo_scope(scope);
                let err = mem
                    .derive_as(&agent(), concepts, &parent_of)
                    .await
                    .unwrap_err();
                assert_eq!(sides(&err), both(label, logic), "{what}: {concepts:?}");
                let err = mem
                    .derive_async_as(&agent(), concepts, &parent_of, None)
                    .await
                    .expect_err("refused before a receipt exists");
                assert_eq!(sides(&err), both(label, logic), "{what}: {pairs:?}");
            }

            let actions = [
                act(scope, "ran the migration", &[RESPELLED], &[], &[]),
                act(scope, "ran the migration", &[], &[TEXT], &[]),
            ];
            for action in &actions {
                let err = mem.record_action_as(&agent(), action).unwrap_err();
                assert_eq!(sides(&err), both(label, logic), "{what}: {action:?}");
                let err = mem
                    .record_action_embedded_as(&agent(), action)
                    .await
                    .unwrap_err();
                assert_eq!(sides(&err), both(label, logic), "{what}: {action:?}");
                let err = mem
                    .record_action_async_as(&agent(), action)
                    .await
                    .expect_err("refused before a receipt exists");
                assert_eq!(sides(&err), both(label, logic), "{what}: {action:?}");
            }
            // `depends_on`: the citation's refusal, with both ids.
            let depends = act(scope, "ran the migration", &[], &[], &[TEXT]);
            let err = mem.record_action_as(&agent(), &depends).unwrap_err();
            assert_eq!(
                ambiguous(&err, ReferenceField::ActionDependsOn),
                sorted(vec![label, logic]),
                "{what}"
            );
            assert!(err.to_string().contains("full node id"), "{err}");
            mem.record_action_async_as(&agent(), &depends)
                .await
                .expect_err("refused before a receipt exists");
            assert_eq!(mem.graph.read().snapshot(), before, "{what}");

            // #385: the action's own text is a sentence, so it is the
            // statement in its word order and creates nothing.
            for text in [TEXT, RESPELLED] {
                let out = mem
                    .record_action_as(&agent(), &act(scope, text, &[], &[], &[]))
                    .unwrap();
                assert_eq!((out.action_node, out.created.len()), (logic, 0), "{what}");
            }
            // A full id selects either, and the label's own spelling is the
            // label in every field.
            for target in [label, logic] {
                let id = target.to_string();
                let by_id = [id.as_str()];
                let out = mem
                    .record_action_as(&agent(), &act(scope, "ran the migration", &[], &[], &by_id))
                    .unwrap();
                assert!(
                    edge(&mem, out.action_node, target, EdgeType::Dependency),
                    "{what}"
                );
            }
            let out = mem
                .record_action_as(
                    &agent(),
                    &act(scope, "ran the next migration", &[LABEL], &[], &[]),
                )
                .unwrap();
            assert!(
                edge(&mem, out.action_node, label, EdgeType::Causal),
                "{what}"
            );
            let out = mem
                .derive_as(
                    &agent(),
                    &[],
                    &ParentOf::from_pairs(&[("a doc", LABEL)]).with_repo_scope(scope),
                )
                .await
                .unwrap();
            assert!(out.matched.contains(&label), "{what}");
            assert_eq!(sorted(with_key_of(&mem, TEXT)), sorted(vec![label, logic]));
            mem.graph.read().assert_invariants().unwrap();
            mem.close().await.unwrap();
        }
    }
}

/// Under a repository scope an unscoped `Resource` is dropped before the
/// scoped-or-legacy question is judged, so a statement beside one still
/// decides it; the lookup that follows sees the Resource again and refuses
/// the text, as it does without a scope.
#[tokio::test]
async fn an_unscoped_resource_beside_a_statement_is_refused_under_a_scope_too() {
    for r in RIGS {
        let mem = rig(r, "ambiguous-unscoped-resource").await;
        let label = stored(&mem, LABEL, Resource).await;
        let logic = stored(&mem, TEXT, Logic).await;
        let before = mem.graph.read().snapshot();
        for scope in SCOPES {
            let err = mem
                .record_action_as(&agent(), &act(scope, "ran it", &[], &[], &[TEXT]))
                .unwrap_err();
            assert_eq!(
                ambiguous(&err, ReferenceField::ActionDependsOn),
                sorted(vec![label, logic]),
                "{r:?} {scope:?}"
            );
            let err = mem
                .derive_as(
                    &agent(),
                    &[],
                    &ParentOf::from_pairs(&[("a doc", TEXT)]).with_repo_scope(scope),
                )
                .await
                .unwrap_err();
            assert_eq!(
                sides(&err),
                ((Some(label), Resource), (Some(logic), Logic)),
                "{r:?} {scope:?}"
            );
        }
        assert_eq!(mem.graph.read().snapshot(), before, "{r:?}");
        mem.close().await.unwrap();
    }
}

/// One text under two types in one call is one concept, or the call is
/// refused, whatever the order of the entries and however the two entries
/// are spelled.
#[tokio::test]
async fn one_text_under_two_types_is_one_concept_or_the_call_is_refused() {
    let calls: [[(&str, ConceptType); 2]; 4] = [
        [(TEXT, Entity), (TEXT, Logic)],
        [(TEXT, Logic), (TEXT, Entity)],
        [(RESPELLED, Entity), (TEXT, Logic)],
        [(TEXT, Logic), (RESPELLED, Entity)],
    ];
    for r in RIGS {
        // With nothing stored the two entries are one concept, of the first
        // entry's type.
        for (n, concepts) in calls.iter().enumerate() {
            for asynchronous in [false, true] {
                let mem = rig(r, &format!("ambiguous-one-concept-{n}-{asynchronous}")).await;
                if asynchronous {
                    let answer = derive_async(&mem, concepts, &[]).await.unwrap();
                    assert_eq!(answer.tag(), "applied", "{r:?}: {}", answer.describe());
                } else {
                    let out = derive(&mem, concepts, &[]).await.unwrap();
                    assert_eq!(out.created.len(), 1, "{r:?}: {concepts:?}");
                }
                let nodes = with_key_of(&mem, TEXT);
                assert_eq!(nodes.len(), 1, "{r:?}: {concepts:?}");
                assert_eq!(kind_of(&mem, nodes[0]), concepts[0].1, "{r:?}");
                mem.close().await.unwrap();
            }
        }

        // With the label stored in another order the Entity entry is that
        // label and the Logic entry a new statement: two concepts for one
        // text, so the call is refused.
        let mem = rig(r, "ambiguous-two-types").await;
        let label = stored(&mem, LABEL, Entity).await;
        let before = mem.graph.read().snapshot();
        for (n, concepts) in calls.iter().enumerate() {
            let err = derive(&mem, concepts, &[]).await.unwrap_err();
            if n == 0 {
                // One spelling, the label first: the repeat is another
                // concept than its first entry.
                assert_eq!(
                    refusal_kind(&err, ReferenceField::ConceptText),
                    &ReferenceRefusalKind::TypedTwice {
                        first: Entity,
                        second: Logic
                    },
                    "{r:?}"
                );
                assert!(err.to_string().contains("as entity and as logic"), "{err}");
            } else {
                assert_eq!(
                    sides(&err),
                    ((Some(label), Entity), (None, Logic)),
                    "{r:?}: {concepts:?}"
                );
                assert!(err.to_string().contains("which this call creates"), "{err}");
            }
            derive_async(&mem, concepts, &[])
                .await
                .expect_err("refused before a receipt exists");
            assert_eq!(mem.graph.read().snapshot(), before, "{r:?}: {concepts:?}");
        }
        // An Observation the same call declares is a statement in its word
        // order too.
        for concepts in [
            [(TEXT, Observation), (RESPELLED, Entity)],
            [(RESPELLED, Entity), (TEXT, Observation)],
        ] {
            let err = derive(&mem, &concepts, &[]).await.unwrap_err();
            assert_eq!(
                sides(&err),
                ((Some(label), Entity), (None, Observation)),
                "{r:?}: {concepts:?}"
            );
            assert_eq!(mem.graph.read().snapshot(), before, "{r:?}");
        }
        mem.close().await.unwrap();

        // The mirror: the statement is stored and the call creates the
        // label, before or after the entry that is the statement's text.
        let mem = rig(r, "ambiguous-new-label").await;
        let logic = stored(&mem, TEXT, Logic).await;
        let before = mem.graph.read().snapshot();
        for concepts in [
            [(LABEL, Entity), (RESPELLED, Entity)],
            [(RESPELLED, Entity), (LABEL, Entity)],
        ] {
            let err = derive(&mem, &concepts, &[]).await.unwrap_err();
            assert_eq!(
                sides(&err),
                ((None, Entity), (Some(logic), Logic)),
                "{r:?}: {concepts:?}"
            );
            derive_async(&mem, &concepts, &[])
                .await
                .expect_err("refused before a receipt exists");
        }
        // `record_action`: one of `produces`, `modifies` and `depends_on`
        // creates the label and another names the statement.
        for action in [
            act(None, "ran the migration", &[TEXT], &[], &[LABEL]),
            act(None, "ran the migration", &[LABEL], &[TEXT], &[]),
        ] {
            let err = mem.record_action_as(&agent(), &action).unwrap_err();
            let ((created, _), statement) = sides(&err);
            assert_eq!(
                (created, statement),
                (None, (Some(logic), Logic)),
                "{r:?}: {action:?}"
            );
            mem.record_action_async_as(&agent(), &action)
                .await
                .expect_err("refused before a receipt exists");
        }
        // A `depends_on` entry that is the statement's text, beside the label
        // the action itself creates, keeps its own field: it can be an id.
        for action in [
            act(None, "ran the migration", &[LABEL], &[], &[TEXT]),
            act(None, "ran the migration", &[], &[], &[TEXT, LABEL]),
        ] {
            let err = mem.record_action_as(&agent(), &action).unwrap_err();
            match refusal_kind(&err, ReferenceField::ActionDependsOn) {
                ReferenceRefusalKind::AmbiguousText { label, statement } => assert_eq!(
                    (label.node, statement.node, statement.concept_type),
                    (None, Some(logic), Logic),
                    "{r:?}: {action:?}"
                ),
                other => panic!("{r:?}: {action:?}: {other:?}"),
            }
            mem.record_action_async_as(&agent(), &action)
                .await
                .expect_err("refused before a receipt exists");
        }
        assert_eq!(mem.graph.read().snapshot(), before, "{r:?}");
        // Alone, each of them is accepted.
        let out = derive(&mem, &[(RESPELLED, Entity)], &[]).await.unwrap();
        assert_eq!(out.matched, vec![logic], "{r:?}");
        mem.close().await.unwrap();

        // A repository path declared `resource` and again as a statement:
        // the first is the scoped path and the second is not.
        let mem = rig(r, "ambiguous-scoped-twice").await;
        let before = mem.graph.read().snapshot();
        for concepts in [
            [("src/main.rs", Resource), ("src/main.rs", Logic)],
            [("src/main.rs", Logic), ("src/main.rs", Resource)],
        ] {
            let scoped = ParentOf::none().with_repo_scope(Some("github.com/x/y"));
            let err = mem
                .derive_as(&agent(), &concepts, &scoped)
                .await
                .unwrap_err();
            assert_eq!(
                refusal_kind(&err, ReferenceField::ConceptText),
                &ReferenceRefusalKind::TypedTwice {
                    first: concepts[0].1,
                    second: concepts[1].1
                },
                "{r:?}"
            );
            mem.derive_async_as(&agent(), &concepts, &scoped, None)
                .await
                .expect_err("refused before a receipt exists");
            assert_eq!(mem.graph.read().snapshot(), before, "{r:?}");
        }
        mem.close().await.unwrap();
    }
}

/// Every way out a refusal gives does what it says: the label's spelling
/// reaches the label, the statement's durable name the statement, and in
/// `depends_on` the full id printed there cites the statement. A field that
/// takes no id is not offered one (it would be stored as a new concept). A
/// label that is not printed as it is stored (cut or escaped) is not offered
/// as the text to write, and one that is a path is offered for a call
/// without a scope only: both would be new concepts.
#[tokio::test]
async fn every_way_out_the_refusal_gives_works() {
    for r in RIGS {
        let mem = rig(r, "ambiguous-ways-out").await;
        let label = stored(&mem, LABEL, Entity).await;
        let logic = stored(&mem, TEXT, Logic).await;
        assert!(mem.declare_name("table-layout-ruling", logic).unwrap());

        let produces = |text: &'static [&'static str]| act(None, "ran it", text, &[], &[]);
        let err = mem
            .record_action_as(&agent(), &produces(&[TEXT]))
            .unwrap_err()
            .to_string();
        assert!(err.contains("write it as \"schema user\""), "{err}");
        assert!(err.contains("use its durable name"), "{err}");
        assert!(!err.contains("full node id"), "{err}");
        for (text, target) in [(&[LABEL], label), (&["table-layout-ruling"], logic)]
            as [(&'static [&'static str], NodeId); 2]
        {
            let out = mem.record_action_as(&agent(), &produces(text)).unwrap();
            assert!(
                edge(&mem, out.action_node, target, EdgeType::Causal),
                "{r:?}: {text:?}"
            );
        }
        mem.close().await.unwrap();

        // `depends_on` while the action creates the label: the statement's
        // full id is in the message, and cites it.
        let mem = rig(r, "ambiguous-ways-out-cited").await;
        let logic = stored(&mem, TEXT, Logic).await;
        let err = mem
            .record_action_as(&agent(), &act(None, "ran it", &[LABEL], &[], &[TEXT]))
            .unwrap_err()
            .to_string();
        let id = logic.0.to_string();
        assert!(
            err.contains("depends_on \"user schema\" on \"ran it\"")
                && err.contains(&format!("cite it by its full node id, {id}")),
            "{err}"
        );
        let out = mem
            .record_action_as(&agent(), &act(None, "ran it", &[LABEL], &[], &[&id]))
            .unwrap();
        assert!(
            edge(&mem, out.action_node, logic, EdgeType::Dependency),
            "{r:?}"
        );
        mem.close().await.unwrap();

        // A label longer than a refusal prints.
        let words = "moved the lease store for every tenant in the eu region from the old graph \
                     cluster to the new one";
        let reordered = "every tenant in the eu region moved the lease store from the old graph \
                         cluster to the new one for";
        let mem = rig(r, "ambiguous-ways-out-long").await;
        let label = stored(&mem, words, Entity).await;
        stored(&mem, reordered, Logic).await;
        let err = mem
            .record_action_as(&agent(), &act(None, "ran it", &[reordered], &[], &[]))
            .unwrap_err()
            .to_string();
        let short = &label.0.simple().to_string()[..8];
        assert!(!err.contains("write it as \""), "{err}");
        assert!(
            err.contains(&format!("write it exactly as concept {short} is written")),
            "{err}"
        );
        mem.close().await.unwrap();
        // One whose text is printed escaped.
        let mem = rig(r, "ambiguous-ways-out-escaped").await;
        stored(&mem, "schema\nuser", Entity).await;
        stored(&mem, TEXT, Logic).await;
        let err = mem
            .record_action_as(&agent(), &produces(&[TEXT]))
            .unwrap_err()
            .to_string();
        assert!(!err.contains("write it as \""), "{err}");
        assert!(err.contains("write it exactly as concept"), "{err}");
        mem.close().await.unwrap();
        // A path is this label only in a call without a scope.
        let mem = rig(r, "ambiguous-ways-out-path").await;
        let label = stored(&mem, "src/store-lease.rs", Resource).await;
        stored(&mem, "lease.rs in src/store", Logic).await;
        let err = mem
            .record_action_as(
                &agent(),
                &act(SCOPES[1], "edited it", &[], &["lease.rs in src/store"], &[]),
            )
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("write it as \"src/store-lease.rs\" in a call without repo_scope"),
            "{err}"
        );
        let edit = act(None, "edited it", &[], &["src/store-lease.rs"], &[]);
        let out = mem.record_action_as(&agent(), &edit).unwrap();
        assert!(
            edge(&mem, out.action_node, label, EdgeType::Causal),
            "{r:?}"
        );
        mem.close().await.unwrap();
        // The same label, created by the refused call: it has no id to show.
        let mem = rig(r, "ambiguous-ways-out-long-new").await;
        stored(&mem, reordered, Logic).await;
        let err = mem
            .record_action_as(&agent(), &act(None, "ran it", &[words], &[reordered], &[]))
            .unwrap_err()
            .to_string();
        assert!(!err.contains("write it as \""), "{err}");
        assert!(
            err.contains("write it exactly as this call's entry for that label"),
            "{err}"
        );
        mem.close().await.unwrap();
    }
}

/// A full node id in `depends_on` cites its concept even when its text would
/// be ambiguous: the id is never judged as text, at the ack or the commit,
/// with or without a scope.
#[tokio::test]
async fn a_full_id_whose_text_matches_two_concepts_still_cites_its_node() {
    for r in RIGS {
        let mem = rig(r, "ambiguous-id-text").await;
        let evidence = stored(&mem, "evidence", Logic).await;
        let id = evidence.to_string();
        let mut parts: Vec<&str> = id.split('-').collect();
        parts.reverse();
        stored(&mem, &parts.join(" "), Entity).await;
        stored(&mem, &id, Logic).await;
        let by_id = [id.as_str()];
        for scope in SCOPES {
            let cites = act(scope, "cites it", &[], &[], &by_id);
            let out = mem.record_action_as(&agent(), &cites).unwrap();
            assert!(
                edge(&mem, out.action_node, evidence, EdgeType::Dependency),
                "{r:?}: {scope:?}"
            );
            mem.record_action_async_as(&agent(), &cites)
                .await
                .unwrap_or_else(|e| panic!("{r:?}: {scope:?}: {e}"));
        }
        mem.close().await.unwrap();
    }
}

/// A label written before MCP and the CLI refused invisible characters: they
/// refuse its spelling, so the refusal does not offer it.
#[tokio::test]
async fn a_label_that_holds_an_invisible_character_is_not_offered_by_its_spelling() {
    for r in RIGS {
        let mem = rig(r, "ambiguous-invisible").await;
        let label = stored(&mem, "schema\u{202E} user", Entity).await;
        let logic = stored(&mem, TEXT, Logic).await;
        let err = derive(&mem, &[(TEXT, Entity)], &[]).await.unwrap_err();
        assert_eq!(sides(&err), both(label, logic), "{r:?}");
        let err = err.to_string();
        assert!(!err.contains("write it"), "{err}");
        assert!(
            err.contains("to mean the label, use its durable name if it has one;"),
            "{err}"
        );
        mem.close().await.unwrap();
    }
}

/// A legacy synonym row on the label's own text gives it another key, so its
/// spelling is not offered: written, it would be a new concept.
#[tokio::test]
async fn a_label_whose_spelling_a_synonym_row_redirects_is_not_offered_by_it() {
    for r in RIGS {
        let mem = rig(r, "ambiguous-row-spelling").await;
        let label = stored(&mem, LABEL, Entity).await;
        let logic = stored(&mem, TEXT, Logic).await;
        mem.graph.write().declare_synonym(LABEL, "another label");
        let err = derive(&mem, &[(TEXT, Entity)], &[]).await.unwrap_err();
        assert_eq!(sides(&err), both(label, logic), "{r:?}");
        let err = err.to_string();
        assert!(!err.contains("write it as"), "{err}");
        assert!(
            err.contains("to mean the label, use its durable name if it has one;"),
            "{err}"
        );
        let out = derive(&mem, &[(LABEL, Entity)], &[]).await.unwrap();
        assert_eq!(
            out.matched,
            vec![],
            "{r:?}: the spelling is another concept"
        );
        assert!(mem.declare_name("table-layout", label).unwrap());
        let out = derive(&mem, &[("table-layout", Entity)], &[])
            .await
            .unwrap();
        assert_eq!(out.matched, vec![label], "{r:?}");
        mem.close().await.unwrap();
    }
}

/// The edges that touch `node`, for a before-and-after comparison.
fn edges_of(mem: &Memory, node: NodeId) -> Vec<Edge> {
    let mut edges: Vec<Edge> = mem
        .graph
        .read()
        .snapshot()
        .edges
        .into_iter()
        .filter(|e| e.source == node || e.target == node)
        .collect();
    edges.sort_by_key(|e| e.id.0);
    edges
}

/// The race between the ack and the commit: a label text accepted while
/// only the label existed is applied after the statement has been written.
/// It settles `failed` with the ambiguity refusal, writes nothing, and the
/// write queued behind it still applies; in the session, and at a replay
/// after a restart.
#[tokio::test]
async fn a_queued_label_that_becomes_ambiguous_settles_failed_and_blocks_nothing() {
    type Call = (
        &'static [(&'static str, ConceptType)],
        &'static [&'static str],
    );
    // In ack order: the statement, the label text citing evidence beside a
    // new concept, and a later write.
    const CALLS: [Call; 3] = [
        (&[(TEXT, Logic)], &[]),
        (
            &[(RESPELLED, Entity), ("beside the refused text", Entity)],
            &["first evidence"],
        ),
        (&[("a later fact", Entity)], &[]),
    ];
    async fn ack(mem: &Memory) -> Vec<crate::writeq::ReceiptId> {
        let mut receipts = Vec::new();
        for (concepts, depends_on) in CALLS {
            let citations: Vec<_> = (!depends_on.is_empty())
                .then(|| cite(concepts[0].0, depends_on))
                .into_iter()
                .collect();
            let s = mem
                .derive_cited_async_as(&agent(), concepts, &ParentOf::none(), &citations, None)
                .await
                .expect("accepted: the statement is not stored yet");
            receipts.push(s.receipt);
        }
        receipts
    }
    fn check(mem: &Memory, answers: &[ReceiptAnswer], label: NodeId, label_edges: &[Edge]) {
        let shown = answers[1].describe();
        assert!(shown.contains("matches two concepts"), "{shown}");
        assert!(shown.contains("nothing was written"), "{shown}");
        assert!(with_content(mem, "beside the refused text").is_empty());
        assert_eq!(with_content(mem, "a later fact").len(), 1);
        let logic = with_content(mem, TEXT);
        assert_eq!(logic.len(), 1, "the statement applied");
        let evidence = with_content(mem, "first evidence")[0];
        for source in [label, logic[0]] {
            assert!(!edge(mem, source, evidence, EdgeType::Dependency));
        }
        // No edge on the label was added or reinforced.
        assert_eq!(edges_of(mem, label), label_edges);
        mem.graph.read().assert_invariants().unwrap();
    }

    // In one session.
    let (tx, rx) = tokio::sync::watch::channel(false);
    let entered = Arc::new(AtomicUsize::new(0));
    let mem = memory_with(
        Arc::new(VectorSearchable(Arc::new(MemoryStore::new()))),
        "ambiguous-commit",
        MatchStrategy::Hybrid,
        Arc::new(GatedEmbedder {
            inner: FixtureEmbedder::new(),
            hold: rx,
            entered: entered.clone(),
        }),
    )
    .await;
    let label = stored(&mem, LABEL, Entity).await;
    stored(&mem, "first evidence", Logic).await;
    let label_edges = edges_of(&mem, label);
    let interactions = mem.graph.read().snapshot().interactions.len();
    tx.send(true).unwrap();
    let receipts = ack(&mem).await;
    wait_entered(&entered).await;
    tx.send(false).unwrap();
    let mut answers = Vec::new();
    for receipt in receipts {
        answers.push(settle(&mem, receipt).await);
    }
    let tags: Vec<&str> = answers.iter().map(ReceiptAnswer::tag).collect();
    assert_eq!(tags, ["applied", "failed", "applied"]);
    check(&mem, &answers, label, &label_edges);
    // One interaction per ack, the failed write's included: an asynchronous
    // write opens its interaction when it is accepted, as before #403, so a
    // write that fails at the commit leaves that interaction and nothing
    // else. A write refused at the ack opens none (the cases above).
    let after = mem.graph.read().snapshot();
    assert_eq!(after.interactions.len(), interactions + 3);
    let failed = after
        .interactions
        .iter()
        .find(|i| {
            i.prompt_text
                .as_deref()
                .is_some_and(|p| p.contains("beside the refused text"))
        })
        .expect("the failed write's interaction");
    assert!(
        !after
            .edges
            .iter()
            .any(|e| e.source == failed.id && e.edge_type == EdgeType::Derives),
        "the failed write derived nothing"
    );
    mem.close().await.unwrap();

    // At a replay: the three are acked, the writer closes before any is
    // applied, and the next writer applies them in order.
    let inner = Arc::new(MemoryStore::new());
    let session = "ambiguous-replay";
    let mem0 = memory_with(
        Arc::new(VectorSearchable(inner.clone())),
        session,
        MatchStrategy::Hybrid,
        Arc::new(FixtureEmbedder::new()),
    )
    .await;
    let label = stored(&mem0, LABEL, Entity).await;
    stored(&mem0, "first evidence", Logic).await;
    let label_edges = edges_of(&mem0, label);
    mem0.close().await.unwrap();
    let (tx, rx) = tokio::sync::watch::channel(true);
    let entered = Arc::new(AtomicUsize::new(0));
    let mem1 = memory_with(
        Arc::new(VectorSearchable(inner.clone())),
        session,
        MatchStrategy::Hybrid,
        Arc::new(GatedEmbedder {
            inner: FixtureEmbedder::new(),
            hold: rx,
            entered: entered.clone(),
        }),
    )
    .await;
    let receipts = ack(&mem1).await;
    wait_entered(&entered).await;
    mem1.close().await.unwrap();
    assert_eq!(mem1.pipeline().counters().deferred(), 3);
    drop(tx);
    let mem2 = memory_with(
        Arc::new(VectorSearchable(inner.clone())),
        session,
        MatchStrategy::Hybrid,
        Arc::new(FixtureEmbedder::new()),
    )
    .await;
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let answers = loop {
        let answers: Vec<ReceiptAnswer> = receipts
            .iter()
            .map(|r| mem2.pipeline().lookup(&agent(), *r))
            .collect();
        if answers
            .iter()
            .all(|a| a.tag() != "pending_replay" && a.tag() != "pending")
        {
            break answers;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the replay must settle every intent, not stop"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    let tags: Vec<&str> = answers.iter().map(ReceiptAnswer::tag).collect();
    assert_eq!(
        tags,
        ["applied_after_restart", "failed", "applied_after_restart"]
    );
    check(&mem2, &answers, label, &label_edges);
    mem2.close().await.unwrap();
}

/// The same race on a queued `record_action`: accepted while only the label
/// existed, applied after the statement, it settles `failed` and creates
/// neither the action nor an edge.
#[tokio::test]
async fn a_queued_action_that_becomes_ambiguous_settles_failed() {
    for field in ["produces", "depends_on"] {
        let (tx, rx) = tokio::sync::watch::channel(false);
        let entered = Arc::new(AtomicUsize::new(0));
        let mem = memory_with(
            Arc::new(VectorSearchable(Arc::new(MemoryStore::new()))),
            &format!("ambiguous-action-{field}"),
            MatchStrategy::Hybrid,
            Arc::new(GatedEmbedder {
                inner: FixtureEmbedder::new(),
                hold: rx,
                entered: entered.clone(),
            }),
        )
        .await;
        let label = stored(&mem, LABEL, Entity).await;
        let label_edges = edges_of(&mem, label);
        tx.send(true).unwrap();
        let statement = mem
            .derive_async_as(&agent(), &[(TEXT, Logic)], &ParentOf::none(), None)
            .await
            .expect("ack");
        let texts = [RESPELLED];
        let action = if field == "produces" {
            act(None, "ran the migration", &texts, &[], &[])
        } else {
            act(None, "ran the migration", &[], &[], &texts)
        };
        let queued = mem
            .record_action_async_as(&agent(), &action)
            .await
            .expect("accepted: the statement is not stored yet");
        wait_entered(&entered).await;
        tx.send(false).unwrap();
        let answer = settle(&mem, statement.receipt).await;
        assert_eq!(answer.tag(), "applied", "{field}: {}", answer.describe());
        let answer = settle(&mem, queued.receipt).await;
        assert_eq!(answer.tag(), "failed", "{field}: {}", answer.describe());
        assert!(
            answer.describe().contains("nothing was written"),
            "{field}: {}",
            answer.describe()
        );
        assert!(
            with_content(&mem, "ran the migration").is_empty(),
            "{field}"
        );
        assert_eq!(edges_of(&mem, label), label_edges, "{field}");
        mem.graph.read().assert_invariants().unwrap();
        mem.close().await.unwrap();
    }
}

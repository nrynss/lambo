//! #385 on the `Memory` surface: the `action` text of a `record_action` is
//! a sentence. Two actions whose texts differ only in direction are two
//! concepts, each with its own edges; `produces`, `modifies` and
//! `depends_on` texts stay labels. Every case runs on the three rigs of
//! `statement_order`, on the synchronous call and, where it says so, on the
//! asynchronous ack and its commit.

use super::citations::GatedEmbedder;
use super::statement_order::{
    agent, ambiguous, cite, derive, edge, kind_of, memory_with, refusal_kind, rig, settle, sorted,
    stored, wait_entered, with_content, RIGS,
};
use super::*;
use crate::graph::canonical::{canonical_key, ordered_stems};
use crate::graph::resource::{is_path_like, is_scoped_key, scoped_resource_key};
use crate::graph::stored_key::action_key;
use crate::recall::format;
use crate::test_util::VectorSearchable;
use crate::types::{EdgeType, Node, ReferenceField, ReferenceRefusalKind};
use ConceptType::{Entity, Logic, Resource};

const THERE: &str = "moved lease from store to graph";
const BACK: &str = "moved lease from graph to store";
/// `THERE` again, in its word order, in other case and with other stopwords.
const RESTATED: &str = "Moved the lease from store to graph";
const SCOPE: Option<&str> = Some("github.com/x/y");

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

/// The stored `canonical_key` of a concept.
fn key_of(mem: &Memory, id: NodeId) -> String {
    match mem.graph.read().node(id) {
        Some(Node::Concept(c)) => c.canonical_key.clone(),
        _ => panic!("{id:?} is not a concept"),
    }
}

/// The key a new action with this text is stored under.
fn action_key_of(text: &str) -> String {
    action_key(&canonical_key(text, |_| None), &ordered_stems(text))
}

#[test]
fn the_fixture_texts_share_a_key_and_differ_in_order_as_named() {
    let key = |t| canonical_key(t, |_| None);
    assert_eq!(key(THERE), key(BACK));
    assert_ne!(ordered_stems(THERE), ordered_stems(BACK));
    assert_eq!(key(THERE), key(RESTATED));
    assert_eq!(ordered_stems(THERE), ordered_stems(RESTATED));
}

/// The issue's two commands: two actions, each a `Resource` under its own
/// action key, each with the edges its own call wrote and none of the
/// other's. A recall for either text returns that action. The first text
/// again, in other case and with other stopwords, is the first action and
/// creates nothing but its new label.
#[tokio::test]
async fn the_issues_two_commands_are_two_actions_and_recall_finds_each() {
    for r in RIGS {
        let mem = rig(r, "action-issue-385").await;
        let first = mem
            .record_action_as(
                &agent(),
                &act(None, THERE, &["lease in graph"], &[], &["a graph store"]),
            )
            .unwrap();
        let second = mem
            .record_action_embedded_as(
                &agent(),
                &act(None, BACK, &["lease in store"], &[], &["a plain store"]),
            )
            .await
            .unwrap();
        assert_ne!(first.action_node, second.action_node, "{r:?}");
        for (out, text) in [(&first, THERE), (&second, BACK)] {
            assert!(out.created.contains(&out.action_node), "{r:?}: new");
            assert_eq!(kind_of(&mem, out.action_node), Resource, "{r:?}");
            assert_eq!(key_of(&mem, out.action_node), action_key_of(text), "{r:?}");
            assert_eq!(with_content(&mem, text), vec![out.action_node], "{r:?}");
        }
        let node = |text| with_content(&mem, text)[0];
        for (action, produced, cited, not_produced, not_cited) in [
            (
                first.action_node,
                node("lease in graph"),
                node("a graph store"),
                node("lease in store"),
                node("a plain store"),
            ),
            (
                second.action_node,
                node("lease in store"),
                node("a plain store"),
                node("lease in graph"),
                node("a graph store"),
            ),
        ] {
            assert!(edge(&mem, action, produced, EdgeType::Causal), "{r:?}");
            assert!(edge(&mem, action, cited, EdgeType::Dependency), "{r:?}");
            assert!(!edge(&mem, action, not_produced, EdgeType::Causal), "{r:?}");
            assert!(
                !edge(&mem, action, not_cited, EdgeType::Dependency),
                "{r:?}"
            );
        }
        for (text, action) in [(THERE, first.action_node), (BACK, second.action_node)] {
            let hits = mem.recall(query(text)).await.unwrap().hits;
            let hit = hits
                .iter()
                .find(|h| h.node_id == action)
                .unwrap_or_else(|| panic!("{r:?}: recall of {text:?} misses it: {hits:?}"));
            assert_eq!(hit.content, text, "{r:?}");
        }

        // The same action again: nothing new but the label, and the edge
        // lands on the first action.
        let again = mem
            .record_action_as(&agent(), &act(None, RESTATED, &["a moved lease"], &[], &[]))
            .unwrap();
        assert_eq!(again.action_node, first.action_node, "{r:?}");
        assert_eq!(again.created, with_content(&mem, "a moved lease"), "{r:?}");
        assert!(with_content(&mem, RESTATED).is_empty(), "{r:?}");
        mem.graph.read().assert_invariants().unwrap();
        mem.close().await.unwrap();
    }
}

/// The asynchronous path agrees with the synchronous one in both match
/// strategies: each ack is accepted, each commit applies, and the two
/// actions are two concepts under the keys the synchronous call gives.
#[tokio::test]
async fn the_ack_and_the_commit_agree_on_two_reversed_actions() {
    for r in RIGS {
        let mem = rig(r, "action-async").await;
        let mut nodes = Vec::new();
        for (text, produced) in [(THERE, "lease in graph"), (BACK, "lease in store")] {
            let produces = [produced];
            let submitted = mem
                .record_action_async_as(&agent(), &act(None, text, &produces, &[], &[]))
                .await
                .expect("ack");
            let answer = settle(&mem, submitted.receipt).await;
            assert_eq!(answer.tag(), "applied", "{r:?}: {text}");
            let action = with_content(&mem, text);
            assert_eq!(action.len(), 1, "{r:?}: {text}");
            assert_eq!(key_of(&mem, action[0]), action_key_of(text), "{r:?}");
            let made = with_content(&mem, produced)[0];
            assert!(edge(&mem, action[0], made, EdgeType::Causal), "{r:?}");
            nodes.push(action[0]);
        }
        assert_ne!(nodes[0], nodes[1], "{r:?}");
        // The restatement queued behind them is the first action.
        let submitted = mem
            .record_action_async_as(&agent(), &act(None, RESTATED, &[], &[], &[]))
            .await
            .expect("ack");
        let answer = settle(&mem, submitted.receipt).await;
        assert_eq!(answer.tag(), "applied", "{r:?}");
        assert!(with_content(&mem, RESTATED).is_empty(), "{r:?}");
        mem.graph.read().assert_invariants().unwrap();
        mem.close().await.unwrap();
    }
}

/// An action stored before #385 is a `Resource` under its plain canonical
/// key, a label. The same text in the same word order is still that
/// action, so an upgrade duplicates nothing; its reverse is a new action.
/// The old row keeps its key. Citing the new action by its text then finds
/// both, because the old one is a label and answers in any order (Lean
/// `old_action_rows`); the old action's text finds the old one alone.
#[tokio::test]
async fn an_action_stored_before_the_change_is_matched_in_its_own_order_only() {
    for r in RIGS {
        let mem = rig(r, "action-old-row").await;
        // What a build before #385 stored for the action `THERE`.
        let old = stored(&mem, THERE, Resource).await;
        let plain = canonical_key(THERE, |_| None);
        assert_eq!(key_of(&mem, old), plain, "{r:?}");

        for text in [THERE, RESTATED] {
            let out = mem
                .record_action_as(&agent(), &act(None, text, &[], &[], &[]))
                .unwrap();
            assert_eq!(
                (out.action_node, out.created.len()),
                (old, 0),
                "{r:?}: {text}"
            );
        }
        let new = mem
            .record_action_as(&agent(), &act(None, BACK, &["lease in store"], &[], &[]))
            .unwrap();
        assert_ne!(new.action_node, old, "{r:?}: the reverse is a new action");
        assert_eq!(key_of(&mem, new.action_node), action_key_of(BACK), "{r:?}");
        assert_eq!(key_of(&mem, old), plain, "{r:?}: nothing past is rewritten");
        let made = with_content(&mem, "lease in store")[0];
        assert!(!edge(&mem, old, made, EdgeType::Causal), "{r:?}");
        mem.graph.read().assert_invariants().unwrap();

        // A text citation of the old action finds it; one of the new action
        // finds both, and a full id selects either.
        let out = mem
            .record_action_as(&agent(), &act(None, "checked it", &[], &[], &[THERE]))
            .unwrap();
        assert!(
            edge(&mem, out.action_node, old, EdgeType::Dependency),
            "{r:?}"
        );
        let err = mem
            .record_action_as(&agent(), &act(None, "checked it twice", &[], &[], &[BACK]))
            .unwrap_err();
        assert_eq!(
            ambiguous(&err, ReferenceField::ActionDependsOn),
            sorted(vec![old, new.action_node]),
            "{r:?}"
        );
        let id = new.action_node.0.to_string();
        let out = mem
            .record_action_as(&agent(), &act(None, "checked it twice", &[], &[], &[&id]))
            .unwrap();
        assert!(
            edge(&mem, out.action_node, new.action_node, EdgeType::Dependency),
            "{r:?}"
        );
        mem.close().await.unwrap();
    }
}

/// `produces`, `modifies` and `depends_on` texts are still labels: the same
/// words in another order are one concept, in every one of the three.
#[tokio::test]
async fn produces_modifies_and_depends_on_texts_still_match_in_any_order() {
    for r in RIGS {
        let mem = rig(r, "action-labels").await;
        let first = mem
            .record_action_as(
                &agent(),
                &act(
                    None,
                    "ran the first pass",
                    &["lease moved from store to graph"],
                    &["index rebuilt after the move"],
                    &["the store depends on the embedder"],
                ),
            )
            .unwrap();
        assert_eq!(first.created.len(), 4, "{r:?}");
        let second = mem
            .record_action_as(
                &agent(),
                &act(
                    None,
                    "ran the second pass",
                    &["lease moved from graph to store"],
                    &["move rebuilt after the index"],
                    &["the embedder depends on the store"],
                ),
            )
            .unwrap();
        assert_eq!(second.created, vec![second.action_node], "{r:?}");
        for (text, edge_type) in [
            ("lease moved from store to graph", EdgeType::Causal),
            ("index rebuilt after the move", EdgeType::Causal),
            ("the store depends on the embedder", EdgeType::Dependency),
        ] {
            let node = with_content(&mem, text)[0];
            assert!(
                edge(&mem, second.action_node, node, edge_type),
                "{r:?}: {text}"
            );
            assert_eq!(
                key_of(&mem, node),
                canonical_key(text, |_| None),
                "{r:?}: a label has a plain key"
            );
        }
        mem.close().await.unwrap();
    }
}

/// The path cases (#385 (b)). Under a `repo_scope` a path with no
/// whitespace is the repository's path, a label under its scoped key.
/// Without one it is an action. Either way a `modifies` entry with that path
/// is the same concept. A text that is a path under a scope and holds
/// whitespace is an action: the `:443` text and the `:80` text, one Resource
/// until #385, are two. One stored under the scoped key before #385 is still
/// matched by its own text while no other concept is that text, so an upgrade
/// duplicates nothing.
#[tokio::test]
async fn a_path_action_keeps_its_key_and_a_path_sentence_is_an_action() {
    const LISTENS: &str = "/etc/app.conf now listens on 0.0.0.0:443";
    const LISTENED: &str = "/etc/app.conf now listens on 0.0.0.0:80";
    assert!(is_path_like(LISTENS));
    assert_eq!(
        scoped_resource_key(LISTENS, SCOPE),
        scoped_resource_key(LISTENED, SCOPE),
        "the scoped key drops the line reference"
    );
    for r in RIGS {
        let mem = rig(r, "action-paths").await;
        // A path, with and without a scope.
        let scoped = mem
            .record_action_as(&agent(), &act(SCOPE, "src/main.rs", &[], &[], &[]))
            .unwrap()
            .action_node;
        assert!(is_scoped_key(&key_of(&mem, scoped)), "{r:?}");
        let plain = mem
            .record_action_as(&agent(), &act(None, "src/main.rs", &[], &[], &[]))
            .unwrap()
            .action_node;
        assert_ne!(plain, scoped, "{r:?}");
        assert_eq!(key_of(&mem, plain), action_key_of("src/main.rs"), "{r:?}");
        for (scope, node) in [(SCOPE, scoped), (None, plain)] {
            let again = mem
                .record_action_as(&agent(), &act(scope, "src/main.rs", &[], &[], &[]))
                .unwrap();
            assert_eq!((again.action_node, again.created.len()), (node, 0), "{r:?}");
            let out = mem
                .record_action_as(
                    &agent(),
                    &act(scope, "edited a file", &[], &["src/main.rs"], &[]),
                )
                .unwrap();
            assert!(edge(&mem, out.action_node, node, EdgeType::Causal), "{r:?}");
        }

        // A sentence that is a path under the scope: two actions.
        let a = mem
            .record_action_as(&agent(), &act(SCOPE, LISTENS, &[], &[], &[]))
            .unwrap()
            .action_node;
        let b = mem
            .record_action_as(&agent(), &act(SCOPE, LISTENED, &[], &[], &[]))
            .unwrap()
            .action_node;
        assert_ne!(a, b, "{r:?}");
        assert_eq!(key_of(&mem, a), action_key_of(LISTENS), "{r:?}");
        assert_eq!(key_of(&mem, b), action_key_of(LISTENED), "{r:?}");
        let again = mem
            .record_action_as(&agent(), &act(SCOPE, LISTENS, &[], &[], &[]))
            .unwrap();
        assert_eq!((again.action_node, again.created.len()), (a, 0), "{r:?}");
        mem.graph.read().assert_invariants().unwrap();
        mem.close().await.unwrap();

        // The row a build before #385 stored for `LISTENS` under the scope.
        let mem = rig(r, "action-paths-upgrade").await;
        let out = mem
            .derive_as(
                &agent(),
                &[(LISTENS, Resource)],
                &ParentOf::none().with_repo_scope(SCOPE),
            )
            .await
            .unwrap();
        let old = out.created[0];
        assert!(is_scoped_key(&key_of(&mem, old)), "{r:?}");
        let same = mem
            .record_action_as(&agent(), &act(SCOPE, LISTENS, &[], &[], &[]))
            .unwrap();
        assert_eq!((same.action_node, same.created.len()), (old, 0), "{r:?}");
        let other = mem
            .record_action_as(&agent(), &act(SCOPE, LISTENED, &[], &[], &[]))
            .unwrap()
            .action_node;
        assert_ne!(other, old, "{r:?}: no longer folded into :443");
        assert_eq!(key_of(&mem, other), action_key_of(LISTENED), "{r:?}");
        mem.graph.read().assert_invariants().unwrap();
        mem.close().await.unwrap();
    }
}

/// Texts with a slash and no whitespace, such as branch names, are paths to
/// `is_path_like`. Without a `repo_scope` they are actions like any other
/// text: two that differ only in direction are two, each with its own edge.
/// Under one each is its own exact path.
#[tokio::test]
async fn two_reversed_branch_names_are_two_actions_with_and_without_a_scope() {
    const TO_GRAPH: &str = "migrate/from-store-to-graph";
    const TO_STORE: &str = "migrate/from-graph-to-store";
    assert!(is_path_like(TO_GRAPH) && is_path_like(TO_STORE));
    let key = |t| canonical_key(t, |_| None);
    assert_eq!(key(TO_GRAPH), key(TO_STORE));
    for r in RIGS {
        for scope in [None, SCOPE] {
            let mem = rig(r, "action-branches").await;
            let there = mem
                .record_action_as(&agent(), &act(scope, TO_GRAPH, &["first output"], &[], &[]))
                .unwrap();
            let back = mem
                .record_action_as(
                    &agent(),
                    &act(scope, TO_STORE, &["second output"], &[], &[]),
                )
                .unwrap();
            assert_ne!(there.action_node, back.action_node, "{r:?} {scope:?}");
            let first = with_content(&mem, "first output")[0];
            let second = with_content(&mem, "second output")[0];
            let causal = |from, to| edge(&mem, from, to, EdgeType::Causal);
            assert!(causal(there.action_node, first) && causal(back.action_node, second));
            assert!(!causal(there.action_node, second) && !causal(back.action_node, first));
            mem.graph.read().assert_invariants().unwrap();
            mem.close().await.unwrap();
        }
    }
}

/// A path recorded as an action without a scope may be any repository's
/// (#129): under a scope, a `depends_on` entry with that path is the
/// repository's own path, and not that action. A sentence recorded without a
/// scope is still reached.
#[tokio::test]
async fn a_scoped_path_does_not_reach_an_unscoped_path_action() {
    for r in RIGS {
        let mem = rig(r, "action-hub").await;
        let hub = mem
            .record_action_as(&agent(), &act(None, "src/main.rs", &[], &[], &[]))
            .unwrap()
            .action_node;
        let sentence = mem
            .record_action_as(&agent(), &act(None, THERE, &[], &[], &[]))
            .unwrap()
            .action_node;
        let out = mem
            .record_action_as(
                &agent(),
                &act(
                    SCOPE,
                    "read the entry point",
                    &[],
                    &[],
                    &["src/main.rs", THERE],
                ),
            )
            .unwrap()
            .action_node;
        assert!(!edge(&mem, out, hub, EdgeType::Dependency), "{r:?}");
        assert!(edge(&mem, out, sentence, EdgeType::Dependency), "{r:?}");
        let path = mem
            .graph
            .read()
            .concept_by_key(&scoped_resource_key("src/main.rs", SCOPE).unwrap())
            .expect("the repository's path");
        assert!(edge(&mem, out, path, EdgeType::Dependency), "{r:?}");
        mem.close().await.unwrap();
    }
}

/// The same for the two other readers of a scoped text: a citation, and an
/// undeclared `parent_of` end, on the synchronous call and on the ack. The
/// action that is a path is passed over; one that starts with a path and
/// holds whitespace is a sentence, and is reached.
#[tokio::test]
async fn scoped_citations_and_ends_pass_over_a_path_action_and_reach_a_path_sentence() {
    const LISTENS: &str = "/etc/app.conf now listens on 0.0.0.0:443";
    let scoped = || ParentOf::none().with_repo_scope(SCOPE);
    for (r, ack) in RIGS.into_iter().flat_map(|r| [(r, false), (r, true)]) {
        let mem = rig(r, &format!("action-hub-readers-{ack}")).await;
        let record = |text| {
            mem.record_action_as(&agent(), &act(None, text, &[], &[], &[]))
                .unwrap()
                .action_node
        };
        let (hub, sentence) = (record("src/main.rs"), record(LISTENS));

        let rests = [("the entry point is small", Logic)];
        let err = mem
            .derive_cited_as(
                &agent(),
                &rests,
                &scoped(),
                &[cite(rests[0].0, &["src/main.rs"])],
            )
            .await
            .unwrap_err();
        assert_eq!(
            refusal_kind(&err, ReferenceField::DependsOn),
            &ReferenceRefusalKind::Missing,
            "{r:?}"
        );
        let out = mem
            .derive_cited_as(&agent(), &rests, &scoped(), &[cite(rests[0].0, &[LISTENS])])
            .await
            .unwrap();
        assert!(
            edge(&mem, out.created[0], sentence, EdgeType::Dependency),
            "{r:?}"
        );

        const PARENT: &str = "the service settings";
        let pairs = [(PARENT, "src/main.rs"), (PARENT, LISTENS)];
        let ends = ParentOf::from_pairs(&pairs).with_repo_scope(SCOPE);
        let concepts = [(PARENT, Entity)];
        if ack {
            let submitted = mem
                .derive_async_as(&agent(), &concepts, &ends, None)
                .await
                .unwrap();
            settle(&mem, submitted.receipt).await;
        } else {
            mem.derive_as(&agent(), &concepts, &ends).await.unwrap();
        }
        let parent = with_content(&mem, PARENT)[0];
        let path = mem
            .graph
            .read()
            .concept_by_key(&scoped_resource_key("src/main.rs", SCOPE).unwrap())
            .expect("the repository's path");
        let over = |child| edge(&mem, parent, child, EdgeType::Hierarchical);
        assert_eq!(
            (over(path), over(sentence), over(hub)),
            (true, true, false),
            "{r:?}"
        );
        mem.close().await.unwrap();
    }
}

/// Under a scope, an entry that is another path than the action's text is
/// another concept, however close the spelling: an action may produce,
/// modify or depend on it.
#[tokio::test]
async fn an_entry_that_is_another_path_than_the_action_is_not_the_action() {
    for r in RIGS {
        for (action, other) in [
            ("src/Foo.rs", "src/foo.rs"),
            ("src/foo-bar.rs", "src/foo_bar.rs"),
            ("./scripts/build release", "./scripts/build-release"),
        ] {
            let entry = [other];
            for (n, call) in [
                act(SCOPE, action, &entry, &[], &[]),
                act(SCOPE, action, &[], &entry, &[]),
                act(SCOPE, action, &[], &[], &entry),
            ]
            .iter()
            .enumerate()
            {
                let mem = rig(r, &format!("action-near-path-{n}")).await;
                let out = mem.record_action_as(&agent(), call).unwrap();
                let path = mem
                    .graph
                    .read()
                    .concept_by_key(&scoped_resource_key(other, SCOPE).unwrap())
                    .expect("the other path");
                assert_ne!(path, out.action_node, "{r:?}: {action:?}");
                let kind = [EdgeType::Causal, EdgeType::Causal, EdgeType::Dependency][n];
                assert!(edge(&mem, out.action_node, path, kind), "{r:?}: {action:?}");
                mem.close().await.unwrap();
            }
        }
    }
}

/// The scoped Resource a build before #385 stored for an action that starts
/// with a path. The text is that Resource until a concept outside the scope
/// is the text, and that concept from then on; both hold the same words in
/// the same order. A durable name on those words does not take the text from
/// it: the name's refusal is given only when there is no such Resource.
#[tokio::test]
async fn a_scoped_row_is_the_action_until_another_concept_is_the_text() {
    const LISTENS: &str = "/etc/app.conf now listens on 0.0.0.0:443";
    let other_scope = Some("github.com/x/z");
    for r in RIGS {
        for named in [false, true] {
            let mem = rig(r, &format!("action-scoped-row-{named}")).await;
            let old = mem
                .derive_as(
                    &agent(),
                    &[(LISTENS, Resource)],
                    &ParentOf::none().with_repo_scope(SCOPE),
                )
                .await
                .unwrap()
                .created[0];
            if named {
                let ruling = stored(&mem, "one port serves both", Logic).await;
                assert!(mem.declare_name(LISTENS, ruling).unwrap());
            }
            let record =
                |scope| mem.record_action_as(&agent(), &act(scope, LISTENS, &[], &[], &[]));
            assert_eq!(record(SCOPE).unwrap().action_node, old, "{r:?}");
            if named {
                let err = record(other_scope).unwrap_err();
                assert!(
                    matches!(
                        refusal_kind(&err, ReferenceField::ActionText),
                        ReferenceRefusalKind::NameOrder { .. }
                    ),
                    "{r:?}: {err}"
                );
                assert_eq!(record(SCOPE).unwrap().action_node, old, "{r:?}");
            } else {
                let other = record(other_scope).unwrap().action_node;
                assert_ne!(other, old, "{r:?}");
                let now = record(SCOPE).unwrap();
                assert_eq!((now.action_node, now.created.len()), (other, 0), "{r:?}");
            }
            mem.graph.read().assert_invariants().unwrap();
            mem.close().await.unwrap();
        }
    }
}

/// Under a scope, an action that starts with a path and a `modifies` text of
/// another call with the same words are two concepts, the sentence and the
/// path. The action's text stays the action once the path is stored, so
/// later edges are not moved to the path.
#[tokio::test]
async fn a_path_stored_later_does_not_take_over_a_path_sentence() {
    const LISTENS: &str = "/etc/app.conf now listens on 0.0.0.0:443";
    for r in RIGS {
        let mem = rig(r, "action-path-later").await;
        let action = mem
            .record_action_as(&agent(), &act(SCOPE, LISTENS, &[], &["one"], &[]))
            .unwrap()
            .action_node;
        mem.record_action_as(&agent(), &act(SCOPE, "edited it", &[], &[LISTENS], &[]))
            .unwrap();
        let path = mem
            .graph
            .read()
            .concept_by_key(&scoped_resource_key(LISTENS, SCOPE).unwrap())
            .expect("the path");
        assert_ne!(path, action, "{r:?}");
        let again = mem
            .record_action_as(&agent(), &act(SCOPE, LISTENS, &[], &["two"], &[]))
            .unwrap()
            .action_node;
        assert_eq!(again, action, "{r:?}");
        let two = with_content(&mem, "two")[0];
        assert!(edge(&mem, action, two, EdgeType::Causal), "{r:?}");
        assert!(!edge(&mem, path, two, EdgeType::Causal), "{r:?}");
        mem.graph.read().assert_invariants().unwrap();
        mem.close().await.unwrap();
    }
}

/// An action whose text reaches a ruling's durable name in another word
/// order than the ruling's own is refused, on the synchronous call and at
/// the ack, and nothing is written: until #385 it became the ruling. Every
/// way out the message gives works: the ruling's own text as the refusal
/// quotes it is the ruling; a reworded action cites the ruling in
/// `depends_on` and in `against` by the id shown, by its full id and by the
/// name; a reworded text is a new action. The refused text is refused again
/// with a citation, as the message says.
#[tokio::test]
async fn an_action_that_spells_a_name_in_another_order_is_refused_and_every_way_out_works() {
    const STORE: &str = "the store depends on the embedder";
    const REVERSED: &str = "the embedder depends on the store";
    const NAME: &str = "embedder-depends-store";
    for r in RIGS {
        let what = format!("{r:?}");
        let mem = rig(r, "action-name-order").await;
        let ruling = stored(&mem, STORE, Logic).await;
        assert!(mem.declare_name(NAME, ruling).unwrap());
        let before = mem.graph.read().snapshot();

        let err = mem
            .record_action_as(&agent(), &act(None, REVERSED, &["a note"], &[], &[]))
            .unwrap_err();
        let ReferenceRefusalKind::NameOrder {
            target, own_words, ..
        } = refusal_kind(&err, ReferenceField::ActionText)
        else {
            panic!("{what}: {err}")
        };
        assert_eq!(target.node, ruling, "{what}");
        assert_eq!(*own_words, crate::types::OwnWords::Shown, "{what}");
        let message = err.to_string();
        let short = format::short_id(ruling);
        assert!(
            message.starts_with(&format!(
                "reference refused: action text \"{REVERSED}\" reaches the durable name \"{NAME}\""
            )),
            "{message}"
        );
        assert!(message.contains(&short), "{message}");
        assert!(
            message.contains("cite that id in the reworded action's depends_on or against"),
            "{message}"
        );
        mem.record_action_embedded_as(&agent(), &act(None, REVERSED, &[], &[], &[]))
            .await
            .unwrap_err();
        mem.record_action_async_as(&agent(), &act(None, REVERSED, &[], &[], &[]))
            .await
            .expect_err("refused before a receipt exists");
        // The same text with a citation is refused again.
        let full = ruling.0.to_string();
        for reference in [short.as_str(), full.as_str(), NAME] {
            let cited = [reference];
            mem.record_action_as(&agent(), &act(None, REVERSED, &[], &[], &cited))
                .unwrap_err();
            mem.record_action_against_embedded_as(
                &agent(),
                &act(None, REVERSED, &[], &[], &[]),
                &[reference.to_string()],
            )
            .await
            .unwrap_err();
        }
        assert_eq!(
            mem.graph.read().snapshot(),
            before,
            "{what}: nothing written"
        );

        // To record the ruling as the action: the text the refusal quotes.
        let offered = target.content.trim_matches('"').to_string();
        assert!(
            message.contains(&format!(
                "to record that concept as the action, write it as \"{offered}\""
            )),
            "{message}"
        );
        let out = mem
            .record_action_as(&agent(), &act(None, &offered, &[], &[], &[]))
            .unwrap();
        assert_eq!((out.action_node, out.created.len()), (ruling, 0), "{what}");

        // To rest on it or contradict it: cite it from a reworded action.
        for (n, reference) in [short.as_str(), full.as_str(), NAME]
            .into_iter()
            .enumerate()
        {
            let text = format!("swapped the embedder and the store, pass {n}");
            let cited = [reference];
            let out = mem
                .record_action_as(&agent(), &act(None, &text, &[], &[], &cited))
                .unwrap();
            assert_eq!(out.created, vec![out.action_node], "{what}: {reference}");
            assert!(
                edge(&mem, out.action_node, ruling, EdgeType::Dependency),
                "{what}: {reference}"
            );
            let text = format!("undid the embedder and store swap, pass {n}");
            let out = mem
                .record_action_against_embedded_as(
                    &agent(),
                    &act(None, &text, &[], &[], &[]),
                    &[reference.to_string()],
                )
                .await
                .unwrap();
            assert!(
                edge(&mem, out.action_node, ruling, EdgeType::Contradicts),
                "{what}: {reference}"
            );
        }
        mem.graph.read().assert_invariants().unwrap();
        mem.close().await.unwrap();
    }
}

/// An action still cannot name itself: an entry of `produces`, `modifies`
/// or `depends_on` that is its own text, a `depends_on` entry that is its
/// own id, and an `against` entry that is its own id or text are refused,
/// for a new action and for a stored one, and nothing is written. Its
/// reverse is another action, which may cite it.
#[tokio::test]
async fn an_action_that_names_itself_is_still_refused() {
    for r in RIGS {
        let mem = rig(r, "action-self").await;
        let before = mem.graph.read().snapshot();
        let own = [RESTATED];
        // Under a scope this text as an entry would be a path of its own.
        let path = ["/etc/app.conf now listens on 0.0.0.0:443"];
        // A legacy row gives a text of stopwords a key and no word order.
        mem.graph.write().declare_synonym("the", "lease rotation");
        let before = {
            assert_eq!(mem.graph.read().snapshot().concepts, before.concepts);
            mem.graph.read().snapshot()
        };
        for action in [
            act(None, THERE, &own, &[], &[]),
            act(None, THERE, &[], &own, &[]),
            act(None, THERE, &[], &[], &own),
            act(SCOPE, path[0], &path, &[], &[]),
            act(SCOPE, path[0], &[], &path, &[]),
            act(SCOPE, path[0], &[], &[], &path),
            act(None, "the", &["the"], &[], &[]),
        ] {
            let err = mem.record_action_as(&agent(), &action).unwrap_err();
            assert!(
                err.to_string().contains("would create a cycle"),
                "{r:?}: {err}"
            );
            mem.record_action_async_as(&agent(), &action)
                .await
                .expect_err("refused before a receipt exists");
        }
        assert_eq!(mem.graph.read().snapshot(), before, "{r:?}");

        let stored_action = mem
            .record_action_as(&agent(), &act(None, THERE, &[], &[], &[]))
            .unwrap()
            .action_node;
        let before = mem.graph.read().snapshot();
        let full = stored_action.0.to_string();
        let short = format::short_id(stored_action);
        for reference in [full.as_str(), short.as_str(), RESTATED] {
            let cited = [reference];
            for action in [
                act(None, THERE, &[], &[], &cited),
                act(None, RESTATED, &[], &[], &cited),
            ] {
                mem.record_action_as(&agent(), &action).unwrap_err();
            }
            let err = mem
                .record_action_against_embedded_as(
                    &agent(),
                    &act(None, RESTATED, &[], &[], &[]),
                    &[reference.to_string()],
                )
                .await
                .unwrap_err();
            assert_eq!(
                refusal_kind(&err, ReferenceField::ActionAgainst),
                &ReferenceRefusalKind::SelfReference,
                "{r:?}: {reference}"
            );
        }
        assert_eq!(mem.graph.read().snapshot(), before, "{r:?}");
        let out = mem
            .record_action_as(&agent(), &act(None, BACK, &[], &[], &[&full]))
            .unwrap();
        assert!(
            edge(&mem, out.action_node, stored_action, EdgeType::Dependency),
            "{r:?}"
        );
        let undone = "moved the lease back, undoing the move";
        let out = mem
            .record_action_against_embedded_as(
                &agent(),
                &act(None, undone, &[], &[], &[]),
                &[RESTATED.to_string()],
            )
            .await
            .unwrap();
        assert!(
            edge(&mem, out.action_node, stored_action, EdgeType::Contradicts),
            "{r:?}"
        );
        mem.close().await.unwrap();
    }
}

/// A `produces`, `modifies` or `depends_on` text can match two concepts one
/// of which is an action (#403's refusal, for #385's concept): a label with
/// the action's words in another order, and the action in its own. The
/// action may be stored or the one the refused call creates, which is shown
/// without an id. Each way out the message gives works.
#[tokio::test]
async fn a_label_text_between_a_label_and_an_action_is_refused_and_every_way_out_works() {
    const LABEL: &str = "schema user";
    const TEXT: &str = "user schema";
    const RESPELLED: &str = "User schemas";
    for r in RIGS {
        // The call's own action beside a stored label.
        let mem = rig(r, "action-own-ambiguous").await;
        let label = stored(&mem, LABEL, Entity).await;
        let before = mem.graph.read().snapshot();
        let respelled = [RESPELLED];
        for (action, field) in [
            (
                act(None, TEXT, &respelled, &[], &[]),
                ReferenceField::ConceptText,
            ),
            (
                act(None, TEXT, &[], &respelled, &[]),
                ReferenceField::ConceptText,
            ),
            (
                act(None, TEXT, &[], &[], &respelled),
                ReferenceField::ActionDependsOn,
            ),
        ] {
            let err = mem.record_action_as(&agent(), &action).unwrap_err();
            let ReferenceRefusalKind::AmbiguousText {
                label: l,
                statement,
            } = refusal_kind(&err, field)
            else {
                panic!("{r:?}: {err}")
            };
            assert_eq!((l.node, statement.node), (Some(label), None), "{r:?}");
            assert!(statement.is_action(), "{r:?}");
            let message = err.to_string();
            assert!(message.contains("the action \"user schema\""), "{message}");
            assert!(message.contains("write it as \"schema user\""), "{message}");
            assert!(
                message.contains("to mean the action, leave this entry out"),
                "{message}"
            );
            assert!(!message.contains("declare the text"), "{message}");
            mem.record_action_async_as(&agent(), &action)
                .await
                .expect_err("refused before a receipt exists");
        }
        assert_eq!(mem.graph.read().snapshot(), before, "{r:?}");
        // The two ways out at once: the label's own spelling for the label,
        // and no entry for the action.
        let out = mem
            .record_action_as(&agent(), &act(None, TEXT, &[LABEL], &[], &[]))
            .unwrap();
        assert_eq!(out.created, vec![out.action_node], "{r:?}");
        assert!(
            edge(&mem, out.action_node, label, EdgeType::Causal),
            "{r:?}"
        );
        mem.close().await.unwrap();

        // The call's own action beside a label the same call creates.
        let mem = rig(r, "action-own-ambiguous-new").await;
        let before = mem.graph.read().snapshot();
        let err = mem
            .record_action_as(&agent(), &act(None, TEXT, &[LABEL], &[], &[RESPELLED]))
            .unwrap_err();
        let ReferenceRefusalKind::AmbiguousText {
            label: l,
            statement,
        } = refusal_kind(&err, ReferenceField::ActionDependsOn)
        else {
            panic!("{r:?}: {err}")
        };
        assert_eq!((l.node, statement.node), (None, None), "{r:?}");
        assert!(statement.is_action(), "{r:?}");
        assert_eq!(mem.graph.read().snapshot(), before, "{r:?}");
        mem.record_action_as(&agent(), &act(None, TEXT, &[LABEL], &[], &[]))
            .unwrap();
        mem.close().await.unwrap();

        // A stored action beside a stored label.
        let mem = rig(r, "action-stored-ambiguous").await;
        let label = stored(&mem, LABEL, Entity).await;
        let action = mem
            .record_action_as(&agent(), &act(None, TEXT, &[], &[], &[]))
            .unwrap()
            .action_node;
        let before = mem.graph.read().snapshot();
        let err = derive(&mem, &[(RESPELLED, Entity)], &[]).await.unwrap_err();
        let ReferenceRefusalKind::AmbiguousText {
            label: l,
            statement,
        } = refusal_kind(&err, ReferenceField::ConceptText)
        else {
            panic!("{r:?}: {err}")
        };
        assert_eq!(
            (l.node, statement.node),
            (Some(label), Some(action)),
            "{r:?}"
        );
        let message = err.to_string();
        assert!(
            message.contains(&format!(
                "the action {} \"user schema\"",
                format::short_id(action)
            )),
            "{message}"
        );
        assert!(
            message.contains("an action in this word order"),
            "{message}"
        );
        assert!(
            message.contains("in a derive, declare the text as logic"),
            "{message}"
        );
        let err = mem
            .record_action_as(&agent(), &act(None, "ran it", &[RESPELLED], &[], &[]))
            .unwrap_err();
        assert!(matches!(
            refusal_kind(&err, ReferenceField::ConceptText),
            ReferenceRefusalKind::AmbiguousText { .. }
        ));
        assert_eq!(mem.graph.read().snapshot(), before, "{r:?}");
        // The way out for the action: the text declared `logic`, in a derive.
        let out = derive(&mem, &[(RESPELLED, Logic)], &[]).await.unwrap();
        assert_eq!((out.created.len(), out.matched), (0, vec![action]), "{r:?}");
        // And its durable name, in any field.
        assert!(mem.declare_name("schema-action", action).unwrap());
        let out = mem
            .record_action_as(&agent(), &act(None, "ran it", &["schema-action"], &[], &[]))
            .unwrap();
        assert!(
            edge(&mem, out.action_node, action, EdgeType::Causal),
            "{r:?}"
        );
        // In `depends_on` both have an id, and a full id selects either.
        let err = mem
            .record_action_as(&agent(), &act(None, "ran it", &[], &[], &[RESPELLED]))
            .unwrap_err();
        assert_eq!(
            ambiguous(&err, ReferenceField::ActionDependsOn),
            sorted(vec![label, action]),
            "{r:?}"
        );
        for target in [label, action] {
            let id = target.0.to_string();
            let out = mem
                .record_action_as(&agent(), &act(None, "ran it", &[], &[], &[&id]))
                .unwrap();
            assert!(
                edge(&mem, out.action_node, target, EdgeType::Dependency),
                "{r:?}"
            );
        }
        mem.graph.read().assert_invariants().unwrap();
        mem.close().await.unwrap();
    }
}

/// A text declared in a derive reaches a stored action only in the action's
/// own word order, and then it is the action whatever type it declares. A
/// citation by text and a retract by text reach it the same way, and a
/// retract removes that action alone.
#[tokio::test]
async fn derive_texts_citations_and_retract_reach_an_action_in_its_own_order() {
    for r in RIGS {
        let mem = rig(r, "action-reached").await;
        let there = mem
            .record_action_as(&agent(), &act(None, THERE, &[], &[], &[]))
            .unwrap()
            .action_node;
        let back = mem
            .record_action_as(&agent(), &act(None, BACK, &[], &[], &[]))
            .unwrap()
            .action_node;
        for kind in [Resource, Entity, Logic] {
            let out = derive(&mem, &[(RESTATED, kind)], &[]).await.unwrap();
            assert_eq!(
                (out.created.len(), out.matched),
                (0, vec![there]),
                "{r:?} {kind:?}"
            );
        }
        // A citation by text, from a derive and from an action.
        const AGAIN: &str = "the lease is in the store again";
        let out = mem
            .derive_cited_as(
                &agent(),
                &[(AGAIN, Logic)],
                &ParentOf::none(),
                &[cite(AGAIN, &[BACK])],
            )
            .await
            .unwrap();
        assert!(
            edge(&mem, out.created[0], back, EdgeType::Dependency),
            "{r:?}"
        );
        assert!(
            !edge(&mem, out.created[0], there, EdgeType::Dependency),
            "{r:?}"
        );
        let out = mem
            .record_action_as(
                &agent(),
                &act(None, "audited the move", &[], &[], &[RESTATED]),
            )
            .unwrap();
        assert!(
            edge(&mem, out.action_node, there, EdgeType::Dependency),
            "{r:?}"
        );
        assert!(
            !edge(&mem, out.action_node, back, EdgeType::Dependency),
            "{r:?}"
        );

        // Retract by text removes the one action.
        let report = mem.retract(BACK, DryRun::No).await.unwrap();
        assert_eq!(report.target, back, "{r:?}");
        assert!(with_content(&mem, BACK).is_empty(), "{r:?}");
        assert_eq!(with_content(&mem, THERE), vec![there], "{r:?}");
        // Its text is free again and the other action is untouched.
        let again = mem
            .record_action_as(&agent(), &act(None, BACK, &[], &[], &[]))
            .unwrap();
        assert_eq!(again.created, vec![again.action_node], "{r:?}");
        assert_ne!(again.action_node, back, "{r:?}");
        let same = mem
            .record_action_as(&agent(), &act(None, THERE, &[], &[], &[]))
            .unwrap();
        assert_eq!((same.action_node, same.created.len()), (there, 0), "{r:?}");
        mem.graph.read().assert_invariants().unwrap();
        mem.close().await.unwrap();
    }
}

/// On SQLite: the two actions are stored under two keys, a restart reads
/// them back as the same two actions, and the same texts after it match
/// them and create nothing. Both match strategies.
#[cfg(feature = "store-sqlite")]
#[tokio::test]
async fn two_reversed_actions_survive_a_restart_on_sqlite() {
    for strategy in [MatchStrategy::Canonical, MatchStrategy::Hybrid] {
        let dir = crate::test_util::ScratchDir::new("action-restart");
        let path = dir.join("memory.db");
        let open = |path: std::path::PathBuf| async move {
            let store = crate::store::SqliteStore::connect(path.to_str().unwrap()).unwrap();
            store.init_schema().await.unwrap();
            Arc::new(store) as Arc<dyn GraphStore>
        };
        let build = |store: Arc<dyn GraphStore>| async move {
            memory_with(
                store,
                "action-restart",
                strategy,
                Arc::new(FixtureEmbedder::new()),
            )
            .await
        };
        let mem = build(open(path.clone()).await).await;
        let there = mem
            .record_action_as(&agent(), &act(None, THERE, &["lease in graph"], &[], &[]))
            .unwrap()
            .action_node;
        let back = mem
            .record_action_as(&agent(), &act(None, BACK, &["lease in store"], &[], &[]))
            .unwrap()
            .action_node;
        mem.close().await.unwrap();

        let again = build(open(path).await).await;
        again.graph.read().assert_invariants().unwrap();
        for (text, node) in [(THERE, there), (BACK, back)] {
            assert_eq!(with_content(&again, text), vec![node], "{strategy:?}");
            assert_eq!(key_of(&again, node), action_key_of(text), "{strategy:?}");
            let out = again
                .record_action_as(&agent(), &act(None, text, &[], &[], &[]))
                .unwrap();
            assert_eq!(
                (out.action_node, out.created.len()),
                (node, 0),
                "{strategy:?}"
            );
        }
        let out = again
            .record_action_as(&agent(), &act(None, RESTATED, &[], &[], &[]))
            .unwrap();
        assert_eq!(out.action_node, there, "{strategy:?}");
        let made = with_content(&again, "lease in store")[0];
        assert!(edge(&again, back, made, EdgeType::Causal), "{strategy:?}");
        again.close().await.unwrap();
    }
}

/// An action accepted before a name was declared on a ruling its text
/// reaches in another word order, and applied after: it settles `failed`
/// with the name's refusal, writes nothing, and the write queued behind it
/// applies. This is also what a write queued by 0.17.0 meets.
#[tokio::test]
async fn a_queued_action_that_meets_the_name_refusal_settles_failed_and_blocks_nothing() {
    const STORE: &str = "the store depends on the embedder";
    const REVERSED: &str = "the embedder depends on the store";
    let (tx, rx) = tokio::sync::watch::channel(false);
    let entered = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mem = memory_with(
        Arc::new(VectorSearchable(Arc::new(MemoryStore::new()))),
        "action-queued-name",
        MatchStrategy::Hybrid,
        Arc::new(GatedEmbedder {
            inner: FixtureEmbedder::new(),
            hold: rx,
            entered: entered.clone(),
        }),
    )
    .await;
    let ruling = stored(&mem, STORE, Logic).await;
    tx.send(true).unwrap();
    let queued = mem
        .record_action_async_as(&agent(), &act(None, REVERSED, &["a note"], &[], &[]))
        .await
        .expect("accepted: no name reaches the text yet");
    let behind = mem
        .record_action_async_as(&agent(), &act(None, THERE, &[], &[], &[]))
        .await
        .expect("ack");
    wait_entered(&entered).await;
    assert!(mem.declare_name("embedder-depends-store", ruling).unwrap());
    tx.send(false).unwrap();
    let answer = settle(&mem, queued.receipt).await;
    assert_eq!(answer.tag(), "failed", "{}", answer.describe());
    let said = answer.describe();
    assert!(said.contains("action text"), "{said}");
    assert!(said.contains("reaches the durable name"), "{said}");
    assert!(said.contains("nothing was written"), "{said}");
    assert!(with_content(&mem, REVERSED).is_empty());
    assert!(with_content(&mem, "a note").is_empty());
    let answer = settle(&mem, behind.receipt).await;
    assert_eq!(answer.tag(), "applied", "{}", answer.describe());
    assert_eq!(with_content(&mem, THERE).len(), 1);
    mem.graph.read().assert_invariants().unwrap();
    mem.close().await.unwrap();
}

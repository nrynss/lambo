//! #375 on the `Memory` surface: two statements with the same words in
//! another order are two concepts, in both match strategies, on the
//! synchronous call and on the asynchronous ack and its background commit.
//!
//! Every case runs on three rigs: `Canonical`, `Hybrid` on a store with
//! vector search, and `Hybrid` on one without. The graph-level rules (the
//! name rule, which since #402 takes a sentence only in its target's word
//! order, synonym rows, the dry run) are in
//! `graph::derive::statement_tests`.

use super::citations::GatedEmbedder;
use super::*;
use crate::graph::canonical::{canonical_key, ordered_stems};
use crate::graph::cite::ConceptCitations;
use crate::recall::format;
use crate::test_util::VectorSearchable;
use crate::types::{EdgeType, Node, ReferenceField, ReferenceRefusalKind};
use crate::writeq::{ReceiptAnswer, ReceiptId, RECEIPT_WAIT_MAX};
use ConceptType::{Constraint, Entity, Logic, Observation, Resource};

const STORE: &str = "the store depends on the embedder";
const REVERSED: &str = "the embedder depends on the store";
/// `STORE` again, in its word order, with other case, articles and endings.
const RESTATED: &str = "Store depending on embedders";
/// A durable name that is `STORE`'s own words, in order.
const OWN_WORDS: &str = "store-depends-embedder";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Rig {
    Canonical,
    Hybrid,
    HybridNoVectors,
}

pub(super) const RIGS: [Rig; 3] = [Rig::Canonical, Rig::Hybrid, Rig::HybridNoVectors];

pub(super) fn agent() -> AgentId {
    AgentId::new("agent-a")
}

pub(super) async fn memory_with(
    store: Arc<dyn GraphStore>,
    session: &str,
    strategy: MatchStrategy,
    embedder: Arc<dyn Embedder>,
) -> Memory {
    Memory::builder()
        .session(session)
        .agent("agent-a")
        .flush_interval(Duration::from_secs(3_600))
        .store(store)
        .embedder(embedder)
        .embedding_contract(contract("fixture", 1024))
        .match_strategy(strategy)
        .build()
        .await
        .expect("build")
}

pub(super) async fn rig(rig: Rig, session: &str) -> Memory {
    let session = format!("{session}-{rig:?}");
    let plain: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
    let (store, strategy) = match rig {
        Rig::Canonical => (plain, MatchStrategy::Canonical),
        Rig::Hybrid => (
            Arc::new(VectorSearchable(Arc::new(MemoryStore::new()))) as Arc<dyn GraphStore>,
            MatchStrategy::Hybrid,
        ),
        Rig::HybridNoVectors => (plain, MatchStrategy::Hybrid),
    };
    memory_with(store, &session, strategy, Arc::new(FixtureEmbedder::new())).await
}

pub(super) async fn derive(
    mem: &Memory,
    concepts: &[(&str, ConceptType)],
    pairs: &[(&str, &str)],
) -> Result<crate::graph::derive::DeriveOutcome, LamboError> {
    mem.derive_as(&agent(), concepts, &ParentOf::from_pairs(pairs))
        .await
}

/// The asynchronous ack, then its settled receipt.
pub(super) async fn derive_async(
    mem: &Memory,
    concepts: &[(&str, ConceptType)],
    pairs: &[(&str, &str)],
) -> Result<ReceiptAnswer, LamboError> {
    let submitted = mem
        .derive_async_as(&agent(), concepts, &ParentOf::from_pairs(pairs), None)
        .await?;
    Ok(settle(mem, submitted.receipt).await)
}

pub(super) async fn settle(mem: &Memory, receipt: ReceiptId) -> ReceiptAnswer {
    let answer = mem
        .pipeline()
        .wait(&agent(), receipt, RECEIPT_WAIT_MAX)
        .await;
    assert!(answer.is_settled(), "{}", answer.tag());
    answer
}

/// Derive one concept and return its node.
pub(super) async fn stored(mem: &Memory, content: &str, kind: ConceptType) -> NodeId {
    let out = derive(mem, &[(content, kind)], &[]).await.unwrap();
    assert_eq!(out.created.len(), 1, "{content:?} is new");
    out.created[0]
}

/// Derive one concept and bind a durable name to it.
async fn named(mem: &Memory, content: &str, kind: ConceptType, name: &str) -> NodeId {
    let id = stored(mem, content, kind).await;
    assert!(mem.declare_name(name, id).unwrap());
    id
}

/// The ids of the concepts whose content is `content`.
pub(super) fn with_content(mem: &Memory, content: &str) -> Vec<NodeId> {
    mem.graph
        .read()
        .concepts()
        .filter(|c| c.content == content)
        .map(|c| c.id)
        .collect()
}

/// The ids of the concepts with the canonical key of `text`.
pub(super) fn with_key_of(mem: &Memory, text: &str) -> Vec<NodeId> {
    let key = canonical_key(text, |_| None);
    mem.graph
        .read()
        .concepts()
        .filter(|c| c.lookup_key() == key)
        .map(|c| c.id)
        .collect()
}

pub(super) fn kind_of(mem: &Memory, id: NodeId) -> ConceptType {
    match mem.graph.read().node(id) {
        Some(Node::Concept(c)) => c.concept_type,
        other => panic!("{id} is not a concept: {other:?}"),
    }
}

pub(super) fn edge(mem: &Memory, source: NodeId, target: NodeId, edge_type: EdgeType) -> bool {
    mem.graph
        .read()
        .edge_between(source, target, edge_type)
        .is_some()
}

/// The parts of a `NameOrder` refusal: the name as shown, its target and
/// `stored_as`.
fn name_order(err: &LamboError) -> (String, NodeId, Option<NodeId>) {
    match err {
        LamboError::Reference(r) => {
            assert_eq!(r.field, ReferenceField::Name, "{err}");
            match &r.kind {
                ReferenceRefusalKind::NameOrder {
                    name,
                    target,
                    stored_as,
                    ..
                } => (name.clone(), target.node, *stored_as),
                other => panic!("expected NameOrder, got {other:?}"),
            }
        }
        other => panic!("expected a reference refusal, got {other:?}"),
    }
}

/// Wait until a held embed has been entered: a background write has planned.
pub(super) async fn wait_entered(entered: &AtomicUsize) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while entered.load(std::sync::atomic::Ordering::SeqCst) == 0 {
        assert!(std::time::Instant::now() < deadline, "the embed must start");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

pub(super) fn cite(content: &str, depends_on: &[&str]) -> ConceptCitations {
    ConceptCitations {
        name: None,
        content: content.to_string(),
        depends_on: depends_on.iter().map(|s| s.to_string()).collect(),
        against: Vec::new(),
    }
}

fn naming(content: &str, name: &str) -> ConceptCitations {
    ConceptCitations {
        name: Some(name.to_string()),
        content: content.to_string(),
        depends_on: Vec::new(),
        against: Vec::new(),
    }
}

/// The texts this file relies on really are what their names say.
#[test]
fn the_fixture_texts_share_a_key_and_differ_in_order_as_named() {
    let key = |t: &str| canonical_key(t, |_| None);
    assert_eq!(key(STORE), key(REVERSED));
    assert_eq!(key(STORE), key(RESTATED));
    assert_eq!(key(STORE), key(OWN_WORDS));
    assert_ne!(ordered_stems(STORE), ordered_stems(REVERSED));
    assert_eq!(ordered_stems(STORE), ordered_stems(RESTATED));
    assert_eq!(ordered_stems(STORE), ordered_stems(OWN_WORDS));
}

/// A reversed Logic is a second concept; a restatement in the same order is
/// the first one; two labels with the same words are one in any order.
#[tokio::test]
async fn a_reversed_statement_is_a_second_concept_and_a_restatement_is_the_first() {
    for r in RIGS {
        let mem = rig(r, "order-reversed").await;
        let first = stored(&mem, STORE, Logic).await;
        let out = derive(&mem, &[(REVERSED, Logic)], &[]).await.unwrap();
        assert_eq!(out.created.len(), 1, "{r:?}: the reverse is new");
        assert!(out.matched.is_empty(), "{r:?}");
        let second = out.created[0];
        assert_ne!(first, second, "{r:?}");
        // Close in vector space, but never tied back together.
        assert!(!edge(&mem, first, second, EdgeType::Semantic), "{r:?}");
        assert!(!edge(&mem, second, first, EdgeType::Semantic), "{r:?}");

        let out = derive(&mem, &[(RESTATED, Logic)], &[]).await.unwrap();
        assert_eq!((out.created.len(), out.matched), (0, vec![first]), "{r:?}");
        let out = derive(&mem, &[(REVERSED, Constraint)], &[]).await.unwrap();
        assert_eq!((out.created.len(), out.matched), (0, vec![second]), "{r:?}");
        assert_eq!(with_key_of(&mem, STORE).len(), 2, "{r:?}");

        let label = stored(&mem, "user schema", Entity).await;
        let out = derive(&mem, &[("schema user", Entity)], &[]).await.unwrap();
        assert_eq!((out.created.len(), out.matched), (0, vec![label]), "{r:?}");
        mem.graph.read().assert_invariants().unwrap();
        mem.close().await.unwrap();
    }
}

/// A label text that is a stored label in another word order and a stored
/// statement in its own is neither (#403): Entity `schema user` and Logic
/// `user schema` are stored, and the Entity `user schema` is refused. Before
/// #403 it was the Logic. The cases are in `ambiguous_label`; this one keeps
/// the place of the test that pinned the old answer.
#[tokio::test]
async fn a_label_between_a_label_and_a_statement_is_refused() {
    for r in RIGS {
        let mem = rig(r, "order-label").await;
        let label = stored(&mem, "schema user", Entity).await;
        let logic = stored(&mem, "user schema", Logic).await;
        assert_ne!(label, logic, "{r:?}");
        let before = mem.graph.read().snapshot();
        let err = derive(&mem, &[("user schema", Entity)], &[])
            .await
            .unwrap_err();
        match refusal_kind(&err, ReferenceField::ConceptText) {
            ReferenceRefusalKind::AmbiguousText {
                label: l,
                statement,
            } => assert_eq!(
                (l.node, statement.node),
                (Some(label), Some(logic)),
                "{r:?}"
            ),
            other => panic!("{r:?}: {other:?}"),
        }
        assert_eq!(mem.graph.read().snapshot(), before, "{r:?}");
        // The same in one call, where the call creates the statement: the
        // plan would match the stored label and the commit the statement,
        // so the call is refused before either.
        let mem2 = rig(r, "order-label-one-call").await;
        stored(&mem2, "schema user", Entity).await;
        let before = mem2.graph.read().snapshot();
        for concepts in [
            [("user schema", Logic), ("user schema", Entity)],
            [("User Schema", Logic), ("User schema", Entity)],
        ] {
            derive(&mem2, &concepts, &[]).await.unwrap_err();
            derive_async(&mem2, &concepts, &[])
                .await
                .expect_err("refused before a receipt exists");
            assert_eq!(mem2.graph.read().snapshot(), before, "{r:?}");
        }
        mem.close().await.unwrap();
        mem2.close().await.unwrap();
    }
}

/// One call that declares an Observation in two spellings writes one node,
/// in both strategies, sync and async: created once and matched after that,
/// still an Observation, with the `parent_of` edge and the citation on it.
/// Hybrid used to write two.
#[tokio::test]
async fn one_call_declaring_an_observation_in_two_spellings_writes_one_node() {
    const A: &str = "retry before failover";
    const B: &str = "Retry before the failover";
    const RULING: &str = "failover is manual until the lease expires";
    for r in RIGS {
        for second_kind in [Observation, Logic] {
            for asynchronous in [false, true] {
                let what = format!("{r:?}/{second_kind:?}/async={asynchronous}");
                let mem = rig(
                    r,
                    &format!("order-two-spellings-{second_kind:?}-{asynchronous}"),
                )
                .await;
                let ruling = stored(&mem, RULING, Logic).await;
                let concepts = [(A, Observation), (B, second_kind)];
                let pairs = [("failover runbook", B)];
                let citations = [cite(B, &[&format::short_id(ruling)])];
                if asynchronous {
                    let s = mem
                        .derive_cited_async_as(
                            &agent(),
                            &concepts,
                            &ParentOf::from_pairs(&pairs),
                            &citations,
                            None,
                        )
                        .await
                        .unwrap();
                    let answer = settle(&mem, s.receipt).await;
                    assert_eq!(answer.tag(), "applied", "{what}: {}", answer.describe());
                } else {
                    let out = mem
                        .derive_cited_as(
                            &agent(),
                            &concepts,
                            &ParentOf::from_pairs(&pairs),
                            &citations,
                        )
                        .await
                        .unwrap();
                    // Created once (the Observation and the runbook), and
                    // matched after that.
                    assert_eq!(out.created.len(), 2, "{what}");
                    assert!(out.matched.contains(&out.created[0]), "{what}");
                    assert_eq!(out.cited, 1, "{what}");
                }
                let nodes = with_key_of(&mem, A);
                assert_eq!(nodes.len(), 1, "{what}: one node for the two texts");
                let node = nodes[0];
                assert_eq!(with_content(&mem, A), vec![node], "{what}");
                assert!(with_content(&mem, B).is_empty(), "{what}");
                assert_eq!(kind_of(&mem, node), Observation, "{what}");
                let doc = with_content(&mem, "failover runbook");
                assert_eq!(doc.len(), 1, "{what}");
                assert!(edge(&mem, doc[0], node, EdgeType::Hierarchical), "{what}");
                assert!(edge(&mem, node, ruling, EdgeType::Dependency), "{what}");
                {
                    let g = mem.graph.read();
                    let derives = g
                        .edges()
                        .filter(|e| e.edge_type == EdgeType::Derives && e.target == node)
                        .count();
                    assert_eq!(derives, 1, "{what}: one Derives edge, never reinforced");
                    let Some(Node::Concept(c)) = g.node(node) else {
                        unreachable!()
                    };
                    assert_eq!(
                        c.embedding.is_some(),
                        r == Rig::Hybrid,
                        "{what}: under hybrid it keeps its vector"
                    );
                    g.assert_invariants().unwrap();
                }
                mem.close().await.unwrap();
            }
        }
    }
}

/// Two Observations with the same words in another order, in one call, are
/// two nodes, and a `parent_of` end takes the one in its own order, whether
/// it is spelled as declared or not. The same with the declarations
/// swapped, so the answer does not depend on which was created first or on
/// set iteration.
#[tokio::test]
async fn reversed_observations_in_one_call_are_two_nodes_and_ends_take_their_own_order() {
    const X: &str = "retry before failover";
    const Y: &str = "failover before retry";
    for r in RIGS {
        for swapped in [false, true] {
            for respelled in [false, true] {
                let what = format!("{r:?}/swapped={swapped}/respelled={respelled}");
                let mem = rig(r, &format!("order-two-observations-{swapped}-{respelled}")).await;
                let concepts = if swapped {
                    [(Y, Observation), (X, Observation)]
                } else {
                    [(X, Observation), (Y, Observation)]
                };
                // An end the call does not declare is a label; it still takes
                // the Observation written in its own order.
                let (x_end, y_end) = if respelled {
                    ("Retry before the failover", "Failover before the retry")
                } else {
                    (X, Y)
                };
                let pairs = [("doc about x", x_end), ("doc about y", y_end)];
                let out = derive(&mem, &concepts, &pairs).await.unwrap();
                assert_eq!(out.created.len(), 4, "{what}");
                let (x, y) = (with_content(&mem, X), with_content(&mem, Y));
                assert_eq!((x.len(), y.len()), (1, 1), "{what}");
                assert_eq!(with_key_of(&mem, X).len(), 2, "{what}: two nodes");
                let doc_x = with_content(&mem, "doc about x")[0];
                let doc_y = with_content(&mem, "doc about y")[0];
                assert!(edge(&mem, doc_x, x[0], EdgeType::Hierarchical), "{what}");
                assert!(edge(&mem, doc_y, y[0], EdgeType::Hierarchical), "{what}");
                assert!(!edge(&mem, doc_x, y[0], EdgeType::Hierarchical), "{what}");
                assert!(!edge(&mem, doc_y, x[0], EdgeType::Hierarchical), "{what}");
                mem.graph.read().assert_invariants().unwrap();
                mem.close().await.unwrap();
            }
        }
    }
}

/// Observations with no name, in a later call: `Canonical` accepts a
/// reversed one and refuses an identical one; `Hybrid` accepts both as new
/// nodes, as it always has.
#[tokio::test]
async fn a_later_observation_by_strategy() {
    const X: &str = "retry before failover";
    const Y: &str = "failover before retry";
    for r in RIGS {
        let mem = rig(r, "order-later-observation").await;
        let first = stored(&mem, X, Observation).await;
        let reversed = derive_async(&mem, &[(Y, Observation)], &[]).await.unwrap();
        assert_eq!(reversed.tag(), "applied", "{r:?}: {}", reversed.describe());
        assert_eq!(with_key_of(&mem, X).len(), 2, "{r:?}");
        let again = mem
            .derive_async_as(&agent(), &[(X, Observation)], &ParentOf::none(), None)
            .await;
        match r {
            Rig::Canonical => {
                let err = again.expect_err("an identical Observation is a repeat");
                assert!(
                    matches!(&err, LamboError::Store(e) if e.is_input_refusal()),
                    "{err}"
                );
                assert_eq!(with_key_of(&mem, X).len(), 2);
            }
            Rig::Hybrid | Rig::HybridNoVectors => {
                let answer = settle(&mem, again.unwrap().receipt).await;
                assert_eq!(answer.tag(), "applied", "{r:?}: {}", answer.describe());
                assert_eq!(with_key_of(&mem, X).len(), 3, "{r:?}: a new node, as today");
            }
        }
        let _ = first;
        mem.close().await.unwrap();
    }
}

/// Named Observations. O1 is named by its own words, O2's name has other
/// words, O3's name is its words in another order. Derived as Observations:
/// the reverse of O1; O2's name's own words; the reverse of O3, which is its
/// name's word order; a restatement of O3 in O3's order.
///
/// The first three are refused by the name rule at the ack, in every rig,
/// with nothing written: none is in its target's word order (#402; before
/// it the name's own words passed the rule, so `Canonical` refused them as
/// repeats and `Hybrid` folded them into the Observation). The restatement
/// passes the name rule: `Canonical` refuses it as a repeat, and `Hybrid`
/// folds it into O3, as before.
#[tokio::test]
async fn named_observations_by_strategy() {
    const O1: &str = "queue drains before close";
    const O1_REVERSED: &str = "close before queue drains";
    const O2: &str = "the cache warms on boot";
    const O2_NAME: &str = "boot warmup note";
    const O3_NAME: &str = "embedder-depends-store";
    for r in RIGS {
        let mem = rig(r, "order-named-observations").await;
        let o1 = named(&mem, O1, Observation, "queue-drains-before-close").await;
        let o2 = named(&mem, O2, Observation, O2_NAME).await;
        let o3 = named(&mem, STORE, Observation, O3_NAME).await;
        let before = mem.graph.read().snapshot();
        let accepted = mem.pipeline().counters().accepted();

        let ack = |text: &'static str| {
            let mem = &mem;
            async move {
                mem.derive_async_as(&agent(), &[(text, Observation)], &ParentOf::none(), None)
                    .await
            }
        };
        for (text, to) in [(O1_REVERSED, o1), (O2_NAME, o2), (REVERSED, o3)] {
            let err = ack(text).await.unwrap_err();
            let (_, target, stored_as) = name_order(&err);
            assert_eq!((target, stored_as), (to, None), "{r:?} {text:?}");
            let sync = derive(&mem, &[(text, Observation)], &[]).await.unwrap_err();
            assert_eq!(name_order(&sync).1, to, "{r:?} {text:?}");
        }
        assert_eq!(mem.graph.read().snapshot(), before, "nothing was written");
        assert_eq!(mem.pipeline().counters().accepted(), accepted);

        match r {
            Rig::Canonical => {
                let err = ack(RESTATED).await.unwrap_err();
                assert!(
                    matches!(&err, LamboError::Store(e) if e.is_input_refusal()),
                    "a repeat, {err}"
                );
                assert_eq!(mem.graph.read().snapshot(), before, "nothing was written");
                assert_eq!(mem.pipeline().counters().accepted(), accepted);
            }
            Rig::Hybrid | Rig::HybridNoVectors => {
                let answer = settle(&mem, ack(RESTATED).await.unwrap().receipt).await;
                assert_eq!(answer.tag(), "applied", "{r:?}");
                let g = mem.graph.read();
                assert_eq!(
                    g.concepts().count(),
                    3,
                    "{r:?}: folded into the named Observation"
                );
                let derives = g
                    .edges()
                    .filter(|e| e.edge_type == EdgeType::Derives && e.target == o3)
                    .count();
                assert!(derives >= 2, "{r:?}: re-derived onto it");
            }
        }
        mem.close().await.unwrap();
    }
}

/// What a call may match among its own writes is what it created, never
/// what it only matched: a stored Observation reached through its durable
/// name is not found again by its own text, by a later concept or by a
/// `parent_of` end. Sync and hybrid agree.
#[tokio::test]
async fn a_stored_observation_matched_by_name_is_not_matched_by_its_text() {
    const O: &str = "disk fills during compaction";
    const NAME: &str = "compaction space note";
    for r in RIGS {
        let mem = rig(r, "order-call-set").await;
        let o = named(&mem, O, Observation, NAME).await;
        // The name's own words, as a label, reach O (as a sentence they are
        // refused, #402); O's own content, as a Logic, is new.
        let err = derive(&mem, &[(NAME, Logic), (O, Logic)], &[])
            .await
            .unwrap_err();
        assert_eq!(name_order(&err).1, o, "{r:?}");
        let out = derive(&mem, &[(NAME, Entity), (O, Logic)], &[])
            .await
            .unwrap();
        assert_eq!(out.matched, vec![o], "{r:?}: the name's words are O");
        assert_eq!(out.created.len(), 1, "{r:?}: O's content is a new Logic");
        let logic = out.created[0];
        assert_ne!(logic, o);
        assert_eq!(kind_of(&mem, logic), Logic);

        // Separately, as a `parent_of` end beside the name's words.
        let mem2 = rig(r, "order-call-set-end").await;
        let o = named(&mem2, O, Observation, NAME).await;
        let out = derive(&mem2, &[(NAME, Entity)], &[("compaction doc", O)])
            .await
            .unwrap();
        assert_eq!(out.created.len(), 2, "{r:?}: the doc and a new end");
        let ends = with_content(&mem2, O);
        assert_eq!(ends.len(), 2, "{r:?}: the end is not O");
        let end = *ends.iter().find(|id| **id != o).unwrap();
        let doc = with_content(&mem2, "compaction doc")[0];
        assert!(edge(&mem2, doc, end, EdgeType::Hierarchical), "{r:?}");
        assert!(!edge(&mem2, doc, o, EdgeType::Hierarchical), "{r:?}");
        for m in [&mem, &mem2] {
            m.graph.read().assert_invariants().unwrap();
        }
        mem.close().await.unwrap();
        mem2.close().await.unwrap();
    }
}

/// The reverse of a statement named by its own words is refused, as a Logic,
/// a Constraint and an Observation, on the synchronous call and at the
/// asynchronous ack, in every rig: `ReferenceField::Name` with `NameOrder`
/// holding the name, the target and `stored_as: None`. Nothing is written:
/// no node, edge, name, interaction or queued job. The same when the name's
/// target has other text, for the name's own words too (#402), and when the
/// name is the reverse of its statement (the issue's two commands).
#[tokio::test]
async fn a_sentence_that_reaches_a_name_in_another_order_is_refused_before_anything_is_written() {
    const LEASE: &str = "writes go through the lease holder";
    for r in RIGS {
        let mem = rig(r, "order-name-refused").await;
        let ruling = named(&mem, STORE, Logic, OWN_WORDS).await;
        let lease = named(&mem, LEASE, Logic, "writer-lease").await;
        // #402: a name spelled in the reverse order of its statement.
        const RETRY: &str = "retry before failover";
        let retry = named(&mem, RETRY, Logic, "failover-before-retry").await;
        let before = mem.graph.read().snapshot();
        let accepted = mem.pipeline().counters().accepted();
        for (text, target, name) in [
            (REVERSED, ruling, OWN_WORDS),
            // A harmless reordering of a name on a concept with other text:
            // a cost of the rule, and the message does not call it reversed.
            ("lease of the writer", lease, "writer-lease"),
            // The name's own words, which the name took before #402.
            ("writer-lease", lease, "writer-lease"),
            ("Writer lease", lease, "writer-lease"),
            ("failover before retry", retry, "failover-before-retry"),
        ] {
            for kind in [Logic, Constraint, Observation] {
                let sync = derive(&mem, &[(text, kind)], &[]).await.unwrap_err();
                let ack = mem
                    .derive_async_as(&agent(), &[(text, kind)], &ParentOf::none(), None)
                    .await
                    .unwrap_err();
                for err in [&sync, &ack] {
                    let (shown, to, stored_as) = name_order(err);
                    assert_eq!((to, stored_as), (target, None), "{r:?} {text:?} {kind:?}");
                    assert!(shown.contains(name), "{shown}");
                    let message = err.to_string();
                    assert!(message.contains("nothing was written"), "{message}");
                    assert!(!message.contains("reversed"), "{message}");
                    assert!(message.contains("cannot be stored"), "{message}");
                    assert!(!message.contains("word order of the name"), "{message}");
                }
                assert_eq!(
                    mem.graph.read().snapshot(),
                    before,
                    "{r:?} {text:?} {kind:?}: byte for byte as before"
                );
                assert_eq!(mem.pipeline().counters().accepted(), accepted);
            }
        }
        mem.close().await.unwrap();
    }
}

/// What the name rule never refuses, each matching the target and creating
/// nothing for that text: the target's own content; a restatement of the
/// target in its order, which the name's words are here; the reversed text
/// declared as an Entity and as a Resource; the reversed text as an
/// undeclared `parent_of` end. The name's words are taken because they are
/// the target's order, not because they are the name's: on a target with
/// other text they are refused
/// (`a_sentence_that_reaches_a_name_in_another_order_is_refused_before_anything_is_written`).
#[tokio::test]
async fn texts_the_name_rule_takes_are_the_target_and_create_nothing() {
    for r in RIGS {
        let mem = rig(r, "order-name-taken").await;
        let ruling = named(&mem, STORE, Logic, OWN_WORDS).await;
        for (text, kind) in [
            ("store depends embedder", Logic),
            (STORE, Logic),
            (RESTATED, Logic),
            (RESTATED, Constraint),
            (REVERSED, Entity),
            (REVERSED, Resource),
        ] {
            let out = derive(&mem, &[(text, kind)], &[]).await.unwrap();
            assert_eq!(
                (out.created.len(), out.matched),
                (0, vec![ruling]),
                "{r:?} {text:?} {kind:?}"
            );
            let answer = derive_async(&mem, &[(text, kind)], &[]).await.unwrap();
            assert_eq!(answer.tag(), "applied", "{r:?} {text:?} {kind:?}");
        }
        let out = derive(&mem, &[], &[("dependency notes", REVERSED)])
            .await
            .unwrap();
        assert_eq!(out.created.len(), 1, "{r:?}: only the parent is new");
        let doc = with_content(&mem, "dependency notes")[0];
        assert!(edge(&mem, doc, ruling, EdgeType::Hierarchical), "{r:?}");
        assert_eq!(with_key_of(&mem, STORE), vec![ruling], "{r:?}");
        mem.close().await.unwrap();
    }
}

/// Around the named ruling: a reversed content reference still resolves to
/// it through the name leg (a documented gap: references are asked as
/// labels); a retract by the reversed text reaches it; and deriving the
/// reverse `against` it is refused by the name rule, before the
/// self-reference check is reached.
#[tokio::test]
async fn references_and_retract_reach_the_named_ruling_and_the_reverse_against_it_is_refused() {
    for r in RIGS {
        let mem = rig(r, "order-name-references").await;
        let ruling = named(&mem, STORE, Logic, OWN_WORDS).await;
        let out = mem
            .derive_cited_as(
                &agent(),
                &[("a decision resting on it", Logic)],
                &ParentOf::none(),
                &[cite("a decision resting on it", &[REVERSED])],
            )
            .await
            .unwrap();
        assert!(
            edge(&mem, out.created[0], ruling, EdgeType::Dependency),
            "{r:?}"
        );
        let report = mem.retract(REVERSED, DryRun::Yes).await.unwrap();
        assert_eq!(report.target, ruling, "{r:?}");

        let against = ConceptCitations {
            name: None,
            content: REVERSED.to_string(),
            depends_on: Vec::new(),
            against: vec![format::short_id(ruling)],
        };
        let err = mem
            .derive_cited_async_as(
                &agent(),
                &[(REVERSED, Logic)],
                &ParentOf::none(),
                &[against],
                None,
            )
            .await
            .unwrap_err();
        assert_eq!(name_order(&err).1, ruling, "{r:?}: not a self reference");
        mem.close().await.unwrap();
    }
}

/// Retract never picks between a concept the text's key reaches and one
/// whose exact content the text is, nor between two Observations with one
/// content: each is refused, listing both, and the id settles it.
#[tokio::test]
async fn retract_refuses_a_text_that_is_an_observations_content_too() {
    for r in RIGS {
        let mem = rig(r, "order-retract-observation").await;
        let entity = stored(&mem, "schema user", Entity).await;
        let noted = stored(&mem, "user schema", Observation).await;
        // The Entity answers by key and the Observation by content.
        for dry_run in [DryRun::Yes, DryRun::No] {
            let err = mem.retract("user schema", dry_run).await.unwrap_err();
            assert_eq!(
                ambiguous(&err, ReferenceField::RetractTarget),
                sorted(vec![entity, noted]),
                "{r:?}"
            );
        }
        // Only the Entity answers to its own words, or to a spelling that is
        // no concept's content.
        for text in ["schema user", "User Schemas"] {
            let report = mem.retract(text, DryRun::Yes).await.unwrap();
            assert_eq!(report.target, entity, "{r:?}: {text}");
        }

        // One content twice, as an Observation and as another concept.
        let logic = stored(&mem, "the disk filled at noon", Logic).await;
        let same = {
            let mut g = mem.graph.write();
            let origin = *g.temporal_chain().last().unwrap();
            let mut copy = match g.node(logic) {
                Some(Node::Concept(c)) => c.clone(),
                other => panic!("{other:?}"),
            };
            copy.id = NodeId::new();
            copy.concept_type = Observation;
            let id = copy.id;
            g.insert_concept(copy, origin).unwrap();
            id
        };
        let err = mem
            .retract("the disk filled at noon", DryRun::No)
            .await
            .unwrap_err();
        assert_eq!(
            ambiguous(&err, ReferenceField::RetractTarget),
            sorted(vec![logic, same]),
            "{r:?}"
        );
        // And as two Observations, once the Logic is gone by its id.
        mem.retract(&logic.0.to_string(), DryRun::No).await.unwrap();
        let report = mem
            .retract("the disk filled at noon", DryRun::Yes)
            .await
            .unwrap();
        assert_eq!(report.target, same, "{r:?}");
        let twin = {
            let mut g = mem.graph.write();
            let origin = *g.temporal_chain().last().unwrap();
            let mut copy = match g.node(same) {
                Some(Node::Concept(c)) => c.clone(),
                other => panic!("{other:?}"),
            };
            copy.id = NodeId::new();
            let id = copy.id;
            g.insert_concept(copy, origin).unwrap();
            id
        };
        let err = mem
            .retract("the disk filled at noon", DryRun::No)
            .await
            .unwrap_err();
        assert_eq!(
            ambiguous(&err, ReferenceField::RetractTarget),
            sorted(vec![same, twin]),
            "{r:?}"
        );
        assert!(mem.graph.read().node(same).is_some(), "{r:?}");
        mem.close().await.unwrap();
    }
}

/// The kind of a reference refusal on `field`.
pub(super) fn refusal_kind(err: &LamboError, field: ReferenceField) -> &ReferenceRefusalKind {
    match err {
        LamboError::Reference(r) => {
            assert_eq!(r.field, field, "{err}");
            &r.kind
        }
        other => panic!("expected a reference refusal, got {other:?}"),
    }
}

/// The candidate ids of an `Ambiguous` refusal on `field`, sorted.
pub(super) fn ambiguous(err: &LamboError, field: ReferenceField) -> Vec<NodeId> {
    match refusal_kind(err, field) {
        ReferenceRefusalKind::Ambiguous { candidates } => {
            let mut ids: Vec<NodeId> = candidates.iter().map(|c| c.node).collect();
            ids.sort_by_key(|n| n.0);
            ids
        }
        other => panic!("expected Ambiguous, got {other:?}"),
    }
}

pub(super) fn sorted(mut ids: Vec<NodeId>) -> Vec<NodeId> {
    ids.sort_by_key(|n| n.0);
    ids
}

/// A content reference and a retract target are asked as labels (Lean
/// `Statement.resolveRef_iff`, `ref_two_candidates`). With no name in play:
/// a reversed reference to a `Logic` is missing and a restatement in its
/// order reaches it; an `Entity` is reached in any order; a label beside a
/// statement in the reference's order is ambiguous. Retract takes the same
/// candidates and never picks between two, unless one has the text as its
/// exact content.
#[tokio::test]
async fn references_and_retract_read_a_statements_word_order() {
    for r in RIGS {
        let mem = rig(r, "order-references").await;
        let ruling = stored(&mem, STORE, Logic).await;
        let citing = |text: &'static str, reference: &'static str| {
            let mem = &mem;
            async move {
                mem.derive_cited_as(
                    &agent(),
                    &[(text, Logic)],
                    &ParentOf::none(),
                    &[cite(text, &[reference])],
                )
                .await
            }
        };

        // A statement: its own order only.
        let err = citing("a decision resting on the reverse", REVERSED)
            .await
            .unwrap_err();
        assert!(
            matches!(
                refusal_kind(&err, ReferenceField::DependsOn),
                ReferenceRefusalKind::Missing
            ),
            "{r:?}: {err}"
        );
        assert!(
            with_content(&mem, "a decision resting on the reverse").is_empty(),
            "{r:?}: a refused call writes nothing"
        );
        let out = citing("a decision resting on it", RESTATED).await.unwrap();
        assert!(
            edge(&mem, out.created[0], ruling, EdgeType::Dependency),
            "{r:?}"
        );
        let report = mem.retract(RESTATED, DryRun::Yes).await.unwrap();
        assert_eq!(report.target, ruling, "{r:?}");
        let err = mem.retract(REVERSED, DryRun::Yes).await.unwrap_err();
        assert!(
            matches!(err, LamboError::Store(StoreError::NotFound(_))),
            "{r:?}: {err}"
        );

        // Both directions stored: each text reaches its own.
        let reverse = stored(&mem, REVERSED, Constraint).await;
        for (text, node) in [(STORE, ruling), (REVERSED, reverse)] {
            let report = mem.retract(text, DryRun::Yes).await.unwrap();
            assert_eq!(report.target, node, "{r:?}: {text}");
        }
        let out = citing("a decision resting on the other", REVERSED)
            .await
            .unwrap();
        assert!(
            edge(&mem, out.created[0], reverse, EdgeType::Dependency)
                && !edge(&mem, out.created[0], ruling, EdgeType::Dependency),
            "{r:?}"
        );

        // A label: any order of its words.
        let entity = stored(&mem, "schema user", Entity).await;
        let out = citing("a decision about the schema", "user schema")
            .await
            .unwrap();
        assert!(
            edge(&mem, out.created[0], entity, EdgeType::Dependency),
            "{r:?}"
        );
        let report = mem.retract("USER schemas", DryRun::Yes).await.unwrap();
        assert_eq!(report.target, entity, "{r:?}");

        // A label beside a statement in the reference's order: two
        // candidates. In the label's order only the label answers.
        let logic = stored(&mem, "user schema", Logic).await;
        assert_ne!(logic, entity, "{r:?}");
        let err = citing("a second decision about the schema", "user schema")
            .await
            .unwrap_err();
        assert_eq!(
            ambiguous(&err, ReferenceField::DependsOn),
            sorted(vec![entity, logic]),
            "{r:?}"
        );
        let out = citing("a third decision about the schema", "schema user")
            .await
            .unwrap();
        assert!(
            edge(&mem, out.created[0], entity, EdgeType::Dependency),
            "{r:?}"
        );
        // Retract: exact content decides between the two; any other
        // spelling in the statement's order is refused, with no scoped path
        // in sight.
        for (text, node) in [("user schema", logic), ("schema user", entity)] {
            let report = mem.retract(text, DryRun::Yes).await.unwrap();
            assert_eq!(report.target, node, "{r:?}: {text}");
        }
        let err = mem.retract("User Schemas", DryRun::Yes).await.unwrap_err();
        assert_eq!(
            ambiguous(&err, ReferenceField::RetractTarget),
            sorted(vec![entity, logic]),
            "{r:?}"
        );
        let before = mem.graph.read().concepts().count();
        let err = mem.retract("User Schemas", DryRun::No).await.unwrap_err();
        assert!(matches!(err, LamboError::Reference(_)), "{r:?}: {err}");
        assert_eq!(mem.graph.read().concepts().count(), before, "{r:?}");
        mem.close().await.unwrap();
    }
}

/// Retract never picks when a durable name answers for a text that is also
/// another concept's exact content. That state needs a legacy synonym row:
/// the Logic `register_user` was written under its row's key, and the name
/// `user-register` was then bound to another ruling.
#[tokio::test]
async fn retract_refuses_a_named_text_that_is_another_concepts_content() {
    for r in RIGS {
        let mem = rig(r, "order-retract-named").await;
        mem.graph
            .write()
            .declare_synonym("register_user", "create_user");
        let first = stored(&mem, "register_user", Logic).await;
        let other = named(
            &mem,
            "users sign up before they post",
            Logic,
            "user-register",
        )
        .await;
        let err = mem.retract("register_user", DryRun::No).await.unwrap_err();
        assert_eq!(
            ambiguous(&err, ReferenceField::RetractTarget),
            sorted(vec![first, other]),
            "{r:?}"
        );
        assert!(mem.graph.read().node(first).is_some(), "{r:?}");
        assert!(mem.graph.read().node(other).is_some(), "{r:?}");
        // The name in another spelling, which is no concept's content,
        // still reaches its target; so does each id.
        let report = mem.retract("Register users", DryRun::Yes).await.unwrap();
        assert_eq!(report.target, other, "{r:?}");
        let report = mem
            .retract(&first.0.to_string(), DryRun::Yes)
            .await
            .unwrap();
        assert_eq!(report.target, first, "{r:?}");
        mem.close().await.unwrap();
    }
}

/// The name rule on the `Memory` surface, where the ack and the background
/// commit are two reads of the graph. Rows `lease rule` and `RULE LEASE`
/// lead onto one ruling and are imported, so the name is one spelling and
/// the other has only its row. One call that declares the reversed
/// statement and then a row's spelling as a Logic, and the same two
/// swapped, is refused whole at the ack, sync and async, in every rig, for
/// either spelling, with nothing written: no row vouches for a sentence
/// (#402). The reverse alone is still a new concept, and each spelling is
/// still the ruling as a label.
#[tokio::test]
async fn a_row_spelling_and_the_reverse_in_one_call_agree_at_the_ack_and_the_commit() {
    for r in RIGS {
        for swapped in [false, true] {
            for spelling in ["lease rule", "RULE LEASE"] {
                let what = format!("{r:?}/swapped={swapped}/{spelling}");
                let first = spelling == "lease rule";
                let mem = rig(r, &format!("order-rows-{swapped}-{first}")).await;
                let ruling = stored(&mem, STORE, Logic).await;
                {
                    let mut g = mem.graph.write();
                    g.declare_synonym("lease rule", STORE);
                    g.declare_synonym("RULE LEASE", STORE);
                    let report = crate::graph::names::upgrade(&mut g, &[]).unwrap();
                    assert_eq!(report.names_migrated, 1, "{what}");
                }
                let before = mem.graph.read().snapshot();
                let accepted = mem.pipeline().counters().accepted();
                let concepts = if swapped {
                    [(spelling, Logic), (REVERSED, Logic)]
                } else {
                    [(REVERSED, Logic), (spelling, Logic)]
                };
                let sync = derive(&mem, &concepts, &[]).await.unwrap_err();
                let ack = mem
                    .derive_async_as(&agent(), &concepts, &ParentOf::none(), None)
                    .await
                    .unwrap_err();
                for err in [&sync, &ack] {
                    let (_, target, stored_as) = name_order(err);
                    assert_eq!((target, stored_as), (ruling, None), "{what}");
                }
                assert_eq!(mem.graph.read().snapshot(), before, "{what}");
                assert_eq!(mem.pipeline().counters().accepted(), accepted, "{what}");

                // The reverse alone is a new concept; the spelling is the
                // ruling as a label, and still refused as a sentence.
                let answer = derive_async(&mem, &[(REVERSED, Logic)], &[]).await.unwrap();
                assert_eq!(answer.tag(), "applied", "{what}: {}", answer.describe());
                let reverse = with_content(&mem, REVERSED);
                assert_eq!(reverse.len(), 1, "{what}");
                assert_eq!(
                    sorted(with_key_of(&mem, STORE)),
                    sorted(vec![ruling, reverse[0]]),
                    "{what}"
                );
                let out = derive(&mem, &[(spelling, Entity)], &[]).await.unwrap();
                assert!(out.created.is_empty(), "{what}");
                assert_eq!(out.matched, vec![ruling], "{what}");
                let err = derive(&mem, &[(spelling, Logic)], &[]).await.unwrap_err();
                assert_eq!(name_order(&err).1, ruling, "{what}");
                assert!(with_content(&mem, spelling).is_empty(), "{what}");
                mem.graph.read().assert_invariants().unwrap();
                mem.close().await.unwrap();
            }
        }
    }
}

/// No spelling of a name counts for a sentence's word order (#402; before
/// it the first spelling did). `declare_name` with a second spelling
/// reports no change and `declare_synonym` accepts it without saying so;
/// neither stores it. The Logic `RULE LEASE` and the Logic `lease rule` are
/// both refused, at the synchronous call and at the ack. Either spelling as
/// a label, and the ruling's own words, still reach the target.
#[tokio::test]
async fn no_spelling_of_a_name_counts_for_word_order() {
    for r in RIGS {
        let mem = rig(r, "order-second-spelling").await;
        let ruling = named(&mem, STORE, Logic, "lease rule").await;
        assert!(!mem.declare_name("RULE LEASE", ruling).unwrap(), "{r:?}");
        mem.declare_synonym("RULE LEASE", STORE).unwrap();
        assert_eq!(
            mem.graph.read().display_names(ruling),
            vec!["lease rule".to_string()],
            "{r:?}: the first spelling is the one kept"
        );
        let before = mem.graph.read().snapshot();
        for (text, kind) in [
            ("RULE LEASE", Logic),
            ("lease rule", Logic),
            ("Lease rules", Constraint),
        ] {
            let sync = derive(&mem, &[(text, kind)], &[]).await.unwrap_err();
            let ack = mem
                .derive_async_as(&agent(), &[(text, kind)], &ParentOf::none(), None)
                .await
                .unwrap_err();
            for err in [sync, ack] {
                let (name, target, stored_as) = name_order(&err);
                assert_eq!(
                    (name.as_str(), target, stored_as),
                    ("\"lease rule\"", ruling, None),
                    "{r:?} {text}"
                );
            }
        }
        assert_eq!(mem.graph.read().snapshot(), before, "{r:?}");
        for (text, kind) in [
            ("lease rule", Entity),
            ("RULE LEASE", Entity),
            ("RULE LEASE", Resource),
            (RESTATED, Logic),
        ] {
            let out = derive(&mem, &[(text, kind)], &[]).await.unwrap();
            assert!(out.created.is_empty(), "{r:?}: {text} {kind:?}");
            assert_eq!(out.matched, vec![ruling], "{r:?}: {text} {kind:?}");
        }
        mem.close().await.unwrap();
    }
}

/// A legacy synonym row onto a named statement: the row's text reaches the
/// name by the row's key. Declared as a sentence it is refused at the ack,
/// sync and async, with the typed refusal and nothing written (#402; the
/// row made it the target before). As a label it is the target: declared
/// `entity`, and as `record_action`'s action and `depends_on` text. Nothing
/// is created for that text. The same when the name's target has other
/// text, which before #375 ended in an invariant error.
#[tokio::test]
async fn a_synonym_onto_a_named_statement_is_refused_as_a_sentence_and_reached_as_a_label() {
    for r in RIGS {
        for target_text in ["create_user", "signup ruling"] {
            let what = format!("{r:?}/{target_text}");
            let mem = rig(r, &format!("order-synonym-named-{}", target_text.len())).await;
            let target = named(&mem, target_text, Logic, "create-user").await;
            mem.graph
                .write()
                .declare_synonym("register_user", "create_user");
            let before = mem.graph.read().snapshot();
            let accepted = mem.pipeline().counters().accepted();
            for kind in [Logic, Constraint, Observation] {
                let sync = derive(&mem, &[("register_user", kind)], &[])
                    .await
                    .unwrap_err();
                let ack = mem
                    .derive_async_as(
                        &agent(),
                        &[("register_user", kind)],
                        &ParentOf::none(),
                        None,
                    )
                    .await
                    .unwrap_err();
                for err in [&sync, &ack] {
                    let (_, to, stored_as) = name_order(err);
                    assert_eq!((to, stored_as), (target, None), "{what} {kind:?}");
                }
            }
            assert_eq!(mem.graph.read().snapshot(), before, "{what}");
            assert_eq!(mem.pipeline().counters().accepted(), accepted, "{what}");
            let answer = derive_async(&mem, &[("register_user", Entity)], &[])
                .await
                .unwrap();
            assert_eq!(answer.tag(), "applied", "{what}: {}", answer.describe());
            let out = derive(&mem, &[("register_user", Resource)], &[])
                .await
                .unwrap();
            assert_eq!(
                (out.created.len(), &out.matched),
                (0, &vec![target]),
                "{what}"
            );
            assert!(with_content(&mem, "register_user").is_empty(), "{what}");

            let action = Action {
                repo_scope: None,
                event_time: None,
                action: "shipped the signup form",
                produces: &[],
                modifies: &[],
                depends_on: &["register_user"],
            };
            let out = mem.record_action_as(&agent(), &action).unwrap();
            assert!(
                edge(&mem, out.action_node, target, EdgeType::Dependency),
                "{what}"
            );
            let action = Action {
                repo_scope: None,
                event_time: None,
                action: "register_user",
                produces: &["a signup form"],
                modifies: &[],
                depends_on: &[],
            };
            // #385: an action's text is a sentence, refused as one.
            let err = mem.record_action_as(&agent(), &action).unwrap_err();
            assert!(
                matches!(
                    refusal_kind(&err, ReferenceField::ActionText),
                    ReferenceRefusalKind::NameOrder { .. }
                ),
                "{what}: {err}"
            );
            mem.record_action_async_as(&agent(), &action)
                .await
                .expect_err("refused before a receipt exists");
            assert!(with_content(&mem, "register_user").is_empty(), "{what}");
            mem.graph.read().assert_invariants().unwrap();
            mem.close().await.unwrap();
        }
    }
}

/// The concepts and the `parent_of` pairs of one call.
type Declared<'a> = (&'a [(&'a str, ConceptType)], &'a [(&'a str, &'a str)]);

/// One call that declares a statement, names it by its own words and also
/// declares its reverse is refused at the ack, sync and async, with nothing
/// written: the reverse would be created and the name could then not bind.
/// The same when the reverse is only a `parent_of` end. Once both directions
/// are stored, a name equal to their key is taken.
#[tokio::test]
async fn a_name_and_another_new_concept_with_its_key_in_one_call_are_refused_at_the_ack() {
    for r in RIGS {
        let mem = rig(r, "order-name-and-reverse").await;
        let before = mem.graph.read().snapshot();
        let declared: [Declared; 3] = [
            (&[(STORE, Logic), (REVERSED, Logic)], &[]),
            (&[(REVERSED, Observation), (STORE, Logic)], &[]),
            (&[(STORE, Logic)], &[("dependency notes", REVERSED)]),
        ];
        for (concepts, pairs) in declared {
            let citations = [naming(STORE, OWN_WORDS)];
            let sync = mem
                .derive_cited_as(&agent(), concepts, &ParentOf::from_pairs(pairs), &citations)
                .await
                .unwrap_err();
            let ack = mem
                .derive_cited_async_as(
                    &agent(),
                    concepts,
                    &ParentOf::from_pairs(pairs),
                    &citations,
                    None,
                )
                .await
                .unwrap_err();
            for err in [sync, ack] {
                let LamboError::Reference(refusal) = &err else {
                    panic!("{r:?}: {err}")
                };
                assert_eq!(refusal.field, ReferenceField::Name, "{err}");
                assert!(
                    matches!(refusal.kind, ReferenceRefusalKind::InvalidName { .. }),
                    "{err}"
                );
                assert!(err.to_string().contains("embedder depends"), "{err}");
            }
            assert_eq!(mem.graph.read().snapshot(), before, "{r:?}");
        }
        // The name alone binds; with the reverse stored first it is taken.
        let first = stored(&mem, STORE, Logic).await;
        stored(&mem, REVERSED, Logic).await;
        let err = mem.declare_name(OWN_WORDS, first).unwrap_err();
        let LamboError::Reference(refusal) = &err else {
            panic!("{err}")
        };
        assert!(
            matches!(refusal.kind, ReferenceRefusalKind::NameTaken { .. }),
            "{r:?}: {err}"
        );
        mem.close().await.unwrap();
    }
}

/// One name for two reversed statements in one call is refused at the ack:
/// they are two concepts although they share a key.
#[tokio::test]
async fn one_name_for_two_reversed_statements_is_refused_at_the_ack() {
    for r in RIGS {
        let mem = rig(r, "order-one-name-two").await;
        let before = mem.graph.read().snapshot();
        let err = mem
            .derive_cited_async_as(
                &agent(),
                &[(STORE, Logic), (REVERSED, Logic)],
                &ParentOf::none(),
                &[
                    naming(STORE, "dependency-direction"),
                    naming(REVERSED, "dependency-direction"),
                ],
                None,
            )
            .await
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("one name cannot name two concepts"),
            "{r:?}: {err}"
        );
        assert_eq!(mem.graph.read().snapshot(), before, "{r:?}");
        // Two spellings of one statement may share the name.
        let answer = settle(
            &mem,
            mem.derive_cited_async_as(
                &agent(),
                &[(STORE, Logic), (RESTATED, Logic)],
                &ParentOf::none(),
                &[
                    naming(STORE, "dependency-direction"),
                    naming(RESTATED, "dependency-direction"),
                ],
                None,
            )
            .await
            .unwrap()
            .receipt,
        )
        .await;
        assert_eq!(answer.tag(), "applied", "{r:?}: {}", answer.describe());
        mem.close().await.unwrap();
    }
}

/// The pre-pass compares planned concepts, not keys. A `parent_of` pair
/// between two reversed statements is accepted; so is a chain through them
/// that a key comparison took for a cycle; and under `Canonical` a child of
/// one statement refuses the other as a second parent.
#[tokio::test]
async fn the_pre_pass_tells_reversed_statements_apart() {
    for r in RIGS {
        let mem = rig(r, "order-pre-pass").await;
        let both = [(STORE, Logic), (REVERSED, Logic)];
        // (L1, Z), (Z, L2): one end by key, and then a cycle that is not.
        let answer = derive_async(&mem, &both, &[(STORE, "middle"), ("middle", REVERSED)])
            .await
            .unwrap();
        assert_eq!(answer.tag(), "applied", "{r:?}: {}", answer.describe());
        let l1 = with_content(&mem, STORE)[0];
        let l2 = with_content(&mem, REVERSED)[0];
        let middle = with_content(&mem, "middle")[0];
        assert!(edge(&mem, l1, middle, EdgeType::Hierarchical), "{r:?}");
        assert!(edge(&mem, middle, l2, EdgeType::Hierarchical), "{r:?}");
        mem.close().await.unwrap();

        let mem = rig(r, "order-pre-pass-pair").await;
        for asynchronous in [false, true] {
            // Both new on the first pass, both stored on the second.
            if asynchronous {
                let answer = derive_async(&mem, &both, &[(STORE, REVERSED)])
                    .await
                    .unwrap();
                assert_eq!(answer.tag(), "applied", "{r:?}: {}", answer.describe());
            } else {
                derive(&mem, &both, &[(STORE, REVERSED)]).await.unwrap();
            }
        }
        let l1 = with_content(&mem, STORE)[0];
        let l2 = with_content(&mem, REVERSED)[0];
        assert!(edge(&mem, l1, l2, EdgeType::Hierarchical), "{r:?}");
        // The same statement twice is still one concept and a self-loop.
        let err = mem
            .derive_async_as(
                &agent(),
                &[],
                &ParentOf::from_pairs(&[(STORE, RESTATED)]),
                None,
            )
            .await
            .unwrap_err();
        assert!(
            matches!(&err, LamboError::Store(e) if e.is_input_refusal()),
            "{r:?}: {err}"
        );

        // A child of L1 (here L2 itself has one: L1). A second parent, the
        // reverse of a new statement's twin, is refused under Canonical.
        derive(&mem, &[], &[(STORE, "a child")]).await.unwrap();
        let second = mem
            .derive_async_as(
                &agent(),
                &[],
                &ParentOf::from_pairs(&[(REVERSED, "a child")]),
                None,
            )
            .await;
        match r {
            Rig::Canonical => {
                let err = second.unwrap_err();
                assert!(
                    err.to_string().contains("second Hierarchical parent"),
                    "{err}"
                );
                // Both parents have one canonical key, so the refusal tells
                // them apart by their text and the stored ones by id.
                for (text, id) in [(STORE, l1), (REVERSED, l2)] {
                    assert!(
                        err.to_string()
                            .contains(&format!("{text:?} (concept {id})")),
                        "{err}"
                    );
                }
                // The same parent again is a reinforcement, not a second.
                derive(&mem, &[], &[(RESTATED, "a child")]).await.unwrap();
            }
            Rig::Hybrid | Rig::HybridNoVectors => {
                // Hybrid's pre-pass has never checked for a second parent.
                let answer = settle(&mem, second.unwrap().receipt).await;
                assert_eq!(answer.tag(), "applied", "{r:?}");
            }
        }
        mem.close().await.unwrap();
    }
}

/// Every declared concept is looked at before the ack, on every call: a
/// Hybrid call on a store without vector search, with no `parent_of`,
/// citations or name, used to learn of a refusal only from its receipt.
/// The reversed text of a named statement and a stopword-only concept are
/// both refused with no receipt.
#[tokio::test]
async fn hybrid_without_vector_search_refuses_at_the_ack_with_no_receipt() {
    let mem = rig(Rig::HybridNoVectors, "order-ack-no-vectors").await;
    named(&mem, STORE, Logic, OWN_WORDS).await;
    let before = mem.graph.read().snapshot();
    let accepted = mem.pipeline().counters().accepted();
    let err = mem
        .derive_async_as(&agent(), &[(REVERSED, Logic)], &ParentOf::none(), None)
        .await
        .unwrap_err();
    name_order(&err);
    let err = mem
        .derive_async_as(&agent(), &[("the of", Entity)], &ParentOf::none(), None)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("empty key"), "{err}");
    assert_eq!(mem.graph.read().snapshot(), before);
    assert_eq!(
        mem.pipeline().counters().accepted(),
        accepted,
        "no job was queued, so no receipt exists"
    );
    mem.close().await.unwrap();
}

/// The ack and the commit agree. A name bound after the ack makes the acked
/// text a sentence that reaches the name in another order: the commit
/// refuses it with the same typed refusal and the receipt settles `failed`,
/// with nothing written for it, in the session and at a replay, where the
/// intents queued behind it still apply. One of the queued texts is the
/// name's own words on a ruling in other words, which a build before #402
/// accepted at its ack and would have applied: it settles `failed` too.
#[tokio::test]
async fn a_refused_text_settles_failed_at_the_commit_and_does_not_stop_a_replay() {
    let inner = Arc::new(MemoryStore::new());
    let session = "order-replay";
    let mem0 = memory_with(
        Arc::new(VectorSearchable(inner.clone())),
        session,
        MatchStrategy::Hybrid,
        Arc::new(FixtureEmbedder::new()),
    )
    .await;
    let ruling = stored(&mem0, STORE, Logic).await;
    let gone = named(
        &mem0,
        "the lease expires after a minute",
        Logic,
        "lease-ttl",
    )
    .await;
    mem0.close().await.unwrap();

    // Session 1 acks writes that cannot apply (the embedder is held), then
    // binds the name and removes a named target, and closes.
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
    let mut receipts = Vec::new();
    for concepts in [
        // Accepted at the ack: no name holds its key yet, so it is a second
        // concept. Refused at the commit, once the name is bound.
        [(REVERSED, Logic), ("beside the refused text", Entity)],
        // Accepted at the ack as a new concept, and what a build before
        // #402 queued and applied: the words of a name that is then bound
        // to a ruling in other words. Refused at the commit.
        [
            ("embedder ruling", Logic),
            ("beside the old rule's text", Entity),
        ],
        // Accepted at the ack: a label with the name's words. Its target is
        // then removed, so the commit refuses it as retired.
        [("lease ttl", Entity), ("beside the retired name", Entity)],
        [("a later fact", Entity), ("and another", Entity)],
    ] {
        let s = mem1
            .derive_async_as(&agent(), &concepts, &ParentOf::none(), None)
            .await
            .expect("ack");
        receipts.push(s.receipt);
    }
    // The first write has planned and is embedding: what follows happens
    // between its ack and its commit.
    wait_entered(&entered).await;
    assert!(mem1.declare_name(OWN_WORDS, ruling).unwrap());
    assert!(mem1.declare_name("embedder ruling", ruling).unwrap());
    mem1.retract("the lease expires after a minute", DryRun::No)
        .await
        .unwrap();
    mem1.close().await.unwrap();
    assert_eq!(mem1.pipeline().counters().deferred(), 4);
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
        ["failed", "failed", "failed", "applied_after_restart"]
    );
    for (answer, name) in [(&answers[0], OWN_WORDS), (&answers[1], "embedder ruling")] {
        let shown = answer.describe();
        assert!(shown.contains("reaches the durable name"), "{shown}");
        assert!(shown.contains(name), "{shown}");
        assert!(shown.contains("nothing was written"), "{shown}");
    }
    assert_eq!(with_key_of(&mem2, STORE), vec![ruling]);
    assert!(with_key_of(&mem2, "embedder ruling").is_empty());
    for unwritten in [
        "beside the refused text",
        "beside the old rule's text",
        "beside the retired name",
    ] {
        assert!(with_content(&mem2, unwritten).is_empty(), "{unwritten}");
    }
    assert_eq!(with_content(&mem2, "a later fact").len(), 1);
    let _ = gone;
    mem2.close().await.unwrap();

    // In one session: the same refusal at the commit settles `failed`. The
    // embedder is held so the name is bound between the ack and the commit.
    let (tx, rx) = tokio::sync::watch::channel(true);
    let entered = Arc::new(AtomicUsize::new(0));
    let mem = memory_with(
        Arc::new(VectorSearchable(Arc::new(MemoryStore::new()))),
        "order-commit",
        MatchStrategy::Hybrid,
        Arc::new(GatedEmbedder {
            inner: FixtureEmbedder::new(),
            hold: rx,
            entered: entered.clone(),
        }),
    )
    .await;
    tx.send(false).unwrap();
    let ruling = stored(&mem, STORE, Logic).await;
    tx.send(true).unwrap();
    let s = mem
        .derive_async_as(&agent(), &[(REVERSED, Logic)], &ParentOf::none(), None)
        .await
        .expect("ack");
    wait_entered(&entered).await;
    assert!(mem.declare_name(OWN_WORDS, ruling).unwrap());
    tx.send(false).unwrap();
    let answer = settle(&mem, s.receipt).await;
    assert_eq!(answer.tag(), "failed", "{}", answer.describe());
    assert!(
        answer.describe().contains("reaches the durable name"),
        "{}",
        answer.describe()
    );
    assert_eq!(with_key_of(&mem, STORE), vec![ruling]);
    mem.graph.read().assert_invariants().unwrap();
    mem.close().await.unwrap();
}

/// A synchronous write refused for its input leaves nothing behind, not even
/// the interaction it would have opened: `derive` runs its strategy's whole
/// pre-pass first, as the asynchronous ack does, and `record_action` plans
/// first.
#[tokio::test]
async fn a_refused_synchronous_write_leaves_no_interaction() {
    for r in RIGS {
        let mem = rig(r, "order-sync-refusals").await;
        derive(&mem, &[], &[("a doc", "a section")]).await.unwrap();
        stored(&mem, "the disk filled at noon", Observation).await;
        let before = mem.graph.read().snapshot();

        type Concepts = &'static [(&'static str, ConceptType)];
        type Pairs = &'static [(&'static str, &'static str)];
        let refused: [(Concepts, Pairs); 4] = [
            // A reflexive pair, two spellings of one concept, a pair that
            // would close a cycle, and a text with no key.
            (&[], &[("a doc", "a doc")]),
            (&[(STORE, Logic)], &[(STORE, RESTATED)]),
            (&[], &[("a section", "a doc")]),
            (&[("the of", Logic)], &[]),
        ];
        for (concepts, pairs) in refused {
            derive(&mem, concepts, pairs).await.unwrap_err();
            assert_eq!(mem.graph.read().snapshot(), before, "{r:?}: {pairs:?}");
        }
        // Under a repository scope, an end that is a declared concept in
        // another spelling: refused before the ack too.
        let scoped = ParentOf::from_pairs(&[("src/main.rs", "SRC/main.rs")])
            .with_repo_scope(Some("github.com/x/y"));
        let concepts = [("src/main.rs", Logic)];
        mem.derive_as(&agent(), &concepts, &scoped)
            .await
            .unwrap_err();
        mem.derive_async_as(&agent(), &concepts, &scoped, None)
            .await
            .expect_err("refused before a receipt exists");
        assert_eq!(mem.graph.read().snapshot(), before, "{r:?}");
        // The two checks only `Canonical` makes.
        if r == Rig::Canonical {
            for (concepts, pairs) in [
                (
                    &[("the disk filled at noon", Observation)] as Concepts,
                    &[] as Pairs,
                ),
                (&[], &[("another doc", "a section")]),
            ] {
                derive(&mem, concepts, pairs).await.unwrap_err();
                assert_eq!(mem.graph.read().snapshot(), before, "{pairs:?}");
            }
        }
        // Actions: no key, and an edge from the action to itself.
        for (action, modifies) in [
            ("the of", &["a doc"] as &[&str]),
            ("rebuilt the index", &["rebuilt the index"]),
        ] {
            mem.record_action_as(
                &agent(),
                &Action {
                    repo_scope: None,
                    event_time: None,
                    action,
                    produces: &[],
                    modifies,
                    depends_on: &[],
                },
            )
            .unwrap_err();
            assert_eq!(mem.graph.read().snapshot(), before, "{r:?}: {action}");
        }
        mem.close().await.unwrap();
    }
}

/// Two `record_action` calls whose texts differ only in direction are two
/// `Resource` concepts, each with its own edges (#385): action text is a
/// sentence. Until #385 it was a label, the two were one Resource, and the
/// second action's edge was written on the first action's concept. The
/// rest of #385 is in `memory::tests::action_order`.
#[tokio::test]
async fn two_actions_that_differ_only_in_direction_are_two_resources() {
    for r in RIGS {
        let mem = rig(r, "order-actions").await;
        let act = |text: &'static str, produces: &'static [&'static str]| Action {
            repo_scope: None,
            event_time: None,
            action: text,
            produces,
            modifies: &[],
            depends_on: &[],
        };
        let first = mem
            .record_action_as(
                &agent(),
                &act("moved lease from store to graph", &["lease in graph"]),
            )
            .unwrap();
        let second = mem
            .record_action_as(
                &agent(),
                &act("moved lease from graph to store", &["lease in store"]),
            )
            .unwrap();
        assert_ne!(first.action_node, second.action_node, "{r:?}");
        for out in [&first, &second] {
            assert_eq!(kind_of(&mem, out.action_node), Resource);
            assert_eq!(out.created[0], out.action_node, "{r:?}: a new action");
        }
        let in_graph = with_content(&mem, "lease in graph")[0];
        let in_store = with_content(&mem, "lease in store")[0];
        for (action, own, other) in [
            (first.action_node, in_graph, in_store),
            (second.action_node, in_store, in_graph),
        ] {
            assert!(edge(&mem, action, own, EdgeType::Causal), "{r:?}");
            assert!(
                !edge(&mem, action, other, EdgeType::Causal),
                "{r:?}: no edge of the other action"
            );
        }
        mem.graph.read().assert_invariants().unwrap();
        mem.close().await.unwrap();
    }
}

/// #402, with the issue's two writes: a statement named in the reverse of
/// its own word order, then the reversed statement. The second is refused
/// at the synchronous call and at the ack, in every rig, and adds no
/// concept, edge, reinforcement, interaction or queued job. An unrelated
/// name changes nothing: with no name on its key, the same reversed text is
/// a new concept.
#[tokio::test]
async fn a_name_in_reverse_order_no_longer_folds_the_reversed_statement() {
    const NAME: &str = "embedder-depends-store";
    for r in RIGS {
        let mem = rig(r, "order-issue-402").await;
        let out = mem
            .derive_cited_as(
                &agent(),
                &[(STORE, Logic)],
                &ParentOf::none(),
                &[naming(STORE, NAME)],
            )
            .await
            .unwrap();
        let ruling = out.created[0];
        assert_eq!(mem.graph.read().name_target(NAME), Some(ruling), "{r:?}");
        let before = mem.graph.read().snapshot();
        let accepted = mem.pipeline().counters().accepted();
        for kind in [Logic, Constraint, Observation] {
            let sync = derive(&mem, &[(REVERSED, kind)], &[]).await.unwrap_err();
            let ack = mem
                .derive_async_as(&agent(), &[(REVERSED, kind)], &ParentOf::none(), None)
                .await
                .unwrap_err();
            for err in [&sync, &ack] {
                let (shown, to, stored_as) = name_order(err);
                assert_eq!((to, stored_as), (ruling, None), "{r:?} {kind:?}");
                assert!(shown.contains(NAME), "{shown}");
            }
            assert_eq!(sync.to_string(), ack.to_string(), "{r:?} {kind:?}");
        }
        assert_eq!(
            mem.graph.read().snapshot(),
            before,
            "{r:?}: no concept, edge, reinforcement or interaction"
        );
        assert_eq!(mem.pipeline().counters().accepted(), accepted, "{r:?}");
        mem.close().await.unwrap();

        // The control: the same store with a name on other words.
        let mem = rig(r, "order-issue-402-control").await;
        let ruling = named(&mem, STORE, Logic, "retry-policy").await;
        let out = derive(&mem, &[(REVERSED, Logic)], &[]).await.unwrap();
        assert_eq!(out.created.len(), 1, "{r:?}");
        assert_eq!(
            sorted(with_key_of(&mem, STORE)),
            sorted(vec![ruling, out.created[0]]),
            "{r:?}"
        );
        mem.close().await.unwrap();
    }
}

/// Every way out the name refusal gives works, in every rig, for a Logic
/// and a Constraint: the named concept's text as the refusal quotes it is
/// that concept; a reworded concept cites it in `depends_on` and in
/// `against` by the id the refusal shows, by its full id and by the name in
/// any word order; and a reworded text is a new concept. The refused text
/// itself is refused again when it cites the named concept. A text declared
/// `Observation` is not offered the named concept's text.
#[tokio::test]
async fn every_way_out_of_the_name_refusal_works() {
    const NAME: &str = "embedder-depends-store";
    for r in RIGS {
        for kind in [Logic, Constraint] {
            let what = format!("{r:?} {kind:?}");
            let mem = rig(r, &format!("order-ways-out-{kind:?}")).await;
            let ruling = named(&mem, STORE, Logic, NAME).await;
            let err = derive(&mem, &[(REVERSED, kind)], &[]).await.unwrap_err();
            let LamboError::Reference(refusal) = &err else {
                panic!("{what}: {err}")
            };
            let ReferenceRefusalKind::NameOrder {
                target, own_words, ..
            } = &refusal.kind
            else {
                panic!("{what}: {err}")
            };
            assert_eq!(*own_words, crate::types::OwnWords::Shown, "{what}");
            let message = err.to_string();
            let short = format::short_id(ruling);
            assert!(message.contains(&short), "{message}");

            // To restate: the text between the quotes the refusal shows.
            let offered = target.content.trim_matches('"');
            assert!(
                message.contains(&format!("write it as \"{offered}\"")),
                "{message}"
            );
            let out = derive(&mem, &[(offered, kind)], &[]).await.unwrap();
            assert_eq!(
                (out.created.len(), out.matched),
                (0, vec![ruling]),
                "{what}"
            );

            // To rest on it or contradict it: cite it from a reworded concept.
            let full = ruling.0.to_string();
            for (n, reference) in [
                short.as_str(),
                full.as_str(),
                NAME,
                "store depends embedder",
            ]
            .into_iter()
            .enumerate()
            {
                let resting = format!("width checks follow from the ruling, case {n}");
                let out = mem
                    .derive_cited_as(
                        &agent(),
                        &[(resting.as_str(), kind)],
                        &ParentOf::none(),
                        &[cite(&resting, &[reference])],
                    )
                    .await
                    .unwrap();
                assert!(
                    edge(&mem, out.created[0], ruling, EdgeType::Dependency),
                    "{what} {reference}"
                );
                let opposing = format!("the embedder comes first, not the store, case {n}");
                let out = mem
                    .derive_cited_as(
                        &agent(),
                        &[(opposing.as_str(), kind)],
                        &ParentOf::none(),
                        &[ConceptCitations {
                            name: None,
                            content: opposing.clone(),
                            depends_on: Vec::new(),
                            against: vec![reference.to_string()],
                        }],
                    )
                    .await
                    .unwrap();
                assert!(
                    edge(&mem, out.created[0], ruling, EdgeType::Contradicts),
                    "{what} {reference}"
                );
            }
            assert_eq!(with_key_of(&mem, STORE), vec![ruling], "{what}");

            // The refused text with a citation is still the refused text.
            for (depends_on, against) in [
                (vec![short.clone()], vec![]),
                (vec![], vec![short.clone()]),
                (vec![], vec![NAME.to_string()]),
            ] {
                let cites = ConceptCitations {
                    name: None,
                    content: REVERSED.to_string(),
                    depends_on,
                    against,
                };
                let again = mem
                    .derive_cited_as(&agent(), &[(REVERSED, kind)], &ParentOf::none(), &[cites])
                    .await
                    .unwrap_err();
                assert_eq!(again.to_string(), message, "{what}");
            }

            // An Observation is not offered the text.
            let err = derive(&mem, &[(REVERSED, Observation)], &[])
                .await
                .unwrap_err();
            assert!(!err.to_string().contains("to restate"), "{err}");
            mem.close().await.unwrap();
        }
    }
}

//! #386 on the `Memory` surface: `demote` stores a whole chunk or nothing.
//!
//! A sentence whose key a durable name holds is the named ruling when it is
//! written in the ruling's word order, and refuses the whole call otherwise.
//! A refusal, and a failure in the middle of a chunk, leave nothing behind:
//! not in the graph, the write-behind log, the epoch, the temporal chain,
//! the search index or the store. The plan and the write step have their own
//! tests in `graph::demote`.

use super::statement_order::{memory_with, stored, with_content};
use super::*;
use crate::graph::canonical::canonical_key;
use crate::types::{EdgeType, Node, OwnWords, ReferenceField, ReferenceRefusalKind};
use ConceptType::Logic;

/// The ruling every case names.
const RULING: &str = "the single writer lease";
const NAME: &str = "single-writer-lease";
/// The ruling again, in its own word order.
const OWN_ORDER: &str = "The single writer lease";
/// The ruling's words in another order: the same key, another statement.
const OTHER_ORDER: &str = "The lease of the single writer";

async fn memory(session: &str) -> Memory {
    memory_with(
        Arc::new(MemoryStore::new()),
        session,
        MatchStrategy::Canonical,
        Arc::new(FixtureEmbedder::new()),
    )
    .await
}

/// A memory that holds the ruling under its durable name.
async fn with_ruling(mem: &Memory) -> NodeId {
    let ruling = stored(mem, RULING, Logic).await;
    assert!(mem.declare_name(NAME, ruling).unwrap());
    ruling
}

/// A chunk of these sentences: each ends in a full stop, or each is a line
/// of its own with none, as headings and list items are.
fn chunk(sentences: &[&str], stops: bool) -> String {
    if stops {
        sentences
            .iter()
            .map(|s| format!("{s}."))
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        sentences.join("\n")
    }
}

/// A sentence as `demote` stores it.
fn as_stored(sentence: &str, stops: bool) -> String {
    if stops {
        format!("{sentence}.")
    } else {
        sentence.to_string()
    }
}

/// Everything a refused call must leave as it was.
#[derive(Debug, PartialEq)]
struct State {
    graph: GraphSnapshot,
    log_len: usize,
    epoch: u64,
    chain: Vec<NodeId>,
    /// `(log_depth, flush_depth, node_count, edge_count, concept_count, epoch)`.
    stats: (usize, usize, usize, usize, usize, u64),
    /// What the search index answers for the words of the chunks used here.
    index: Vec<Vec<NodeId>>,
}

fn state(mem: &Memory) -> State {
    let index = [
        "first", "second", "last", "fact", "lease", "writer", "single",
    ]
    .iter()
    .map(|word| {
        let mut ids: Vec<NodeId> = mem
            .index()
            .read()
            .search(word, 100)
            .into_iter()
            .map(|hit| hit.item)
            .collect();
        ids.sort_by_key(|id| id.0);
        ids
    })
    .collect();
    let stats = mem.stats();
    let g = mem.graph.read();
    State {
        graph: g.snapshot(),
        log_len: g.log_len(),
        epoch: g.epoch(),
        chain: g.temporal_chain().to_vec(),
        stats: (
            stats.log_depth,
            stats.flush_depth,
            stats.node_count,
            stats.edge_count,
            stats.concept_count,
            stats.epoch,
        ),
        index,
    }
}

/// The `NameOrder` refusal of one sentence: the name as shown and its target.
fn name_order(err: &LamboError, sentence: &str) -> (String, NodeId) {
    let LamboError::Reference(refusal) = err else {
        panic!("expected a reference refusal, got {err:?}");
    };
    assert_eq!(refusal.field, ReferenceField::DemotedSentence, "{err}");
    // Quoted, and cut like the reference of every other refusal.
    assert_eq!(refusal.reference, crate::types::shown(sentence), "{err}");
    match &refusal.kind {
        ReferenceRefusalKind::NameOrder { name, target, .. } => (name.clone(), target.node),
        other => panic!("expected NameOrder, got {other:?}"),
    }
}

/// A refusal says once that nothing was stored, and says it of the chunk.
fn says_once_that_nothing_was_stored(err: &LamboError) {
    let message = err.to_string();
    assert!(
        message.ends_with("; nothing of the chunk was stored"),
        "{message}"
    );
    assert_eq!(message.matches("nothing").count(), 1, "{message}");
}

/// The 8 hex characters a message shows for a concept.
fn short(id: NodeId) -> String {
    id.0.simple().to_string()[..8].to_string()
}

fn concept(mem: &Memory, id: NodeId) -> crate::types::Concept {
    match mem.graph.read().node(id) {
        Some(Node::Concept(c)) => c.clone(),
        other => panic!("{id} is not a concept: {other:?}"),
    }
}

/// A sentence in another word order than the ruling's refuses the call
/// wherever it stands in the chunk and whether or not the sentences end in
/// full stops, the refusal is typed and says which sentence and which
/// ruling, and nothing of the call remains.
#[tokio::test]
async fn a_refused_sentence_anywhere_in_the_chunk_stores_nothing() {
    for stops in [true, false] {
        for place in 0..3 {
            let what = format!("stops: {stops}, place: {place}");
            let mem = memory(&format!("demote-refused-{stops}-{place}")).await;
            let ruling = with_ruling(&mem).await;
            let mut sentences = vec!["First fact", "Second fact", "Last fact"];
            sentences[place] = OTHER_ORDER;
            let before = state(&mem);

            let err = mem
                .demote(&chunk(&sentences, stops), "chunk-1")
                .expect_err(&what);

            let (name, target) = name_order(&err, &as_stored(OTHER_ORDER, stops));
            assert_eq!((name.as_str(), target), ("\"single-writer-lease\"", ruling));
            let message = err.to_string();
            for part in [
                "demoted sentence",
                "single-writer-lease",
                "reword the sentence",
                "cite that concept",
            ] {
                assert!(message.contains(part), "{what}: {part:?} in {message}");
            }
            says_once_that_nothing_was_stored(&err);
            assert_eq!(state(&mem), before, "{what}");
            mem.graph.read().assert_invariants().unwrap();

            // The chain is whole: the next write stands on it.
            let ids = mem.demote("Another fact.", "chunk-2").unwrap();
            assert_eq!(ids.len(), 1, "{what}");
            mem.graph.read().assert_invariants().unwrap();
            mem.close().await.unwrap();
        }
    }
}

/// The refusal offers the ruling's own words exactly where a `demote` of
/// them is the ruling, and following it then works: the words on a line of
/// their own are the ruling, whatever stands before and after them.
#[tokio::test]
async fn the_refusal_offers_the_rulings_words_only_where_they_are_the_ruling() {
    const LONG: &str = "the single writer lease keeps every other process out of the session \
                        until it expires or its holder gives it back";
    for (at, (ruling_text, name, refused, own_words)) in [
        (RULING, NAME, OTHER_ORDER, OwnWords::Shown),
        // Cut for display: the message shows no text to send.
        (
            LONG,
            LONG,
            "Until it expires or its holder gives it back the single writer lease keeps every \
             other process out of the session",
            OwnWords::Inspect,
        ),
        // The name is not the ruling's words, so they reach no name and
        // would be stored as an Observation of their own.
        (
            "each session has one writer at a time",
            NAME,
            OWN_ORDER,
            OwnWords::No,
        ),
        // `demote` cuts this ruling in two.
        (
            "Renew the lease! One writer holds it",
            "renew the lease! one writer holds it",
            "One writer holds it renew the lease!",
            OwnWords::No,
        ),
        // Here the first half alone is the ruling, and the rest would be
        // stored beside it.
        (
            "One writer holds the lease! The",
            "one writer holds the lease!",
            "Writer one holds the lease!",
            OwnWords::No,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let mem = memory(&format!("demote-own-words-{at}")).await;
        let ruling = stored(&mem, ruling_text, Logic).await;
        assert!(mem.declare_name(name, ruling).unwrap());

        let err = mem
            .demote(&format!("First fact.\n{refused}\nLast fact."), "chunk-1")
            .expect_err(ruling_text);
        assert_eq!(name_order(&err, refused).1, ruling);
        let LamboError::Reference(refusal) = &err else {
            unreachable!()
        };
        let ReferenceRefusalKind::NameOrder { own_words: got, .. } = &refusal.kind else {
            unreachable!()
        };
        assert_eq!(*got, own_words, "{ruling_text:?}");
        let message = err.to_string();
        says_once_that_nothing_was_stored(&err);
        let restate = match own_words {
            OwnWords::Shown => format!(
                "; to restate that concept, write it as {ruling_text:?} on a line of its own; \
                 to say something else, "
            ),
            OwnWords::Inspect => "; to restate that concept, write it exactly as that concept \
                                  is written (inspect that id for the full text) on a line of \
                                  its own; to say something else, "
                .to_string(),
            _ => "; to say something else, ".to_string(),
        };
        assert!(message.contains(&restate), "{message}");
        assert_eq!(
            message.contains("restate"),
            own_words != OwnWords::No,
            "{message}"
        );

        // The ruling's words in the sentence's place, as the message says.
        let ids = mem
            .demote(
                &format!("First fact.\n{ruling_text}\nLast fact."),
                "chunk-2",
            )
            .unwrap();
        assert_eq!(
            ids.len() == 3 && ids[1] == ruling,
            own_words != OwnWords::No,
            "{ruling_text:?}: {ids:?}"
        );
        mem.close().await.unwrap();
    }
}

/// The whole message, with and without the ruling's own words.
#[tokio::test]
async fn the_refusal_reads_as_a_developer_needs_it() {
    let refused = |mem: &Memory| {
        mem.demote("First fact. The lease of the single writer.", "chunk-1")
            .unwrap_err()
            .to_string()
    };

    let mem = memory("demote-message-own-words").await;
    let ruling = with_ruling(&mem).await;
    assert_eq!(
        refused(&mem),
        format!(
            "reference refused: demoted sentence \"The lease of the single writer.\" reaches the \
             durable name \"single-writer-lease\", which belongs to concept {} \"the single \
             writer lease\", and is not written in that concept's word order, so it is not taken \
             as the same statement, and it cannot be stored as a separate concept while the name \
             holds its key; to restate that concept, write it as \"the single writer lease\" on a \
             line of its own; to say something else, reword the sentence; or leave it out of the \
             chunk and cite that concept by its id or name in the write that rests on it; nothing \
             of the chunk was stored",
            short(ruling)
        )
    );
    // Why a line of its own: after a full stop a lowercase word starts no
    // sentence (UAX #29), so in the refused sentence's place these words
    // would run on from the sentence before them.
    let ids = mem
        .demote("First fact. the single writer lease. Last fact.", "chunk-2")
        .unwrap();
    assert_eq!(ids.len(), 2);
    assert!(!ids.contains(&ruling));
    mem.close().await.unwrap();

    let mem = memory("demote-message-no-words").await;
    let ruling = stored(&mem, "each session has one writer at a time", Logic).await;
    assert!(mem.declare_name(NAME, ruling).unwrap());
    assert_eq!(
        refused(&mem),
        format!(
            "reference refused: demoted sentence \"The lease of the single writer.\" reaches the \
             durable name \"single-writer-lease\", which belongs to concept {} \"each session has \
             one writer at a time\", and is not written in that concept's word order, so it is not \
             taken as the same statement, and it cannot be stored as a separate concept while the \
             name holds its key; to say something else, reword the sentence; or leave it out of \
             the chunk and cite that concept by its id or name in the write that rests on it; \
             nothing of the chunk was stored",
            short(ruling)
        )
    );
    mem.close().await.unwrap();
}

/// The sentences are kept, each once, as the content of its concept. The
/// chunk is kept nowhere: not as the prompt text of the call's interaction,
/// not in the graph or the store, and recall does not show it.
#[tokio::test]
async fn the_chunk_itself_is_kept_nowhere() {
    const SENTENCES: [&str; 2] = [
        "Walrus migration is planned.",
        "Nobody has approved the budget.",
    ];
    let chunk = SENTENCES.join(" ");
    let store: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
    let mem = memory_on(store.clone(), "demote-chunk-not-kept").await;
    let ids = mem.demote(&chunk, "chunk-1").unwrap();
    assert_eq!(ids.len(), 2);
    let kept_once = |snapshot: &GraphSnapshot| {
        assert_eq!(snapshot.interactions.len(), 1);
        assert_eq!(snapshot.interactions[0].prompt_text, None);
        let text = serde_json::to_string(snapshot).unwrap();
        for sentence in SENTENCES {
            assert_eq!(text.matches(sentence).count(), 1, "{sentence:?} in {text}");
        }
        assert!(!text.contains(&chunk), "{text}");
    };
    kept_once(&mem.graph.read().snapshot());

    let recalled = mem
        .recall(RecallQuery {
            query: "walrus migration".into(),
            top_k: 5,
            max_tokens: 500,
            traversal_depth: 1,
        })
        .await
        .unwrap();
    assert!(
        recalled.hits.iter().any(|hit| hit.node_id == ids[0]),
        "{recalled:?}"
    );
    let shown = serde_json::to_string(&recalled).unwrap();
    assert!(!shown.contains(&chunk), "{shown}");

    let session = mem.session().clone();
    mem.close().await.unwrap();
    kept_once(&store.load_session(&session).await.unwrap());
}

/// An empty chunk and one of nothing but whitespace are no call at all: no
/// ids, no interaction, no entry in the log.
#[tokio::test]
async fn an_empty_or_blank_chunk_opens_no_interaction() {
    let mem = memory("demote-blank").await;
    with_ruling(&mem).await;
    let before = state(&mem);
    for chunk in ["", "   ", "\n\t \n"] {
        assert_eq!(mem.demote(chunk, "chunk-1").unwrap(), [], "{chunk:?}");
        assert_eq!(state(&mem), before, "{chunk:?}");
    }
    mem.close().await.unwrap();
}

/// A sentence in the ruling's own word order is the ruling: its id stands at
/// the sentence's place, no second concept takes its key, the ruling is
/// written once however often the chunk states it, and the other sentences
/// are stored.
#[tokio::test]
async fn a_sentence_in_the_rulings_own_order_is_the_ruling() {
    for stops in [true, false] {
        let what = format!("stops: {stops}");
        let mem = memory(&format!("demote-held-{stops}")).await;
        let ruling = with_ruling(&mem).await;
        let before = concept(&mem, ruling);
        let key_holders = |mem: &Memory| {
            let key = canonical_key(RULING, |_| None);
            mem.graph
                .read()
                .concepts()
                .filter(|c| c.lookup_key() == key)
                .map(|c| c.id)
                .collect::<Vec<_>>()
        };

        // Quoted once.
        let ids = mem
            .demote(
                &chunk(&["First fact", OWN_ORDER, "Last fact"], stops),
                "chunk-1",
            )
            .expect(&what);
        assert_eq!(ids.len(), 3, "{what}: one id per sentence");
        assert_eq!(ids[1], ruling, "{what}");
        assert_eq!(
            with_content(&mem, &as_stored("First fact", stops)),
            [ids[0]]
        );
        assert_eq!(with_content(&mem, &as_stored("Last fact", stops)), [ids[2]]);
        assert_eq!(key_holders(&mem), [ruling], "{what}");
        assert_eq!(
            concept(&mem, ruling),
            before,
            "{what}: the ruling is as it was"
        );
        assert!(
            !mem.index().read().search("first", 10).is_empty(),
            "{what}: the new sentences are mirrored"
        );

        // Quoted twice, in two spellings: the id twice, one write.
        let ids = mem
            .demote(
                &chunk(
                    &[OWN_ORDER, "Second fact", "The single-writer LEASE"],
                    stops,
                ),
                "chunk-2",
            )
            .expect(&what);
        assert_eq!((ids[0], ids[2]), (ruling, ruling), "{what}");
        assert_ne!(ids[1], ruling, "{what}");
        assert_eq!(key_holders(&mem), [ruling], "{what}");
        {
            let g = mem.graph.read();
            let interaction = *g.temporal_chain().last().unwrap();
            let derives = g
                .edge_between(interaction, ruling, EdgeType::Derives)
                .expect("the ruling is derived from the call's interaction");
            // A fresh edge counts one; a second write would make it two.
            assert_eq!(derives.reinforcements, 1, "{what}: written once");
            g.assert_invariants().unwrap();
        }
        mem.close().await.unwrap();
    }
}

/// A chunk that touches no name: two identical sentences are two concepts,
/// and the call adds one interaction and, per sentence, one node and its
/// `Derives` edge, as before #386.
#[tokio::test]
async fn two_identical_sentences_of_an_unnamed_chunk_are_two_concepts() {
    for stops in [true, false] {
        let mem = memory(&format!("demote-duplicates-{stops}")).await;
        with_ruling(&mem).await;
        let before = state(&mem);
        let ids = mem
            .demote(&chunk(&["Same fact", "Same fact"], stops), "chunk-1")
            .unwrap();
        assert_eq!(ids.len(), 2);
        assert_ne!(ids[0], ids[1]);
        assert_eq!(with_content(&mem, &as_stored("Same fact", stops)).len(), 2);
        let after = state(&mem);
        assert_eq!(after.chain.len(), before.chain.len() + 1);
        assert_eq!(
            after.stats.2,
            before.stats.2 + 3,
            "an interaction, two concepts"
        );
        // The interaction and its Temporal edge, then a node and an edge each.
        assert_eq!(after.log_len, before.log_len + 2 + 2 * 2);
        mem.graph.read().assert_invariants().unwrap();
        mem.close().await.unwrap();
    }
}

/// A name outlives its target and stays reserved: a sentence with its key
/// is refused as `Retired`, in either word order, and nothing is written.
#[tokio::test]
async fn a_name_whose_target_was_retracted_refuses_the_chunk() {
    let mem = memory("demote-retired").await;
    let ruling = with_ruling(&mem).await;
    mem.retract(&ruling.to_string(), DryRun::No).await.unwrap();
    let before = state(&mem);
    for sentence in [OWN_ORDER, OTHER_ORDER] {
        for stops in [true, false] {
            let err = mem
                .demote(&chunk(&["First fact", sentence, "Last fact"], stops), "c")
                .unwrap_err();
            let LamboError::Reference(refusal) = &err else {
                panic!("expected a reference refusal, got {err:?}");
            };
            assert_eq!(refusal.field, ReferenceField::DemotedSentence, "{err}");
            assert_eq!(
                refusal.reference,
                format!("{:?}", as_stored(sentence, stops))
            );
            assert_eq!(refusal.kind, ReferenceRefusalKind::Retired { target: None });
            assert_eq!(
                err.to_string(),
                format!(
                    "reference refused: demoted sentence {:?} reaches a reserved durable name \
                     whose concept is no longer available, and it cannot be stored while the \
                     name holds its key; reword the sentence or leave it out of the chunk; \
                     nothing of the chunk was stored",
                    as_stored(sentence, stops)
                )
            );
            says_once_that_nothing_was_stored(&err);
            assert_eq!(state(&mem), before, "{sentence:?}, stops: {stops}");
        }
    }
    mem.close().await.unwrap();
}

/// An empty group id is refused before the interaction is opened, so no
/// interaction is left behind.
#[tokio::test]
async fn an_empty_group_id_leaves_no_interaction() {
    let mem = memory("demote-empty-group").await;
    with_ruling(&mem).await;
    let before = state(&mem);
    for group in ["", "   "] {
        let err = mem.demote("First fact. Last fact.", group).unwrap_err();
        assert!(err.to_string().contains("non-empty"), "{err}");
        assert_eq!(state(&mem), before, "group {group:?}");
    }
    mem.close().await.unwrap();
}

/// An error in the middle of the write, after any number of sentences,
/// undoes the sentences already written and the interaction.
#[tokio::test]
async fn a_failure_at_any_sentence_undoes_the_interaction_and_the_sentences() {
    let mem = memory("demote-failure").await;
    let ruling = with_ruling(&mem).await;
    let text = chunk(&["First fact", OWN_ORDER, "Last fact"], true);
    let before = state(&mem);
    for written in 0..=3 {
        crate::graph::demote::fail_next_write_after(written);
        let err = mem.demote(&text, "chunk-1").unwrap_err();
        assert!(err.to_string().contains("injected"), "{err}");
        assert_eq!(state(&mem), before, "after {written} sentences");
    }
    let ids = mem.demote(&text, "chunk-1").unwrap();
    assert_eq!(ids[1], ruling);
    mem.graph.read().assert_invariants().unwrap();
    mem.close().await.unwrap();
}

/// A name declared just before the call is seen by it.
#[tokio::test]
async fn a_name_declared_just_before_the_call_is_seen() {
    let mem = memory("demote-declared-before").await;
    let ruling = stored(&mem, RULING, Logic).await;
    let text = chunk(&["First fact", OTHER_ORDER, "Last fact"], true);
    assert!(mem.declare_name(NAME, ruling).unwrap());
    let before = state(&mem);
    let err = mem.demote(&text, "chunk-1").unwrap_err();
    assert_eq!(
        name_order(&err, "The lease of the single writer.").1,
        ruling
    );
    assert_eq!(state(&mem), before);
    mem.close().await.unwrap();
}

/// Another writer declares the name while the chunk is demoted. Whichever
/// takes the lock first wins: the chunk is stored whole and the name is
/// refused, because an Observation holds its key, or the name is declared
/// and nothing of the chunk is stored. There is no third outcome.
#[tokio::test]
async fn a_writer_that_declares_the_name_meanwhile_gets_all_or_nothing() {
    let mem = memory("demote-race").await;
    let (mut stored_whole, mut refused) = (0, 0);
    for round in 0..40 {
        let text = format!("the lease{round} guards the writer");
        let ruling = stored(&mem, &text, Logic).await;
        let name = format!("lease{round}-guards-writer");
        let sentences = [
            format!("First{round} fact"),
            format!("The writer guards the lease{round}"),
            format!("Last{round} fact"),
        ];
        let lines = sentences.join("\n");
        let chain_before = mem.graph.read().temporal_chain().len();
        let start = std::sync::Barrier::new(2);
        let (declared, demoted) = std::thread::scope(|scope| {
            let declare = scope.spawn(|| {
                start.wait();
                mem.declare_name(&name, ruling)
            });
            let demote = scope.spawn(|| {
                start.wait();
                mem.demote(&lines, "chunk")
            });
            (declare.join().unwrap(), demote.join().unwrap())
        });
        let kept: Vec<usize> = sentences
            .iter()
            .map(|s| with_content(&mem, s).len())
            .collect();
        let chain = mem.graph.read().temporal_chain().len() - chain_before;
        match (&declared, &demoted) {
            (Err(_), Ok(ids)) => {
                assert_eq!(ids.len(), 3, "round {round}");
                assert_eq!((kept, chain), (vec![1, 1, 1], 1), "round {round}");
                stored_whole += 1;
            }
            (Ok(true), Err(err)) => {
                assert_eq!(name_order(err, &sentences[1]).1, ruling, "round {round}");
                assert_eq!((kept, chain), (vec![0, 0, 0], 0), "round {round}");
                refused += 1;
            }
            other => panic!("round {round}: {other:?}"),
        }
        mem.graph.read().assert_invariants().unwrap();
    }
    assert_eq!(stored_whole + refused, 40);
    mem.close().await.unwrap();
}

/// On SQLite, across a close and a load: a refused chunk and a chunk whose
/// write failed halfway left nothing durable, and an accepted chunk is all
/// there, with the ruling it quotes derived from the call's interaction.
#[cfg(feature = "store-sqlite")]
#[tokio::test]
async fn a_reload_from_sqlite_shows_the_whole_chunk_or_nothing_of_it() {
    let dir = crate::test_util::ScratchDir::new("demote-all-or-nothing");
    let path = dir.join("memory.db");
    let open = |path: std::path::PathBuf| async move {
        let store = crate::store::SqliteStore::connect(path.to_str().unwrap()).unwrap();
        store.init_schema().await.unwrap();
        memory_with(
            Arc::new(store) as Arc<dyn GraphStore>,
            "demote-all-or-nothing",
            MatchStrategy::Canonical,
            Arc::new(FixtureEmbedder::new()),
        )
        .await
    };
    /// Concept contents, sorted, and the number of interactions and edges.
    fn durable(mem: &Memory) -> (Vec<String>, usize, usize) {
        let g = mem.graph.read();
        let mut contents: Vec<String> = g.concepts().map(|c| c.content.clone()).collect();
        contents.sort();
        (contents, g.temporal_chain().len(), g.edge_count())
    }

    let mem = open(path.clone()).await;
    let ruling = with_ruling(&mem).await;
    let before = durable(&mem);
    for stops in [true, false] {
        let refused = chunk(&["First fact", OTHER_ORDER, "Last fact"], stops);
        name_order(
            &mem.demote(&refused, "chunk-1").unwrap_err(),
            &as_stored(OTHER_ORDER, stops),
        );
        crate::graph::demote::fail_next_write_after(2);
        mem.demote(&chunk(&["First fact", OWN_ORDER, "Last fact"], stops), "c")
            .unwrap_err();
    }
    mem.close().await.unwrap();

    let mem = open(path.clone()).await;
    mem.graph.read().assert_invariants().unwrap();
    assert_eq!(
        durable(&mem),
        before,
        "nothing of a refused chunk is durable"
    );
    let ids = mem
        .demote("First fact. The single writer lease. Last fact.", "chunk-2")
        .unwrap();
    assert_eq!(ids[1], ruling);
    mem.close().await.unwrap();

    let mem = open(path).await;
    mem.graph.read().assert_invariants().unwrap();
    let (contents, chain, edges) = durable(&mem);
    assert_eq!(contents, ["First fact.", "Last fact.", RULING]);
    assert_eq!(chain, before.1 + 1);
    // Three Derives edges and the interaction's Temporal edge.
    assert_eq!(edges, before.2 + 4);
    for id in ids {
        assert!(matches!(mem.graph.read().node(id), Some(Node::Concept(_))));
    }
    mem.close().await.unwrap();
}

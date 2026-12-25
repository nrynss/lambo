//! #374 through `Memory::recall`: a word that ends a sentence, or sits
//! beside a comma or inside brackets, is found by the bare query word and by
//! another form of it. Before, the keyword leg gave such a concept no
//! credit: its term was `embedder.` or `lease.`, unstemmed.

use super::statement_order::{agent, memory_with};
use super::*;

const RECALL: &str = "Recall must never block on the embedder.";
const LEASE: &str = "renew the writer lease.";
const BRACKETS: &str = "the daemon (scheduler), not the writer";
const OTHER: &str = "zebra crossing paint";

async fn stored(session: &str) -> Memory {
    let mem = memory_with(
        Arc::new(MemoryStore::new()),
        session,
        MatchStrategy::Canonical,
        Arc::new(FixtureEmbedder::new()),
    )
    .await;
    for text in [RECALL, LEASE, BRACKETS, OTHER] {
        mem.derive_as(
            &agent(),
            &[(text, ConceptType::Logic)],
            &ParentOf::from_pairs(&[]),
        )
        .await
        .unwrap();
    }
    mem
}

/// The contents the keyword leg matched for `text`, among the hits returned.
async fn keyword_hits(mem: &Memory, text: &str) -> Vec<String> {
    let r = mem
        .recall_detailed(RecallQuery {
            top_k: 10,
            ..query(text)
        })
        .await
        .unwrap();
    let mut out: Vec<String> = r
        .hits
        .iter()
        .filter(|h| r.legs.get(&h.node_id).is_some_and(|l| l.keyword.is_some()))
        .map(|h| h.content.clone())
        .collect();
    out.sort();
    out
}

#[tokio::test]
async fn a_query_word_finds_the_last_word_of_a_stored_sentence() {
    let mem = stored("token-edges-recall").await;
    assert_eq!(keyword_hits(&mem, "embedder").await, vec![RECALL]);
    assert_eq!(keyword_hits(&mem, "leases").await, vec![LEASE]);
    assert_eq!(keyword_hits(&mem, "scheduler").await, vec![BRACKETS]);
    // Punctuation in the query is no part of its words either.
    assert_eq!(keyword_hits(&mem, "\"embedders\"?").await, vec![RECALL]);

    // The matched concept ranks first: it is the only one with keyword
    // credit, where before every concept had none.
    for (text, want) in [("embedder", RECALL), ("leases", LEASE)] {
        let hits = mem.recall(query(text)).await.unwrap().hits;
        assert_eq!(hits[0].content, want, "{text:?}: {hits:?}");
    }
    mem.close().await.unwrap();
}

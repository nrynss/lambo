//! In-memory inverted index over concept content + BM25 scoring.
//!
//! Recall phase 1's keyword source (spec §8): concepts are tokenized once at
//! [`InvertedIndex::add`] time and the postings are maintained **incrementally** —
//! add / update / remove never rebuild the index. The only bulk path,
//! [`InvertedIndex::from_snapshot`], is repeated `add` under the hood.
//!
//! Per-session `df`: the index is a per-session structure (the owner
//! keeps one [`InvertedIndex`] per session); document frequency is computed over
//! the documents currently indexed in it.
//!
//! Concepts only — interactions are not searchable (spec §8 phase 1 searches
//! concept content). [`InvertedIndex`] owns no lock; callers (`Memory`)
//! serialize access.

use std::collections::HashMap;

use crate::graph::canonical::normalize_tokens;
use crate::types::{tie_break_by_key, Concept, GraphSnapshot, NodeId, Scored};

/// BM25 term-frequency saturation (spec-pinned constant).
const BM25_K1: f64 = 1.2;
/// BM25 document-length normalization (spec-pinned constant).
const BM25_B: f64 = 0.75;

/// Inverted index over concept content.
///
/// Terms are produced by [`normalize_tokens`], the search rule (#374): the
/// canonical key's words with the punctuation at each word's edges dropped;
/// each term maps to a posting list of `(concept id -> in-document frequency)`.
/// Document lengths (token counts) are kept per concept for BM25's length
/// normalization; totals are maintained for `avgdl`.
#[derive(Debug, Default)]
pub struct InvertedIndex {
    /// term -> posting list: concept id -> in-document term frequency.
    postings: HashMap<String, HashMap<NodeId, usize>>,
    /// concept id -> its token vector (enables cheap remove / re-add).
    doc_tokens: HashMap<NodeId, Vec<String>>,
    /// concept id -> its canonical key, so `search` can break exact score ties
    /// on something stable across runs (issue #2). Mirrors `doc_tokens`'s
    /// lifecycle; no postings are touched for it.
    doc_keys: HashMap<NodeId, String>,
    /// number of indexed concepts (`N` in BM25).
    total_docs: usize,
    /// total tokens across all indexed concepts (feeds BM25 `avgdl`).
    total_tokens: usize,
}

impl InvertedIndex {
    /// Empty index.
    pub fn new() -> Self {
        Self::default()
    }

    /// Index (or re-index) a concept.
    ///
    /// Idempotent per node id: re-adding an already-indexed id atomically replaces
    /// that concept's postings — a concept may never appear twice in the index.
    pub fn add(&mut self, c: &Concept) {
        if self.doc_tokens.contains_key(&c.id) {
            self.remove(c.id);
        }
        let tokens = normalize_tokens(&c.content);
        for t in &tokens {
            self.postings
                .entry(t.clone())
                .or_default()
                .entry(c.id)
                .and_modify(|tf| *tf += 1)
                .or_insert(1);
        }
        self.total_tokens += tokens.len();
        self.total_docs += 1;
        self.doc_keys.insert(c.id, c.canonical_key.clone());
        self.doc_tokens.insert(c.id, tokens);
    }

    /// Drop a concept from the index (its postings, its length contribution,
    /// its tie-break key). No-op if `id` is not indexed.
    pub fn remove(&mut self, id: NodeId) {
        let Some(tokens) = self.doc_tokens.remove(&id) else {
            return;
        };
        for t in &tokens {
            let term_emptied = match self.postings.get_mut(t) {
                Some(posts) => {
                    posts.remove(&id);
                    posts.is_empty()
                }
                None => continue,
            };
            if term_emptied {
                self.postings.remove(t);
            }
        }
        self.total_tokens -= tokens.len();
        self.total_docs -= 1;
        // The tie-break key rides the same lifecycle as the postings: a
        // removed concept leaves nothing behind (remediation round 1 — the
        // entry used to linger, a leak re-added ids can mask with a stale key).
        self.doc_keys.remove(&id);
    }

    /// Index every concept in a snapshot (bulk-load; incremental `add` underneath).
    pub fn from_snapshot(snap: &GraphSnapshot) -> Self {
        let mut idx = Self::new();
        for c in &snap.concepts {
            idx.add(c);
        }
        idx
    }

    /// BM25 keyword search over concept content.
    ///
    /// The query is tokenized with the **same** tokenizer as documents. Concepts
    /// matching at least one query term are scored (OR semantics, scores summed
    /// across matching terms); the result is score-descending with ties broken by
    /// canonical key ascending, then concept id ascending (`tie_break_by_key`),
    /// truncated to `limit`. Only concepts with a strictly positive score are
    /// returned; there is no zero-score padding.
    ///
    /// Duplicate query tokens count ONCE (query-term frequency is 1 for
    /// scoring) — `search("user user")` scores identically to `search("user")`;
    /// document-side duplicates still matter via tf.
    pub fn search(&self, query: &str, limit: usize) -> Vec<Scored<NodeId>> {
        let mut results = self.search_ranked(query);
        results.truncate(limit);
        results
    }

    /// [`search`](Self::search) before its truncation to a limit: every
    /// concept with a strictly positive score, in the same order. Recall's
    /// phase 1 makes its one keyword search through here, keeps the first
    /// `limit` as `search` would, and reads the leg's best score off the
    /// whole result (#256), so that best does not move with the limit.
    pub(crate) fn search_ranked(&self, query: &str) -> Vec<Scored<NodeId>> {
        if self.total_docs == 0 {
            return Vec::new();
        }
        let mut terms = normalize_tokens(query);
        terms.sort();
        terms.dedup();
        if terms.is_empty() {
            return Vec::new();
        }
        let n = self.total_docs as f64;
        // Guard: a corpus of zero-token documents (stopword-only or
        // empty content) would otherwise make avg_dl = 0 and tf_component NaN.
        // No postings exist in that case so results stay empty either way, but
        // keep the math sound for future callers.
        let avg_dl = if self.total_tokens == 0 {
            1.0
        } else {
            self.total_tokens as f64 / n
        };
        let mut scores: HashMap<NodeId, f64> = HashMap::new();
        for term in terms {
            let Some(posts) = self.postings.get(&term) else {
                continue;
            };
            // Per-session df: number of indexed concepts containing the term.
            let df = posts.len() as f64;
            // BM25+ idf smoothing keeps every matching term's contribution positive.
            let idf = (1.0 + (n - df + 0.5) / (df + 0.5)).ln();
            for (&doc, &tf) in posts {
                let dl = self.doc_tokens.get(&doc).map_or(0, |t| t.len()) as f64;
                let tf_component = tf as f64 * (BM25_K1 + 1.0)
                    / (tf as f64 + BM25_K1 * (1.0 - BM25_B + BM25_B * dl / avg_dl));
                *scores.entry(doc).or_insert(0.0) += idf * tf_component;
            }
        }
        let mut results: Vec<Scored<NodeId>> = scores
            .into_iter()
            .filter(|(_, s)| *s > 0.0)
            .map(|(item, score)| Scored { item, score })
            .collect();
        // Exact score ties break on canonical key asc, then id asc (issue #2):
        // the id alone is minted per run. The key map lives on the index (the
        // cheapest source that needs no restructuring), and the lookup only
        // runs inside the tie arm.
        results.sort_by(|a, b| {
            b.score.total_cmp(&a.score).then_with(|| {
                tie_break_by_key(
                    self.doc_keys.get(&a.item).map(String::as_str),
                    &a.item,
                    self.doc_keys.get(&b.item).map(String::as_str),
                    &b.item,
                )
            })
        });
        results
    }
}

/// Tokenizer for indexing and querying: the search rule
/// (`src/graph/canonical.rs::normalize_tokens`) — split camelCase
/// boundaries on the original case, split on `-`, `_` and whitespace, drop
/// the punctuation at each word's edges (#374), lowercase, drop stopwords,
/// stem with Snowball English (Porter2) except identifier tokens (#148),
/// drop empty stems (#301). Duplicate tokens are retained so in-document
/// term frequency counts occurrences. Documents and queries go through the
/// same function, so a term can only match itself. Canonical keys read
/// `key_tokens`, which trims the outside marks of the whole text (`outer`)
/// and nothing from the words inside it.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::Timestamp;
    use uuid::Uuid;

    fn ts(min: i64) -> Timestamp {
        Timestamp::new(min * 60, 0).unwrap()
    }

    fn sid() -> crate::types::SessionId {
        crate::types::SessionId::from("test-session")
    }

    fn concept(id: u64, content: &str) -> Concept {
        Concept {
            id: NodeId(Uuid::from_u64_pair(2, id)),
            session_id: sid(),
            content: content.into(),
            canonical_key: content.into(),
            concept_type: crate::types::ConceptType::Entity,
            origin_interaction: NodeId(Uuid::from_u64_pair(0, 1)),
            origin_agent: crate::types::AgentId::from("agent-a"),
            created_at: ts(0),
            access_count: 0,
            last_accessed: None,
            gc_survived: 0,
            canonization_status: crate::types::CanonizationStatus::None,
            blast_radius: None,
            last_demotion_time: None,
            embedding: None,
            human_confirmed: 0,
            embedding_source: None,
            chunk_group_id: None,
        }
    }

    fn ids(results: Vec<Scored<NodeId>>) -> Vec<NodeId> {
        results.into_iter().map(|s| s.item).collect()
    }

    #[test]
    fn tokenize_matches_canonical_contract() {
        assert_eq!(normalize_tokens("Create User"), vec!["creat", "user"]);
        assert_eq!(normalize_tokens("create"), vec!["creat"]);
        assert_eq!(normalize_tokens("pagination"), vec!["pagin"]);
        assert_eq!(normalize_tokens("rate-limiter"), vec!["rate", "limit"]);
        assert_eq!(normalize_tokens("rate_limiter"), vec!["rate", "limit"]);
        assert_eq!(normalize_tokens("RateLimiter"), vec!["rate", "limit"]);
        // Acronym runs are NOT split: the canonical tokenizer follows the fixture
        // convention (lower->Upper camelCase boundaries only, matching
        // gen-fixtures.py's regex), so "APIKey" indexes as one term "apikey".
        // The integration seam copy split acronym runs ("api","key"); reconciled
        // in favor of the canonical tokenizer (import, don't fork).
        assert_eq!(normalize_tokens("APIKey"), vec!["apikey"]);
        assert_eq!(normalize_tokens(""), Vec::<String>::new());
        // Stopwords are dropped, not stemmed.
        assert_eq!(normalize_tokens("the of and to"), Vec::<String>::new());
        // Duplicates retained: term frequency counts occurrences.
        assert_eq!(
            normalize_tokens("user user schema"),
            vec!["user", "user", "schema"]
        );
    }

    #[test]
    fn add_remove_readd_is_idempotent_per_id() {
        let mut idx = InvertedIndex::new();
        let c = concept(1, "user schema");
        idx.add(&c);
        // Same id, same content: still exactly one document.
        idx.add(&c);
        assert_eq!(idx.doc_tokens.len(), 1);
        assert_eq!(ids(idx.search("schema", 10)), vec![c.id]);

        // Re-add with new content replaces the postings (same id, never twice).
        let updated = concept(1, "create user");
        idx.add(&updated);
        assert_eq!(idx.doc_tokens.len(), 1);
        assert!(idx.search("schema", 10).is_empty());
        assert_eq!(ids(idx.search("create", 10)), vec![updated.id]);
        assert_eq!(ids(idx.search("user", 10)), vec![updated.id]);
    }

    #[test]
    fn remove_drops_postings_and_lengths() {
        let mut idx = InvertedIndex::new();
        let a = concept(1, "rate limiter");
        let b = concept(2, "rate limit");
        idx.add(&a);
        idx.add(&b);
        assert_eq!(ids(idx.search("rate", 10)).len(), 2);

        idx.remove(a.id);
        assert_eq!(ids(idx.search("rate", 10)), vec![b.id]);
        assert_eq!(idx.total_docs, 1);
        assert_eq!(idx.total_tokens, 2);

        // Removing an unindexed id is a no-op.
        idx.remove(a.id);
        assert_eq!(idx.total_docs, 1);

        // Removing the last document empties the index entirely.
        idx.remove(b.id);
        assert_eq!(idx.total_docs, 0);
        assert!(idx.search("rate", 10).is_empty());
        assert!(idx.postings.is_empty());
    }

    #[test]
    fn remove_drops_the_tie_break_key() {
        // Remediation round 1: `remove` used to leave the concept's canonical
        // key in `doc_keys` forever. A re-added id overwrote it, so the leak
        // never surfaced in `search` (no postings -> never consulted), but the
        // map must mirror the postings' lifecycle, not grow past it.
        let mut idx = InvertedIndex::new();
        let a = concept(1, "rate limiter");
        idx.add(&a);
        assert_eq!(
            idx.doc_keys.get(&a.id).map(String::as_str),
            Some("rate limiter")
        );

        idx.remove(a.id);
        assert!(
            idx.doc_keys.is_empty(),
            "a removed concept leaves no key behind"
        );

        // Re-adding the id inserts its key fresh.
        let rekeyed = concept(1, "create user");
        idx.add(&rekeyed);
        assert_eq!(
            idx.doc_keys.get(&a.id).map(String::as_str),
            Some("create user")
        );
    }

    #[test]
    fn empty_query_returns_empty() {
        let mut idx = InvertedIndex::new();
        idx.add(&concept(1, "user schema"));
        assert!(idx.search("", 10).is_empty());
        assert!(idx.search("   ", 10).is_empty());
        // Query consisting only of stopwords tokenizes to nothing.
        assert!(idx.search("the of", 10).is_empty());
    }

    #[test]
    fn no_concept_returns_empty() {
        let idx = InvertedIndex::new();
        assert!(idx.search("anything", 10).is_empty());
    }

    #[test]
    fn duplicate_query_terms_count_once() {
        // Query-term frequency is 1 — "user user" must score exactly
        // like "user" (same scores, not k-times).
        let mut idx = InvertedIndex::new();
        idx.add(&concept(1, "user schema"));
        idx.add(&concept(2, "user role"));
        assert_eq!(idx.search("user", 10), idx.search("user user", 10));
        assert_eq!(ids(idx.search("user user", 10)).len(), 2);
    }

    #[test]
    fn zero_token_corpus_stays_empty_and_sane() {
        // A corpus of stopword-only documents has no postings; results
        // must stay empty with no NaN leakage (avg_dl guarded).
        let mut idx = InvertedIndex::new();
        idx.add(&concept(1, "the and of is"));
        assert_eq!(idx.total_docs, 1);
        assert_eq!(idx.total_tokens, 0);
        assert!(idx.search("user", 10).is_empty());
        assert!(idx.search("the", 10).is_empty());
        assert!(idx.search("", 10).is_empty());
    }

    #[test]
    fn search_orders_by_score_then_key_then_id_and_truncates() {
        let mut idx = InvertedIndex::new();
        // id1 "alpha" (dl=1) scores highest; id2/id3 (dl=2, same tf) tie. The
        // tie-break is canonical key asc, id asc behind that (issue #2): the
        // keys are chosen to contradict the id order, so the old id-first
        // chain would have returned [id2, id3] on the tie.
        let a = concept(1, "alpha");
        let mut b = concept(2, "alpha beta");
        b.canonical_key = "zeta".into();
        let mut c = concept(3, "alpha gamma");
        c.canonical_key = "alpha".into();
        idx.add(&a);
        idx.add(&b);
        idx.add(&c);

        let limited = ids(idx.search("alpha", 1));
        assert_eq!(limited, vec![a.id]);

        let limited2 = ids(idx.search("alpha", 2));
        assert_eq!(
            limited2,
            vec![a.id, c.id],
            "key order beats id order on the tie"
        );

        let all = ids(idx.search("alpha", 10));
        assert_eq!(all, vec![a.id, c.id, b.id]);
        assert!(idx.search("alpha", 0).is_empty());
    }

    #[test]
    fn multi_term_query_scores_union_of_terms() {
        let mut idx = InvertedIndex::new();
        let a = concept(1, "create user");
        let b = concept(2, "user schema");
        idx.add(&a);
        idx.add(&b);
        // "create user" matches both terms; "user schema" matches one.
        let results = idx.search("create user", 10);
        assert_eq!(ids(results.clone()), vec![a.id, b.id]);
        let score_a = results.iter().find(|s| s.item == a.id).unwrap().score;
        let score_b = results.iter().find(|s| s.item == b.id).unwrap().score;
        assert!(score_a > score_b);
    }

    #[cfg(feature = "fixtures")]
    #[test]
    fn recall_phase1_keyword_goldens_pass() {
        let snap = crate::fixtures::load_snapshot("session-rest-api").unwrap();
        let idx = InvertedIndex::from_snapshot(&snap);
        let goldens = crate::fixtures::load_recall_goldens().unwrap();
        let cases = goldens["cases"].as_array().expect("golden cases array");
        for case in cases {
            let query = case["query"].as_str().expect("golden query");
            let top_k = case["top_k"].as_u64().expect("golden top_k") as usize;
            let expected: Vec<NodeId> = case["phase1_candidates"]
                .as_array()
                .expect("golden phase1_candidates")
                .iter()
                .map(|v| serde_json::from_value(v.clone()).expect("parse NodeId"))
                .collect();
            let got = ids(idx.search(query, top_k));
            // Exact set AND order (score-desc, ties by canonical key then id,
            // per `search`'s issue-2 chain) — not float comparisons.
            assert_eq!(got, expected, "phase-1 candidates for query {query:?}");
        }
    }

    #[cfg(feature = "fixtures")]
    #[test]
    fn from_snapshot_indexes_every_concept() {
        let snap = crate::fixtures::load_snapshot("session-rest-api").unwrap();
        let idx = InvertedIndex::from_snapshot(&snap);
        assert_eq!(idx.total_docs, snap.concepts.len());
        for c in &snap.concepts {
            assert!(idx.doc_tokens.contains_key(&c.id));
        }
    }

    /// #374: punctuation at the edge of a word is not part of the search
    /// term, so every mark of the issue's acceptance list gives the bare
    /// word's term at the end of a word, and the ones that open a clause or a
    /// quotation do at the start too.
    #[test]
    fn edge_punctuation_is_not_part_of_a_search_term() {
        let bare = normalize_tokens("renew the writer lease");
        assert_eq!(bare, vec!["renew", "writer", "leas"]);
        // At the end of the last word, and of a word inside the text.
        for mark in [
            ".", ",", ";", ":", "?", "!", ")", "]", "}", "\"", "'", "`", "”", "’", "»", "…", "—",
            "。", "，", "；", "：", "？", "！", "?!", ").", "\",", "`.",
        ] {
            assert_eq!(
                normalize_tokens(&format!("renew the writer lease{mark}")),
                bare,
                "trailing {mark:?}"
            );
            assert_eq!(
                normalize_tokens(&format!("renew{mark} the writer lease")),
                bare,
                "trailing {mark:?} inside the text"
            );
        }
        // At the start of the first word, and of a word inside the text.
        for mark in [
            ",", ";", "(", "[", "{", "\"", "'", "`", "“", "‘", "«", "¿", "—", "(\"", "[`",
        ] {
            assert_eq!(
                normalize_tokens(&format!("{mark}renew the writer lease")),
                bare,
                "leading {mark:?}"
            );
            assert_eq!(
                normalize_tokens(&format!("renew the writer {mark}lease")),
                bare,
                "leading {mark:?} inside the text"
            );
        }
        // Both edges at once.
        for (open, close) in [
            ("(", ")"),
            ("[", "]"),
            ("{", "}"),
            ("\"", "\""),
            ("'", "'"),
            ("`", "`"),
            ("“", "”"),
            ("‘", "’"),
            ("«", "»"),
            ("(", ")."),
            ("\"", ",\""),
        ] {
            assert_eq!(
                normalize_tokens(&format!("renew the writer {open}leases{close}")),
                bare,
                "{open}leases{close}"
            );
            assert_eq!(
                normalize_tokens(&format!("{open}renew the writer lease{close}")),
                bare,
                "{open}...{close} around the text"
            );
        }
    }

    /// #374: the last word of a sentence is stemmed like any other. Before,
    /// the full stop made it an identifier, stored as `lease.`.
    #[test]
    fn a_sentence_final_word_is_stemmed() {
        assert_eq!(normalize_tokens("lease."), vec!["leas"]);
        assert_eq!(normalize_tokens("leases,"), vec!["leas"]);
        assert_eq!(
            normalize_tokens("Recall must never block on the embedder."),
            vec!["recal", "must", "never", "block", "embedd"]
        );
    }

    /// #374: a stopword is tested after the trim, and a word that is only
    /// marks gives no term.
    #[test]
    fn a_trimmed_stopword_and_a_bare_mark_give_no_term() {
        assert_eq!(normalize_tokens("(the lease is on.)"), vec!["leas"]);
        assert_eq!(normalize_tokens("`or`"), Vec::<String>::new());
        assert_eq!(
            normalize_tokens("lease — store ... \"\" ()"),
            vec!["leas", "store"]
        );
    }

    /// #374: what a word carries inside it, and the edge characters that
    /// are part of a name, stay. Each of these is one term, unchanged, with
    /// and without sentence punctuation after it.
    #[test]
    fn characters_that_carry_meaning_stay_on_a_search_term() {
        for word in [
            "c#",
            "c++",
            "#198",
            "<5",
            ">5",
            "<=5",
            "50%",
            "$home",
            "@owner",
            "~512",
            "+1",
            ".env",
            "./x",
            "::1",
            "!ok",
            "v0.5.0",
            "src/main.rs",
            "main.rs",
            "2001:db8::/32",
            "2122de39e47e",
            "a=b",
            "*.rs",
            "vec<t>",
            "arr[0",
            "foo(",
        ] {
            assert_eq!(normalize_tokens(word), vec![word], "{word:?} alone");
            for (before, after) in [("", "."), ("", ","), ("(", ")"), ("\"", "\";"), ("`", "`:")] {
                assert_eq!(
                    normalize_tokens(&format!("{before}{word}{after}")),
                    vec![word],
                    "{before}{word}{after}"
                );
            }
        }
        // Different names stay different terms.
        for (a, b) in [
            ("C#", "C"),
            ("C++", "C"),
            ("#198", "198"),
            ("<5", ">5"),
            ("<5", "5"),
            ("50%", "50"),
            (".env", "env"),
            ("::1", "1"),
            ("v0.5.0", "v0.5.1"),
        ] {
            assert_ne!(normalize_tokens(a), normalize_tokens(b), "{a:?} / {b:?}");
        }
        // Interior punctuation is untouched; only the final dot goes.
        assert_eq!(normalize_tokens("main.rs."), vec!["main.rs"]);
        assert_eq!(
            normalize_tokens("see src/main.rs, v0.5.0."),
            vec!["see", "src/main.rs", "v0.5.0"]
        );
    }

    /// #374: only the listed marks are dropped. Markdown's `*`, the
    /// full-width round brackets and full stop, and the corner brackets stay
    /// on the word, so the bare word is another term. The docs name them.
    #[test]
    fn marks_outside_the_lists_stay_on_a_search_term() {
        let bare = normalize_tokens("lease");
        for word in ["**lease**", "（lease）", "「lease」", "lease．"] {
            let terms = normalize_tokens(word);
            assert_eq!(terms.len(), 1, "{word:?}: {terms:?}");
            assert_ne!(terms, bare, "{word:?}");
        }
    }

    /// #374 through the index: a query word finds a document whose word
    /// carries edge punctuation, in its stemmed form too, and a query with
    /// edge punctuation finds the bare word.
    #[test]
    fn a_query_word_finds_a_word_with_edge_punctuation() {
        let mut idx = InvertedIndex::new();
        let recall = concept(1, "Recall must never block on the embedder.");
        let lease = concept(2, "renew the writer lease.");
        let quoted = concept(3, "the \"store\", (not the cache)");
        let issue = concept(4, "tracked as #198; limit <5.");
        let other = concept(5, "issue 198 raised the limit to 5");
        for c in [&recall, &lease, &quoted, &issue, &other] {
            idx.add(c);
        }
        assert_eq!(ids(idx.search("embedder", 10)), vec![recall.id]);
        assert_eq!(ids(idx.search("leases", 10)), vec![lease.id]);
        assert_eq!(ids(idx.search("store", 10)), vec![quoted.id]);
        assert_eq!(ids(idx.search("cache", 10)), vec![quoted.id]);
        assert_eq!(ids(idx.search("what about the lease?", 10)), vec![lease.id]);
        assert_eq!(ids(idx.search("(embedders)", 10)), vec![recall.id]);
        // An issue number and a comparison are exact terms on both sides.
        assert_eq!(ids(idx.search("#198", 10)), vec![issue.id]);
        assert_eq!(ids(idx.search("<5", 10)), vec![issue.id]);
        assert_eq!(ids(idx.search("198", 10)), vec![other.id]);
    }

    /// #148: the keyword index tokenizes through `normalize_tokens`, so an
    /// identifier query term matches only the identifier, not one that
    /// stems alike.
    #[test]
    fn identifier_query_terms_are_not_stemmed() {
        assert_eq!(normalize_tokens("2122de39e47e"), vec!["2122de39e47e"]);
        assert_ne!(
            normalize_tokens("2122de39e47e"),
            normalize_tokens("2122de39e47")
        );
    }
}

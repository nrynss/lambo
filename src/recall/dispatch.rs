//! Dependency-question dispatch — route by query kind, not by blending arms.
//!
//! The recall pipeline (`candidates` → `expand` → `assemble`) answers every
//! query by *ranking*: a structural dependent that is reachable by traversal
//! still has to beat word-matched members at `top_k`, and a prose question
//! against identifier-shaped content can collapse to a flat, uninformative
//! floor. Both are category errors the doc calls out — "what depends on X"
//! has an exact answer reachable by traversal, so ranking it is wrong.
//!
//! `try_structural` recognizes a dependency question, resolves the entity it
//! names, and answers it **by traversal** over the edge types that declare a
//! dependence (`Dependency` / `Hierarchical`; see [`dependents`]), returning
//! the anchor's dependents ranked by how strongly the graph binds each one to
//! it. It is a *dispatch*: when it fires it produces the whole `RecallResult`
//! and the blended pipeline never runs. When it cannot (a general query, or a
//! structural phrasing with no resolvable anchor / no dependents) it returns
//! `None` and the caller falls through to the normal word/blend path — the
//! refusal is as important as the dispatch.
//!
//! The traversal is **one hop by design**: it returns the anchor's DIRECT
//! structural dependents, which is exactly the §4.1 blast-radius predicate.
//! `RecallQuery::traversal_depth` is intentionally not honored — multi-hop
//! expansion would turn a "depends on" answer into a transitive reachability
//! question, which belongs to the blended pipeline's `expand`, not to
//! blast-radius traversal. Ordering, however, matches the blend: spec §10
//! canonical-first promotion is applied ([`dependents`]).
//!
//! Every step logs at `tracing::trace!` (`target: "lambo::recall"`): which
//! arm a question is classified into, the resolved anchor, and each dependent
//! collected. This is default-invisible (no subscriber enables trace on the
//! CLI/daemon path) and is the instrumentation for the structural arm.

use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

use crate::graph::Graph;
use crate::recall::detail::{Annotation, AnnotationKind, DetailedHit, DetailedRecall};
use crate::recall::format;
use crate::types::{tie_break_by_key, CanonizationStatus, Node, NodeId, RecallHit, Scored};

/// What kind of question a recall query is, for routing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecallKind {
    /// A general / word-match question — the blended pipeline answers it.
    General,
    /// A structural / dependency question — the traversal answers it.
    Structural,
}

/// Phrasings that mark a question as structural / dependency rather than
/// plain word recall. Kept deliberately small and EXPLICIT: every marker is a
/// dependency/structural phrasing. In particular bare `"depend"` is NOT a
/// marker: on its own it is too generic ("it may depend on the load"), and
/// bare `"references"` / `"is it safe"` are ordinary prose, so they are
/// dropped. A marker counts
/// only where it stands on word boundaries ([`classify`]).
const STRUCTURAL_MARKERS: [&str; 7] = [
    "depends on",
    "depend on",
    "depends-on",
    "dependents of",
    "blast radius",
    "safe to delete",
    "what uses",
];

/// Test-only alias of [`STRUCTURAL_MARKERS`], for
/// `crate::formal_constants_tests` (#291): `formal/LamboProofs/Dispatch.lean`
/// hard-codes the list.
#[cfg(test)]
pub(crate) mod formal_pins {
    pub(crate) const STRUCTURAL_MARKERS: [&str; 7] = super::STRUCTURAL_MARKERS;
}

/// Classify a query into a recall arm (lexical/vector vs structural).
///
/// A query is `Structural` when one of `STRUCTURAL_MARKERS` occurs in its
/// normalized lowercase text on word boundaries, by the rule anchor names follow
/// (`word_bounded_spans`): a marker glued to the end of a longer word or
/// running into the next one does not count (#299). So "the answer depends
/// only on the score", "who are the independents of the senate" and "the
/// team somewhat uses the old schema" stay `General`, as do questions with
/// no marker at all ("is the system independent of a single region", "the
/// report references the changelog").
pub fn classify(query: &str) -> RecallKind {
    let structural = marker_occurrences(&anchor_text(query)).next().is_some();
    tracing::trace!(
        target: "lambo::recall",
        query = %query,
        structural = structural,
        "recall dispatch: classified query arm"
    );
    if structural {
        RecallKind::Structural
    } else {
        RecallKind::General
    }
}

/// Closed-class scaffolding never anchors, except explicitly named uppercase
/// acronyms. Ordinary recall may also omit these words in its tokenizer.
const ANCHOR_STOP_WORDS: &[&str] = &[
    "a", "an", "and", "any", "anything", "are", "be", "can", "do", "does", "for", "if", "in", "is",
    "it", "its", "my", "of", "on", "or", "our", "the", "this", "to", "what", "which", "that",
    "with", "from", "by", "at", "how", "who", "when", "will", "i", "we",
];

const MAX_ANCHOR_QUERY_BYTES: usize = 16 * 1024;
const MAX_ANCHOR_SPANS: usize = 256;

/// NFC followed by per-character lowercase avoids contextual final-sigma
/// folding and makes composed and decomposed names equivalent.
pub(crate) fn anchor_text(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    #[cfg(test)]
    SLOW_NORMALIZATIONS.with(|n| n.set(n.get() + 1));
    text.nfc().flat_map(char::to_lowercase).nfc().collect()
}

#[cfg(test)]
thread_local! {
    /// Full Unicode [`anchor_text`] passes on this thread, so a test can pin
    /// that ASCII concepts never take the slow path (#165).
    static SLOW_NORMALIZATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A concept's [`anchor_text`] for the per-query scan, or `None` when it
/// cannot occur in a normalized query of `max_len` bytes (#165).
///
/// For ASCII content NFC is the identity and lowercasing keeps the byte
/// length, so `anchor_text` is exactly the ASCII lowercase and a content
/// longer than the query is skipped before allocating. Only non-ASCII content
/// pays for the two NFC passes; its normalized length is not bounded by its
/// raw length (NFC composes, and U+212A KELVIN SIGN folds to one byte), so it is
/// filtered only after normalizing.
fn concept_anchor_text(content: &str, max_len: usize) -> Option<String> {
    let lower = if content.is_ascii() {
        if content.len() > max_len {
            return None;
        }
        content.to_ascii_lowercase()
    } else {
        anchor_text(content)
    };
    (lower.len() <= max_len).then_some(lower)
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || is_combining_mark(c)
}

/// A hyphen joins an identifier only between word characters. Standalone
/// punctuation still delimits a word; SG-Base cannot name SG-Base-VPC.
fn word_at(hay: &str, at: usize) -> bool {
    let c = hay[at..].chars().next().expect("character offset");
    is_word_char(c)
        || (c == '-'
            && hay[..at].chars().next_back().is_some_and(is_word_char)
            && hay[at + 1..].chars().next().is_some_and(is_word_char))
}

/// Byte spans of the occurrences of `needle` in `hay` that sit on word
/// boundaries, in order, found lazily. Both strings are expected lowercased
/// already; an empty needle has none. A side of the needle that ends in a
/// word character must meet the start/end of `hay` or a non-word character; a
/// side that ends in punctuation (`.env`, `/etc/`) is its own delimiter and
/// needs nothing more. Overlapping occurrences are all tried, so a first
/// embedded hit cannot hide a later whole-word one.
fn word_bounded_occurrences<'a>(
    hay: &'a str,
    needle: &'a str,
) -> impl Iterator<Item = (usize, usize)> + 'a {
    let ends = needle.chars().next().zip(needle.chars().next_back());
    let mut from = 0;
    std::iter::from_fn(move || {
        let (first, last) = ends?;
        while let Some(i) = hay[from..].find(needle) {
            let start = from + i;
            let end = start + needle.len();
            // Step one char, not one match, so overlapping occurrences are seen.
            from = start + hay[start..].chars().next().map_or(1, char::len_utf8);
            let left_ok = !is_word_char(first)
                || hay[..start]
                    .chars()
                    .next_back()
                    .is_none_or(|c| !word_at(hay, start - c.len_utf8()));
            let right_ok =
                !is_word_char(last) || hay[end..].chars().next().is_none_or(|_| !word_at(hay, end));
            if left_ok && right_ok {
                return Some((start, end));
            }
        }
        from = hay.len();
        None
    })
}

/// [`word_bounded_occurrences`], stopping one past [`MAX_ANCHOR_SPANS`] so a
/// caller can tell an over-budget candidate.
fn word_bounded_spans(hay: &str, needle: &str) -> Vec<(usize, usize)> {
    word_bounded_occurrences(hay, needle)
        .take(MAX_ANCHOR_SPANS + 1)
        .collect()
}

fn marker_occurrences(normalized: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    STRUCTURAL_MARKERS
        .into_iter()
        .flat_map(|marker| word_bounded_occurrences(normalized, marker))
}

/// Byte spans of every structural-marker occurrence in the lowercased query,
/// on word boundaries: exactly the occurrences [`classify`] counts (#299), so
/// a marker glued into a longer word places no subject. A concept match that
/// lies wholly inside one of these is the question's own wording (a concept
/// literally named `"blast radius"`), not the thing it names, so it does not
/// anchor.
fn marker_spans(lower_q: &str) -> Vec<(usize, usize)> {
    marker_occurrences(lower_q).collect()
}

/// Whether every word of `lower_content` is an [`ANCHOR_STOP_WORDS`] entry.
fn is_stop_content(lower_content: &str) -> bool {
    let mut words = lower_content
        .split(|c: char| !is_word_char(c))
        .filter(|w| !w.is_empty());
    let mut any = false;
    let all = words.all(|w| {
        any = true;
        ANCHOR_STOP_WORDS.contains(&w)
    });
    any && all
}

#[cfg(test)]
thread_local! {
    /// How many times this thread ran [`resolve_anchor_choice`]: the #171
    /// tests count resolutions per recall with it. Per thread, so tests
    /// running in parallel do not see each other's.
    pub(crate) static ANCHOR_RESOLUTIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// What a structural question's named subject resolved to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AnchorChoice {
    /// One concept.
    One(NodeId),
    /// Several concepts share the best-ranked text and at least one is a
    /// repository-scoped path (#129): two repositories' `README.md`, or one
    /// beside the unscoped concept. The question does not say which.
    Ambiguous(Vec<NodeId>),
}

/// [`resolve_anchor_choice`] for the callers that need one concept: an
/// ambiguous subject resolves to none. Production resolves through
/// [`ResolvedAnchor`] (#171); the tests ask this directly.
#[cfg(test)]
pub(crate) fn resolve_anchor(graph: &Graph, query: &str) -> Option<NodeId> {
    match resolve_anchor_choice(graph, query)? {
        AnchorChoice::One(id) => Some(id),
        AnchorChoice::Ambiguous(_) => None,
    }
}

/// Resolve a named subject, removing strictly contained occurrences before
/// ranking by distance after the marker, type, length, content and stable key.
/// Over-budget queries or candidates refuse dispatch instead of using partial
/// evidence. The security-group prose fallback remains the second choice.
///
/// #129: when the best match ties, by distance and text, with other
/// concepts and one of them is a repository-scoped path, the canonical-key
/// order no longer picks one. A query that names exactly one of their
/// repositories (its id appears in the question) picks that repository's
/// concept; otherwise the subject is [`AnchorChoice::Ambiguous`].
pub(crate) fn resolve_anchor_choice(graph: &Graph, query: &str) -> Option<AnchorChoice> {
    #[cfg(test)]
    ANCHOR_RESOLUTIONS.with(|n| n.set(n.get() + 1));
    if query.len() > MAX_ANCHOR_QUERY_BYTES {
        return None;
    }
    let raw_q: String = query.nfc().collect();
    let lower_q = anchor_text(query);
    if lower_q.len() > MAX_ANCHOR_QUERY_BYTES {
        return None;
    }
    let markers = marker_spans(&lower_q);
    let mut candidates = Vec::new();
    let mut spans = Vec::new();
    let mut marker_clauses = Vec::new();
    let named_subjects: Vec<_> = graph
        .names()
        .filter_map(|n| {
            let crate::types::Node::Concept(c) = graph.node(n.node_id)? else {
                return None;
            };
            if anchor_text(&c.content) == anchor_text(&n.name) {
                return None;
            }
            let mut subject = c.clone();
            subject.content = n.name.clone();
            Some(subject)
        })
        .collect();
    for c in graph.concepts().chain(named_subjects.iter()) {
        // A needle longer than the haystack has no occurrence.
        let Some(lower_c) = concept_anchor_text(&c.content, lower_q.len()) else {
            continue;
        };
        if !lower_c.chars().any(char::is_alphanumeric) {
            continue;
        }
        let mut found = word_bounded_spans(&lower_q, &lower_c);
        if found.len() > MAX_ANCHOR_SPANS {
            return None;
        }
        if found.is_empty() {
            continue;
        }
        if is_stop_content(&lower_c) {
            let raw_c: String = c.content.nfc().collect();
            let uppercase =
                raw_c.chars().any(char::is_uppercase) && !raw_c.chars().any(char::is_lowercase);
            if !uppercase {
                continue;
            }
            found = word_bounded_spans(&raw_q, &raw_c)
                .into_iter()
                .map(|(s, e)| {
                    (
                        anchor_text(&raw_q[..s]).len(),
                        anchor_text(&raw_q[..e]).len(),
                    )
                })
                .collect();
            if found.is_empty() {
                continue;
            }
        }
        let index = candidates.len();
        candidates.push(c);
        for (start, end) in found {
            // Marker-overlapping clauses must not suppress the subject.
            if markers.iter().any(|&(ms, me)| ms <= start && end <= me) {
                continue;
            }
            if markers.iter().any(|&(ms, me)| start < me && ms < end) {
                marker_clauses.push((start, index));
            } else {
                spans.push((start, end, index));
            }
        }
    }
    spans.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
    let mut best = vec![None::<usize>; candidates.len()];
    let subject_distance = |start| {
        markers
            .iter()
            .filter(|&&(_, end)| end <= start)
            .map(|&(_, end)| start - end)
            .min()
            .unwrap_or(usize::MAX)
    };
    for (start, index) in marker_clauses {
        let distance = subject_distance(start);
        best[index] = Some(best[index].map_or(distance, |d| d.min(distance)));
    }
    let mut furthest: Option<(usize, usize)> = None;
    for (start, end, index) in spans {
        let contained =
            furthest.is_some_and(|(s, e)| s <= start && end <= e && (s < start || end < e));
        if !contained {
            let distance = subject_distance(start);
            best[index] = Some(best[index].map_or(distance, |d| d.min(distance)));
        }
        if furthest.is_none_or(|(_, e)| end > e) {
            furthest = Some((start, end));
        }
    }
    let mut matches: Vec<_> = candidates
        .into_iter()
        .zip(best)
        .filter_map(|(c, d)| d.map(|d| (c, d)))
        .collect();
    let ty_prio = |c: &crate::types::Concept| match c.concept_type {
        crate::types::ConceptType::Entity | crate::types::ConceptType::Resource => 0,
        _ => 1,
    };
    matches.sort_by(|(a, ad), (b, bd)| {
        ad.cmp(bd)
            .then_with(|| ty_prio(a).cmp(&ty_prio(b)))
            .then_with(|| b.content.chars().count().cmp(&a.content.chars().count()))
            .then_with(|| a.content.cmp(&b.content))
            .then_with(|| {
                tie_break_by_key(Some(&a.canonical_key), &a.id, Some(&b.canonical_key), &b.id)
            })
    });
    if let Some(&(first, distance)) = matches.first() {
        let text = anchor_text(&first.content);
        let tied: Vec<&crate::types::Concept> = matches
            .iter()
            .take_while(|(c, d)| *d == distance && anchor_text(&c.content) == text)
            .map(|(c, _)| *c)
            .collect();
        if tied.len() > 1
            && tied
                .iter()
                .any(|c| crate::graph::resource::is_scoped_key(&c.canonical_key))
        {
            let named: Vec<&crate::types::Concept> = tied
                .iter()
                .copied()
                .filter(|c| {
                    crate::graph::resource::repo_scope_of_key(&c.canonical_key).is_some_and(
                        |repo| {
                            // Word-bounded, so `a` does not match every
                            // question with an `a` in it.
                            !word_bounded_spans(&lower_q, &anchor_text(&repo)).is_empty()
                        },
                    )
                })
                .collect();
            if let [one] = named.as_slice() {
                tracing::trace!(
                    target: "lambo::recall",
                    anchor = %one.id,
                    "recall dispatch: resolved a scoped anchor by its named repository"
                );
                return Some(AnchorChoice::One(one.id));
            }
            let pool = if named.is_empty() { tied } else { named };
            return Some(AnchorChoice::Ambiguous(pool.iter().map(|c| c.id).collect()));
        }
        tracing::trace!(
            target: "lambo::recall",
            anchor = %first.id,
            content = %first.content,
            "recall dispatch: resolved named anchor"
        );
        return Some(AnchorChoice::One(first.id));
    }

    if !lower_q.contains("security group") {
        return None;
    }
    let sg: Vec<NodeId> = graph
        .concepts()
        .filter(|c| {
            let upper = c.content.to_uppercase();
            upper.starts_with("SG-") || upper.contains(" SECURITY GROUP")
        })
        .map(|c| c.id)
        .collect();
    // Each `dependents(graph, *id)` walks the SG's incident edges, run twice
    // per recall (brief read + final lock); counts are precomputed so the
    // sort calls it once per SG instead of once per comparison.
    // Most structural dependents wins; equal-dependent SGs fall to the stable
    // issue-2 chain (canonical key ascending, NodeId ascending) because
    // concept-store iteration order is HashMap order and never run-stable
    // (remediation round 2; the count-only sort silently leaned on it).
    let mut sg: Vec<(usize, NodeId)> = sg
        .into_iter()
        .map(|id| (dependents(graph, id).len(), id))
        .collect();
    sg.sort_by(|a, b| {
        b.0.cmp(&a.0).then_with(|| {
            let key = |n: NodeId| match graph.node(n) {
                Some(crate::types::Node::Concept(c)) => Some(c.canonical_key.as_str()),
                _ => None,
            };
            tie_break_by_key(key(a.1), &a.1, key(b.1), &b.1)
        })
    });
    if let Some((_, id)) = sg.first() {
        tracing::trace!(
            target: "lambo::recall",
            anchor = %id,
            "recall dispatch: prose structural query, chose most-shared SG anchor"
        );
        return Some(AnchorChoice::One(*id));
    }
    None
}

/// The anchor text a structural answer reports: the normalized content, and
/// for a repository-scoped path its repository too, so a layered merge
/// aligns structural answers only for the same repository's file (#129).
fn anchor_label(c: &crate::types::Concept) -> String {
    match crate::graph::resource::repo_scope_of_key(&c.canonical_key) {
        Some(repo) => format!("{} (repo {repo:?})", anchor_text(&c.content)),
        None => anchor_text(&c.content),
    }
}

/// The warning-only answer to a structural question whose subject is
/// ambiguous between repositories (#129): no dependents are guessed; each
/// candidate is listed with its short id and repository, and the caller is
/// told to name the repository.
fn ambiguous_anchor_answer(graph: &Graph, ids: &[NodeId]) -> DetailedRecall {
    let mut text = String::new();
    let mut listed = Vec::new();
    for id in ids {
        if let Some(Node::Concept(c)) = graph.node(*id) {
            if text.is_empty() {
                text = c.content.clone();
            }
            let repo = match crate::graph::resource::repo_scope_of_key(&c.canonical_key) {
                Some(repo) => format!("repo {repo:?}"),
                None => "no repository".to_string(),
            };
            listed.push(format!("{} {} ({repo})", format::short_id(*id), c.content));
        }
    }
    let mut result = DetailedRecall::warn_only(format!(
        "recall: {text:?} names {} concepts in different repositories: {}; name the \
         repository in the question to ask about one",
        listed.len(),
        listed.join("; ")
    ));
    result.concept_count = Some(graph.concept_count());
    result
}

/// Normalized resolved subject, even when it has no dependents. The caller
/// must use its pipeline's graph snapshot, never reconstruct it after recall.
#[cfg(test)]
pub(crate) fn resolved_anchor_text(graph: &Graph, query: &str) -> Option<String> {
    resolved_anchor_text_from(graph, resolve_anchor_choice(graph, query).as_ref())
}

/// The resolved subject's normalized text, even when it has no dependents,
/// from a resolution already made on `graph` (#171: one resolution per
/// query). The caller must use its pipeline's graph snapshot, never
/// reconstruct it after recall.
pub(crate) fn resolved_anchor_text_from(
    graph: &Graph,
    choice: Option<&AnchorChoice>,
) -> Option<String> {
    let Some(AnchorChoice::One(id)) = choice else {
        return None;
    };
    match graph.node(*id) {
        Some(Node::Concept(c)) => Some(anchor_label(c)),
        _ => None,
    }
}

/// One query's anchor resolution, stamped with the graph epoch it was made at
/// (#171).
///
/// Recall asks three questions of a structural query's subject: may the store
/// gather be skipped (a brief graph read before the gather), does the
/// traversal dispatch fire (under the final graph read), and what is the
/// subject's text. Each used to resolve the anchor from scratch, an `O(N)`
/// scan of every concept's text, so a structural query paid it two or three
/// times. Resolving is a pure function of the graph and the query, and every
/// graph mutation advances [`Graph::epoch`] (the recall cache rests on the
/// same fact), so a resolution made at the epoch the final guard still shows
/// is the resolution that guard would make. A mutation in between (the gather
/// releases the lock) moves the epoch, and the dispatch resolves again rather
/// than answer from a graph it no longer holds.
#[derive(Clone, Debug)]
pub(crate) struct ResolvedAnchor {
    epoch: u64,
    choice: Option<AnchorChoice>,
}

impl ResolvedAnchor {
    /// Resolve `query`'s subject on `graph`.
    pub(crate) fn resolve(graph: &Graph, query: &str) -> Self {
        Self {
            epoch: graph.epoch(),
            choice: resolve_anchor_choice(graph, query),
        }
    }

    /// This resolution when `graph` is still at its epoch, else a fresh one.
    pub(crate) fn current(self, graph: &Graph, query: &str) -> Self {
        if self.epoch == graph.epoch() {
            self
        } else {
            Self::resolve(graph, query)
        }
    }

    /// What the subject resolved to.
    pub(crate) fn choice(&self) -> Option<&AnchorChoice> {
        self.choice.as_ref()
    }
}

/// Cheap in-memory predicate: would a structural dispatch fire for `query` on
/// `graph`? True iff the query classifies `Structural` AND its subject
/// resolves either to one anchor WITH at least one structural dependent or to
/// an ambiguous subject (#129: a tie between concepts of different
/// repositories, answered with a warning and no dependents). The daemon
/// routing uses this to decide whether the async store-gather can be skipped —
/// it skips the gather only when the dispatch is actually about to fire, so a
/// structural phrasing that cannot dispatch falls through to the FULL blend
/// (never a degraded keyword-only answer). The dispatch itself re-validates
/// under the final graph lock inside `try_structural`, so this is a
/// gather-skip decision, not a short-circuit of correctness. It answers for a
/// positive `top_k`; the daemon asks `fits_structural_with`, which also takes
/// the recall's `top_k`.
pub fn fits_structural(graph: &Graph, query: &str) -> bool {
    if !matches!(classify(query), RecallKind::Structural) {
        return false;
    }
    anchor_dispatches(graph, resolve_anchor_choice(graph, query).as_ref())
}

/// [`fits_structural`]'s anchor half for a recall of `top_k` hits, from a
/// resolution already made on `graph` for a query that classifies
/// `Structural` (#171). True exactly when [`try_structural_with`] would
/// answer on this graph: a single-anchor subject with no dependents, or one
/// at a `top_k` of 0 (#263: the traversal takes no dependent and declines),
/// is not dispatched, so the daemon does not skip the vector gather for it.
/// An ambiguous subject (a tie between concepts of different repositories,
/// or between a repository-scoped concept and an unscoped one) is
/// dispatched at any `top_k`, 0 included: its answer is the warning-only
/// one (#129).
pub(crate) fn fits_structural_with(
    graph: &Graph,
    choice: Option<&AnchorChoice>,
    top_k: usize,
) -> bool {
    match choice {
        Some(AnchorChoice::One(_)) if top_k == 0 => false,
        _ => anchor_dispatches(graph, choice),
    }
}

/// Whether a resolved subject has a traversal answer at any positive
/// `top_k`: a single anchor with at least one dependent, or an ambiguous one.
fn anchor_dispatches(graph: &Graph, choice: Option<&AnchorChoice>) -> bool {
    match choice {
        Some(AnchorChoice::One(anchor)) => !dependents(graph, *anchor).is_empty(),
        // #129: the dispatch answers an ambiguous subject itself, at any
        // `top_k`.
        Some(AnchorChoice::Ambiguous(_)) => true,
        None => false,
    }
}

/// The structural dependents of `anchor`, ranked by how strongly the graph
/// binds each to it.
///
/// Membership is the #36 dependents relation ([`format::dependents_of`]): a
/// concept depends on `anchor` when it is the source of a `Dependency` edge
/// into `anchor` or `anchor`'s `Hierarchical` child. Every such concept is
/// returned, including one that also depends on something else: the
/// delete-safety question is "what rests on this", and a dependent with a
/// second pillar still rests on this one. The set is exactly what
/// `blast_radius` counts, so the two agree. The anchor itself is never its
/// own dependent.
///
/// Score is the strongest weight among the edges declaring the dependence.
/// Ordering applies spec §10 canonical-first promotion, then strength, then
/// the issue-2 tie-break (canonical key ascending, node id ascending behind
/// it): the same partition and tie order `assemble` applies, so the traversal
/// answer orders identically to the blend.
pub fn dependents(graph: &Graph, anchor: NodeId) -> Vec<Scored<NodeId>> {
    let mut out: Vec<Scored<NodeId>> = format::dependents_of(graph, anchor)
        .into_iter()
        .map(|(id, w)| Scored::new(id, w))
        .collect();
    let is_canonical = |id: NodeId| {
        matches!(
            graph.node(id),
            Some(crate::types::Node::Concept(c))
                if c.canonization_status == CanonizationStatus::Canonical
        )
    };
    let key = |id: NodeId| match graph.node(id) {
        Some(Node::Concept(c)) => Some(c.canonical_key.as_str()),
        _ => None,
    };
    out.sort_by(|a, b| {
        is_canonical(b.item)
            .cmp(&is_canonical(a.item))
            .then_with(|| b.score.total_cmp(&a.score))
            .then_with(|| tie_break_by_key(key(a.item), &a.item, key(b.item), &b.item))
    });
    for s in &out {
        tracing::trace!(
            target: "lambo::recall",
            node = %s.item,
            score = s.score,
            "recall dispatch: structural dependent"
        );
    }
    out
}

/// Answer a structural query by traversal when possible.
///
/// Returns `Some(DetailedRecall)` only when the query is structural AND an
/// anchor resolves AND it has at least one dependent. Otherwise `None`
/// (refusal — caller falls through to the blended pipeline). The daemon
/// calls [`try_structural_with`] with the resolution it already holds; this
/// resolving form is the tests'.
#[cfg(test)]
pub(crate) fn try_structural(
    graph: &Graph,
    query: &str,
    top_k: usize,
    max_tokens: usize,
) -> Option<DetailedRecall> {
    if !matches!(classify(query), RecallKind::Structural) {
        return None;
    }
    try_structural_with(
        graph,
        query,
        resolve_anchor_choice(graph, query).as_ref(),
        top_k,
        max_tokens,
    )
}

/// Answer a structural query by traversal, from a resolution already made on
/// `graph` for a query that classifies `Structural` (#171: the daemon
/// resolves once per query). `Some` only when the subject resolves and has
/// at least one dependent, or is ambiguous (#129); otherwise `None`, and the
/// caller falls through to the blended pipeline.
pub(crate) fn try_structural_with(
    graph: &Graph,
    query: &str,
    choice: Option<&AnchorChoice>,
    top_k: usize,
    max_tokens: usize,
) -> Option<DetailedRecall> {
    let anchor = match choice? {
        AnchorChoice::One(id) => *id,
        // #129: never answer for whichever repository sorts first.
        AnchorChoice::Ambiguous(ids) => return Some(ambiguous_anchor_answer(graph, ids)),
    };
    let deps = dependents(graph, anchor);
    if deps.is_empty() {
        return None;
    }

    let radii = format::blast_radii(graph);
    let mut hits: Vec<RecallHit> = Vec::new();
    let mut detailed: Vec<DetailedHit> = Vec::new();
    let mut blocks: Vec<format::ContextBlock> = Vec::new();
    for s in deps.into_iter().take(top_k) {
        let crate::types::Node::Concept(c) = graph.node(s.item)? else {
            continue;
        };
        let canonical = format::load_bearing(c);
        let hit = RecallHit {
            node_id: c.id,
            content: c.content.clone(),
            concept_type: Some(c.concept_type),
            score: s.score,
            is_canonical: canonical,
            blast_radius: if canonical {
                Some(radii.get(&c.id).copied().unwrap_or(0))
            } else {
                None
            },
            repo_scope: crate::graph::resource::repo_scope_of_key(&c.canonical_key),
        };
        // Status from the same graph snapshot, typed annotation attached where
        // its producer is known (mirrors assemble). Status `None` is carried
        // as absent (the wire contract).
        let mut detailed_hit = DetailedHit::new(
            &hit,
            (c.canonization_status != CanonizationStatus::None).then_some(c.canonization_status),
        );
        detailed_hit.names = graph.display_names(c.id);
        // Canonical structural hits render the §13 load-bearing-pillar warning
        // exactly as the blended pipeline does (assemble), so the structural
        // and blend surfaces look identical: the line follows from the one
        // predicate (`format::load_bearing`) through `blast_radius: Some`.
        let mut lines: Vec<String> = Vec::new();
        if let Some(count) = hit.blast_radius {
            let text = format::blast_radius_warning(count);
            detailed_hit
                .annotations
                .push(Annotation::new(AnnotationKind::LoadBearing, text.clone()));
            lines.push(text);
        }
        blocks.push(
            format::ContextBlock::for_hit(&hit, &lines)
                .with_meta(&format::names_meta(&detailed_hit.names)),
        );
        hits.push(hit);
        detailed.push(detailed_hit);
    }
    if hits.is_empty() {
        return None;
    }

    // The shared budget cut (`format::fit_blocks`, the same one assemble
    // runs): whole blocks, longest prefix first, or the first block's
    // truncated head with its marker when it alone is too long (#130).
    let fitted = format::fit_blocks(&blocks, max_tokens, format::default_token_count);

    tracing::debug!(
        target: "lambo::recall",
        query = %query,
        hits = hits.len(),
        "recall dispatched dependency question to structural traversal"
    );
    // The headline names only the dependents the context actually renders
    // (kept whole blocks, plus a truncated first block, which the context
    // does show), not the pre-truncation hit set.
    let count = fitted.rendered();
    let mut warnings = Vec::new();
    let traversal = traversal_headline(count);
    warnings.push(traversal.clone());
    // `included_in_context` is recorded at the cut; the traversal explanation
    // is response-global — one annotation, never attached to a hit.
    let truncation = DetailedRecall::mark_context(&mut detailed, &fitted);
    Some(DetailedRecall {
        concept_count: Some(graph.concept_count()),
        anchor: match graph.node(anchor) {
            Some(Node::Concept(c)) => Some(anchor_label(c)),
            _ => None,
        },
        hits,
        context: fitted.context,
        truncation,
        warnings,
        // A dispatched structural query answers by traversal and skips the
        // phase-1 blend entirely, so there are no leg scores to report. Empty
        // here means "no leg ran", not "the legs were dropped".
        legs: Default::default(),
        // No blend ran, so there is no daemon share to withhold.
        cold_start: false,
        // #256: no leg ran, so neither has a best score to report.
        top_legs: Default::default(),
        confidence: None,
        detailed,
        response_annotations: vec![Annotation::new(AnnotationKind::Traversal, traversal)],
    })
}

/// The structural-dispatch headline (the `traversal` response annotation and
/// its warning line) for `count` rendered dependents. The layered merge
/// recomputes it after its own budget cut (#33 PR 2).
pub(crate) fn traversal_headline(count: usize) -> String {
    format!("recall: dependency question answered by graph traversal ({count} dependents)")
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "fixtures")]
    use parking_lot::RwLock;
    #[cfg(feature = "fixtures")]
    use std::sync::Arc;

    use crate::time::Timestamp;

    use super::*;
    use crate::graph::Graph;
    use crate::types::{
        AgentId, Concept, ConceptType, Edge, EdgeType, Interaction, RecallQuery, SessionId,
    };

    fn sid() -> SessionId {
        SessionId::from("t9-exhibit")
    }

    fn ts(min: i64) -> crate::time::Timestamp {
        Timestamp::new(1_752_000_000, 0).unwrap() + crate::time::SignedDuration::from_mins(min)
    }

    fn concept(id: u64, content: &str, ty: ConceptType) -> Concept {
        Concept {
            id: NodeId(uuid::Uuid::from_u64_pair(2, id)),
            session_id: sid(),
            content: content.to_string(),
            canonical_key: content.to_lowercase(),
            concept_type: ty,
            origin_interaction: NodeId(uuid::Uuid::from_u64_pair(1, 1)),
            origin_agent: AgentId::from("agent-a"),
            created_at: ts(0),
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

    fn edge(id: u64, src: u64, tgt: u64, ty: EdgeType, weight: f64) -> Edge {
        Edge {
            event_time: None,
            id: NodeId(uuid::Uuid::from_u64_pair(3, id)),
            session_id: sid(),
            source: NodeId(uuid::Uuid::from_u64_pair(2, src)),
            target: NodeId(uuid::Uuid::from_u64_pair(2, tgt)),
            edge_type: ty,
            weight,
            reinforcements: 1,
            created_at: ts(0),
            last_reinforced: ts(0),
        }
    }

    /// The cloudops-exhibit shape measured from the live Cockroach store
    /// (psql, 2026-08-17): `SG-Base-VPC` owns its four constraint rules and
    /// one real dependent, `RDS-Lambo-Demo-DB`, all via `Hierarchical`
    /// parent→child edges; `SG-PublicWeb` owns its rules. No concept content
    /// matches the prose of the two exemplar queries except the bare
    /// identifiers.
    fn exhibit() -> Graph {
        let mut g = Graph::new(sid());
        let i1 = Interaction {
            event_time: None,
            id: NodeId(uuid::Uuid::from_u64_pair(1, 1)),
            session_id: sid(),
            agent_id: AgentId::from("agent-a"),
            prompt_text: Some("provision network".into()),
            previous_id: None,
            created_at: ts(0),
        };
        g.insert_interaction(i1.clone()).unwrap();

        let concepts: &[(u64, &str, ConceptType)] = &[
            (10, "SG-Base-VPC", ConceptType::Entity),
            (
                11,
                "SG-Base-VPC = sg-071b52ffe5950efdf",
                ConceptType::Entity,
            ),
            (
                12,
                "SG-Base-VPC egress all protocols to 0.0.0.0/0",
                ConceptType::Constraint,
            ),
            (
                13,
                "SG-Base-VPC ingress all protocols from SG-Base-VPC",
                ConceptType::Constraint,
            ),
            (
                14,
                "SG-Base-VPC ingress tcp/5432 from SG-PublicWeb",
                ConceptType::Constraint,
            ),
            (20, "SG-PublicWeb", ConceptType::Entity),
            (
                21,
                "SG-PublicWeb = sg-0cf21b70c346eaa99",
                ConceptType::Entity,
            ),
            (
                22,
                "SG-PublicWeb egress all protocols to 0.0.0.0/0",
                ConceptType::Constraint,
            ),
            (30, "RDS-Lambo-Demo-DB", ConceptType::Entity),
            (
                31,
                "RDS-Lambo-Demo-DB = rds-lambo-demo-db.cm3yke2423t5.us-east-1.rds.amazonaws.com",
                ConceptType::Entity,
            ),
            (
                32,
                "RDS-Lambo-Demo-DB is not publicly accessible",
                ConceptType::Constraint,
            ),
        ];
        for (id, content, ty) in concepts {
            g.insert_concept(concept(*id, content, *ty), i1.id).unwrap();
        }

        // Structural edges (measured live): SG-Base-VPC → its rules/alias and
        // → RDS-Lambo-Demo-DB (Hierarchical); RDS → its own alias/constraints.
        let edges = [
            edge(1, 10, 12, EdgeType::Hierarchical, 4.5),
            edge(2, 10, 13, EdgeType::Hierarchical, 4.5),
            edge(3, 10, 14, EdgeType::Hierarchical, 4.5),
            edge(4, 10, 11, EdgeType::Hierarchical, 4.5),
            edge(5, 10, 30, EdgeType::Hierarchical, 9.5), // RDS depends on SG-Base-VPC
            edge(6, 30, 31, EdgeType::Hierarchical, 4.5),
            edge(7, 30, 32, EdgeType::Hierarchical, 4.0),
            // SG-PublicWeb owns its rules.
            edge(8, 20, 22, EdgeType::Hierarchical, 4.5),
            edge(9, 20, 21, EdgeType::Hierarchical, 4.5),
        ];
        for e in edges {
            g.upsert_edge(e).unwrap();
        }
        g
    }

    fn query(q: &str) -> RecallQuery {
        RecallQuery {
            query: q.into(),
            top_k: 5,
            max_tokens: 500,
            traversal_depth: 2,
        }
    }

    fn content_of(hits: &[RecallHit]) -> Vec<&str> {
        hits.iter().map(|h| h.content.as_str()).collect()
    }

    #[test]
    fn classifies_dependency_and_delete_safety_questions_structural() {
        assert_eq!(
            classify("what depends on SG-Base-VPC"),
            RecallKind::Structural
        );
        assert_eq!(
            classify("is it safe to delete the shared security group"),
            RecallKind::Structural
        );
        assert_eq!(
            classify("does anything depend on this"),
            RecallKind::Structural
        );
        // General questions stay general (refusal path).
        assert_eq!(classify("update user schema"), RecallKind::General);
        assert_eq!(classify("pagination"), RecallKind::General);
    }

    #[test]
    fn marker_bearing_non_dependency_questions_stay_general() {
        // A marker-bearing but genuinely lexical/vector question must NOT
        // route to the traversal. "independent" embeds the bare "depend"
        // substring and "references" is ordinary prose — both must stay
        // General, and must not dispatch.
        assert_eq!(
            classify("is the system independent of a single region"),
            RecallKind::General
        );
        assert_eq!(
            classify("the report references the changelog"),
            RecallKind::General
        );
        let g = exhibit();
        assert_eq!(
            try_structural(&g, "is the system independent of a single region", 5, 500),
            None,
            "a non-dependency marker-bearing question must not dispatch"
        );
    }

    /// #299: a marker counts only on word boundaries, so one glued to the end
    /// of a longer word or running into the next stays `General`, and does
    /// not dispatch even when the named subject has dependents. Mirrors
    /// `Dispatch.issue_queries_general`, `Dispatch.wb_inside_word`,
    /// `Dispatch.wb_into_word` and `Dispatch.general_blends_wb`
    /// (`formal/LamboProofs/Dispatch.lean`); the substring test these replace
    /// is pinned by `Dispatch.depends_only_structural` and
    /// `Dispatch.independents_of_structural`.
    #[test]
    fn markers_glued_into_longer_words_stay_general() {
        for q in [
            "the answer depends only on the score",
            "who are the independents of the senate",
            "the team somewhat uses the old schema",
            "is it unsafe to delete it",
            "co-dependents of the senate",
        ] {
            assert_eq!(classify(q), RecallKind::General, "{q}");
        }
        let g = exhibit();
        for q in [
            "who are the independents of SG-Base-VPC",
            "the answer depends only on SG-Base-VPC",
        ] {
            assert!(!fits_structural(&g, q), "{q}");
            assert_eq!(try_structural(&g, q, 5, 500), None, "{q}");
        }
    }

    /// #299: every marker standing alone or as whole words, in any case,
    /// still classifies `Structural`, and so do the docs' dependency
    /// questions. Mirrors `Dispatch.classifyWB_each_marker` and
    /// `Dispatch.classifyWB_marker`.
    #[test]
    fn every_marker_as_whole_words_classifies_structural() {
        for m in STRUCTURAL_MARKERS {
            for q in [
                m.to_string(),
                m.to_uppercase(),
                format!("is it {m} SG-Base-VPC?"),
                format!("({m}) db"),
                format!("x {m}: y"),
            ] {
                assert_eq!(classify(&q), RecallKind::Structural, "{q}");
            }
        }
        for q in [
            "what depends on X",
            "dependents of X",
            "blast radius of X",
            "is it safe to delete X",
            "what uses X",
            "does anything depend on this",
            "x depends-on y",
        ] {
            assert_eq!(classify(q), RecallKind::Structural, "{q}");
        }
    }

    #[test]
    fn issue306_classification_and_marker_spans_use_the_same_unicode_boundaries() {
        // NFC decomposes FORKING into a symbol followed by a combining
        // overlay. The overlay joins the first word when there is no space.
        for symbol in ["\u{2adc}", "\u{2add}\u{338}"] {
            let glued = format!("{symbol}DEPENDS ON Cafe\u{301}");
            assert_eq!(classify(&glued), RecallKind::General, "{glued:?}");
            assert!(marker_spans(&anchor_text(&glued)).is_empty());

            let spaced = format!("{symbol} DEPENDS ON Cafe\u{301}");
            assert_eq!(classify(&spaced), RecallKind::Structural, "{spaced:?}");
            let lower = anchor_text(&spaced);
            let spans = marker_spans(&lower);
            assert_eq!(spans.len(), 1);
            let (start, end) = spans[0];
            assert_eq!(&lower[start..end], "depends on");
        }
    }

    /// #299: anchor resolution measures a subject's distance from the
    /// marker occurrences the classifier counts, so a marker glued into a
    /// longer word no longer pulls the subject after it ahead of the one the
    /// real marker names.
    #[test]
    fn a_glued_marker_does_not_place_the_subject() {
        assert_eq!(marker_spans("is it unsafe to delete db"), vec![]);
        assert_eq!(marker_spans("what depends on db"), vec![(5, 15)]);
        let g = anchors(&[
            (10, "payments-queue", ConceptType::Entity),
            (11, "orders-queue", ConceptType::Entity),
        ]);
        assert_eq!(
            anchor_content(
                &g,
                "what depends on the payments-queue, not the unsafe to delete orders-queue"
            )
            .as_deref(),
            Some("payments-queue")
        );
    }

    #[test]
    fn dependency_question_returns_structural_dependent_by_traversal() {
        let g = exhibit();
        let result = try_structural(&g, "what depends on SG-Base-VPC", 5, 500)
            .expect("structural question must dispatch");
        let contents = content_of(&result.hits);
        assert!(
            contents.contains(&"RDS-Lambo-Demo-DB"),
            "the dependent must be surfaced, got {contents:?}"
        );
        // The traversal ranks the strongest-bound dependent first: RDS is
        // bound to SG-Base-VPC at weight 9.5 (> its rules' 4.5).
        assert_eq!(contents[0], "RDS-Lambo-Demo-DB");
        // The anchor itself is answered by traversal, not echoed back.
        assert!(!contents.contains(&"SG-Base-VPC"));
    }

    /// #263: the daemon's gather-skip predicate agrees with the dispatch at
    /// every `top_k`. A single anchor with dependents dispatches at 1 and not
    /// at 0 (the traversal takes no dependent and declines), so the vector
    /// gather is never skipped for a dispatch that cannot fire; an ambiguous
    /// subject is answered at any `top_k`, 0 included.
    #[test]
    fn the_gather_skip_predicate_matches_the_dispatch_at_every_top_k() {
        let g = exhibit();
        let q = "what depends on SG-Base-VPC";
        let anchor = ResolvedAnchor::resolve(&g, q);
        assert!(matches!(anchor.choice(), Some(AnchorChoice::One(_))));
        for top_k in [0, 1, 5] {
            assert_eq!(
                fits_structural_with(&g, anchor.choice(), top_k),
                try_structural_with(&g, q, anchor.choice(), top_k, 500).is_some(),
                "top_k {top_k}"
            );
        }
        assert!(!fits_structural_with(&g, anchor.choice(), 0));
        assert!(fits_structural_with(&g, anchor.choice(), 1));
        // The public predicate, which takes no `top_k`, answers for a
        // positive one.
        assert!(fits_structural(&g, q));

        let ids: Vec<NodeId> = g.concepts().take(2).map(|c| c.id).collect();
        let ambiguous = AnchorChoice::Ambiguous(ids);
        assert!(fits_structural_with(&g, Some(&ambiguous), 0));
        assert!(try_structural_with(&g, q, Some(&ambiguous), 0, 500).is_some());
    }

    #[test]
    fn delete_safety_question_returns_real_ranking_not_flat_floor() {
        let g = exhibit();
        let result = try_structural(&g, "is it safe to delete the shared security group", 5, 500)
            .expect("delete-safety question must dispatch");
        let scores: Vec<f64> = result.hits.iter().map(|h| h.score).collect();
        assert!(result.hits.len() >= 2, "expected a ranked dependent set");
        let distinct: std::collections::HashSet<u64> = scores.iter().map(|s| s.to_bits()).collect();
        assert!(
            distinct.len() > 1,
            "scores must not be a flat constant floor, got {scores:?}"
        );
        // Scores are descending (a real ranking).
        assert!(scores.windows(2).all(|w| w[0] >= w[1]));
    }

    #[test]
    fn general_question_is_refused_and_falls_through_to_blend() {
        let g = exhibit();
        // Not structural: dispatch refuses.
        assert_eq!(
            try_structural(&g, "update user schema", 5, 500),
            None,
            "a general question must NOT be answered by traversal"
        );
        // And a structural phrasing with no resolvable anchor refuses too.
        assert_eq!(
            try_structural(&g, "what depends on nothing-imaginary", 5, 500),
            None
        );
    }

    /// Remediation round 2: among same-type, equal-length substring matches
    /// the anchor must not fall to the run-minted id. `alpha`/`gamma` are both
    /// five bytes and compare OPPOSITE to their ids, so the old
    /// `(type, length, id)` rank picked `gamma`; the extended chain compares
    /// content first.
    #[test]
    fn anchor_substring_ties_break_on_content_ahead_of_id() {
        let mut g = Graph::new(sid());
        let i1 = Interaction {
            event_time: None,
            id: NodeId(uuid::Uuid::from_u64_pair(1, 1)),
            session_id: sid(),
            agent_id: AgentId::from("agent-a"),
            prompt_text: Some("q".into()),
            previous_id: None,
            created_at: ts(0),
        };
        let i1_id = i1.id;
        g.insert_interaction(i1.clone()).unwrap();
        // `alpha` rides the LARGER id; `gamma` the smaller one.
        let alpha = concept(9, "alpha", ConceptType::Entity);
        let alpha_id = alpha.id;
        let gamma = concept(8, "gamma", ConceptType::Entity);
        g.insert_concept(alpha, i1_id).unwrap();
        g.insert_concept(gamma, i1_id).unwrap();

        assert_eq!(
            resolve_anchor(&g, "zz alpha yy gamma zz"),
            Some(alpha_id),
            "equal (type, length) matches compare content before the run-minted id"
        );
    }

    /// Remediation round 2: equal-dependent SG anchors must not lean on
    /// concept-store iteration order (`Graph::concepts` is a HashMap view, so
    /// the old count-only stable sort was not run-stable). Both SGs here have
    /// zero dependents and keys ordered opposite to ids; the pick must be the
    /// smaller canonical key whichever way the concepts went into the graph.
    #[test]
    fn sg_prose_anchor_ties_break_on_canonical_key_ahead_of_id() {
        let build = |alpha_first: bool| -> Graph {
            let mut g = Graph::new(sid());
            let i1 = Interaction {
                event_time: None,
                id: NodeId(uuid::Uuid::from_u64_pair(1, 1)),
                session_id: sid(),
                agent_id: AgentId::from("agent-a"),
                prompt_text: Some("q".into()),
                previous_id: None,
                created_at: ts(0),
            };
            let i1_id = i1.id;
            g.insert_interaction(i1.clone()).unwrap();
            // `SG-Alpha` rides the LARGER id; `SG-Beta` the smaller one.
            let alpha = concept(9, "SG-Alpha", ConceptType::Entity);
            let beta = concept(8, "SG-Beta", ConceptType::Entity);
            let (first, second) = if alpha_first {
                (alpha, beta)
            } else {
                (beta, alpha)
            };
            g.insert_concept(first, i1_id).unwrap();
            g.insert_concept(second, i1_id).unwrap();
            g
        };
        let expected = NodeId(uuid::Uuid::from_u64_pair(2, 9)); // key "sg-alpha"
        for alpha_first in [true, false] {
            assert_eq!(
                resolve_anchor(&build(alpha_first), "which security group is most shared"),
                Some(expected),
                "equal-dependent SGs follow canonical key, not store iteration order"
            );
        }
    }

    /// A graph of `(id, content, type)` concepts, each the sole structural
    /// source of one dependent (id + 100, content `"<content> consumer"`), so
    /// whichever concept anchors, `try_structural` dispatches and its first
    /// hit names the anchor.
    fn anchors(concepts: &[(u64, &str, ConceptType)]) -> Graph {
        let mut g = Graph::new(sid());
        let i1 = Interaction {
            event_time: None,
            id: NodeId(uuid::Uuid::from_u64_pair(1, 1)),
            session_id: sid(),
            agent_id: AgentId::from("agent-a"),
            prompt_text: Some("q".into()),
            previous_id: None,
            created_at: ts(0),
        };
        g.insert_interaction(i1.clone()).unwrap();
        for (n, (id, content, ty)) in concepts.iter().enumerate() {
            g.insert_concept(concept(*id, content, *ty), i1.id).unwrap();
            let dep = format!("{content} consumer");
            g.insert_concept(concept(id + 100, &dep, ConceptType::Logic), i1.id)
                .unwrap();
            g.upsert_edge(edge(n as u64 + 1, id + 100, *id, EdgeType::Dependency, 5.0))
                .unwrap();
        }
        g
    }

    fn anchor_content(g: &Graph, query: &str) -> Option<String> {
        resolve_anchor(g, query).map(|id| match g.node(id) {
            Some(Node::Concept(c)) => c.content.clone(),
            other => panic!("anchor is not a concept: {other:?}"),
        })
    }

    #[test]
    fn separate_names_choose_the_subject_nearest_after_the_marker() {
        let g = anchors(&[
            (10, "SG-Base-VPC", ConceptType::Entity),
            (11, "VPC-Enterprise-Prod", ConceptType::Resource),
        ]);
        for marker in ["safe to delete", "depends on", "dependents of", "what uses"] {
            let q = format!("is it {marker} SG-Base-VPC in VPC-Enterprise-Prod");
            assert_eq!(anchor_content(&g, &q).as_deref(), Some("SG-Base-VPC"));
            assert_eq!(
                content_of(&try_structural(&g, &q, 10, 500).unwrap().hits),
                vec!["SG-Base-VPC consumer"]
            );
        }
        assert_eq!(
            anchor_content(&g, "SG-Base-VPC depends on VPC-Enterprise-Prod").as_deref(),
            Some("VPC-Enterprise-Prod")
        );
    }

    #[test]
    fn identifier_components_do_not_anchor_underscore_or_hyphen_names() {
        let g = anchors(&[
            (10, "db", ConceptType::Entity),
            (11, "SG-Base", ConceptType::Entity),
        ]);
        for q in ["what depends on user_db", "what depends on SG-Base-VPC"] {
            assert_eq!(anchor_content(&g, q), None, "{q}");
        }
        assert_eq!(
            anchor_content(&g, "what depends on (SG-Base) - db").as_deref(),
            Some("SG-Base")
        );
    }

    #[test]
    fn uppercase_scaffolding_acronyms_require_an_exact_uppercase_occurrence() {
        for name in ["IT", "CAN", "OR", "DO", "IS", "MY", "IF", "ANY"] {
            let g = anchors(&[(10, name, ConceptType::Entity)]);
            assert_eq!(
                anchor_content(&g, &format!("what depends on {name}")).as_deref(),
                Some(name)
            );
            assert_eq!(
                anchor_content(&g, &format!("what depends on {}", name.to_lowercase())),
                None
            );
            assert_eq!(anchor_content(&g, "is it safe to delete unknown"), None);
        }
        let g = anchors(&[
            (10, "IS", ConceptType::Entity),
            (11, "queue", ConceptType::Entity),
        ]);
        assert_eq!(
            anchor_content(&g, "is it safe to delete queue in IS").as_deref(),
            Some("queue")
        );
        for name in [
            "that", "with", "from", "by", "at", "how", "who", "when", "will", "i", "we",
        ] {
            let g = anchors(&[(10, name, ConceptType::Entity)]);
            assert_eq!(anchor_content(&g, &format!("what depends on {name}")), None);
        }
    }

    #[test]
    fn normalized_accents_combining_marks_and_sigma_preserve_word_boundaries() {
        let g = anchors(&[
            (10, "café", ConceptType::Entity),
            (11, "ΟΣ", ConceptType::Entity),
            (12, "x", ConceptType::Entity),
        ]);
        assert_eq!(
            anchor_content(&g, "what depends on cafe\u{301}").as_deref(),
            Some("café")
        );
        assert_eq!(
            anchor_content(&g, "what depends on ΟΣ").as_deref(),
            Some("ΟΣ")
        );
        assert_eq!(
            anchor_content(&g, "what depends on οσ").as_deref(),
            Some("ΟΣ")
        );
        assert_eq!(anchor_content(&g, "what depends on x\u{307}y"), None);
        let decomposed = anchors(&[(10, "cafe\u{301}", ConceptType::Entity)]);
        assert_eq!(
            anchor_content(&decomposed, "what depends on CAFÉ").as_deref(),
            Some("cafe\u{301}")
        );
    }

    #[test]
    fn punctuation_only_concepts_never_anchor() {
        let g = anchors(&[
            (10, "?", ConceptType::Entity),
            (11, "...", ConceptType::Resource),
            (12, "_", ConceptType::Entity),
            (13, "---", ConceptType::Resource),
        ]);
        assert_eq!(anchor_content(&g, "what depends on unknown...?_ ---"), None);
    }

    #[test]
    fn marker_overlapping_clause_cannot_hide_its_named_subject() {
        let g = anchors(&[
            (10, "safe to delete db", ConceptType::Logic),
            (11, "db", ConceptType::Entity),
        ]);
        assert_eq!(
            anchor_content(&g, "is it safe to delete db").as_deref(),
            Some("db")
        );
        // An internal marker must not move a real subject behind later names.
        let g = anchors(&[
            (10, "blast radius report", ConceptType::Resource),
            (11, "db", ConceptType::Entity),
        ]);
        let q = "what depends on blast radius report and db";
        assert_eq!(
            anchor_content(&g, q).as_deref(),
            Some("blast radius report")
        );
        assert_eq!(
            content_of(&try_structural(&g, q, 10, 500).unwrap().hits),
            vec!["blast radius report consumer"]
        );
    }

    #[test]
    fn repetitive_anchor_spans_and_oversized_queries_refuse_in_bounded_time() {
        let names: Vec<_> = (1..=30).map(|n| vec!["x"; n].join(" ")).collect();
        let concepts: Vec<_> = names
            .iter()
            .enumerate()
            .map(|(n, s)| (n as u64 + 10, s.as_str(), ConceptType::Entity))
            .collect();
        let g = anchors(&concepts);
        let q = format!("what depends on {}", "x ".repeat(8000));
        let start = std::time::Instant::now();
        assert_eq!(anchor_content(&g, &q), None);
        assert!(
            start.elapsed() < std::time::Duration::from_secs(1),
            "bounded repeated spans took {:?}",
            start.elapsed()
        );
        assert_eq!(
            anchor_content(&g, &format!("what depends on {}", "x ".repeat(9000))),
            None
        );
        assert!(word_bounded_spans(&q, "x").len() <= MAX_ANCHOR_SPANS + 1);
    }

    #[test]
    fn traversal_subject_metadata_survives_later_graph_mutations() {
        let mut g = anchors(&[(10, "db", ConceptType::Entity)]);
        let q = "what depends on db cache";
        let answer = try_structural(&g, q, 10, 500).unwrap();
        assert_eq!(answer.anchor.as_deref(), Some("db"));
        let longer = concept(11, "db cache", ConceptType::Entity);
        let origin = longer.origin_interaction;
        g.insert_concept(longer, origin).unwrap();
        assert_eq!(resolved_anchor_text(&g, q).as_deref(), Some("db cache"));
        assert_eq!(answer.anchor.as_deref(), Some("db"));
        assert!(serde_json::to_value(&answer)
            .unwrap()
            .get("anchor")
            .is_none());
    }

    #[test]
    fn word_bounded_spans_need_word_edges_and_see_overlaps() {
        assert_eq!(word_bounded_spans("dbadmin db", "db"), vec![(8, 10)]);
        assert_eq!(word_bounded_spans("dbadmin", "db"), vec![]);
        assert_eq!(word_bounded_spans("user_db", "db"), vec![]);
        // Overlapping occurrences are all tried: a non-overlapping scan
        // would stop after (0, 5) and miss (3, 8).
        assert_eq!(
            word_bounded_spans("aa aa aa", "aa aa"),
            vec![(0, 5), (3, 8)]
        );
        // A punctuation edge is its own delimiter.
        assert_eq!(word_bounded_spans("prod.env", ".env"), vec![(4, 8)]);
        assert_eq!(word_bounded_spans("", "db"), vec![]);
        assert_eq!(word_bounded_spans("db", ""), vec![]);
    }

    /// The reported bug: a short concept embedded in a longer word anchored
    /// any structural query, admitting all its dependents.
    #[test]
    fn short_concept_inside_a_longer_word_does_not_anchor() {
        let g = anchors(&[
            (10, "db", ConceptType::Entity),
            (11, "a", ConceptType::Entity),
        ]);
        assert_eq!(anchor_content(&g, "what depends on dbadmin"), None);
        assert_eq!(
            try_structural(&g, "what depends on dbadmin", 5, 500),
            None,
            "an embedded short concept must not dispatch the traversal"
        );
        assert!(!fits_structural(&g, "what depends on dbadmin"));
        // "a" is a stop word as well as a substring of "what"/"safe": it never
        // anchors on scaffolding.
        assert_eq!(anchor_content(&g, "is it safe to delete a cache"), None);
    }

    /// A short concept that IS a whole word in the query still anchors when
    /// it is the only (hence best) match.
    #[test]
    fn short_whole_word_concept_anchors_when_it_is_the_best_match() {
        let g = anchors(&[
            (10, "db", ConceptType::Entity),
            (11, "id", ConceptType::Entity),
        ]);
        assert_eq!(
            anchor_content(&g, "what depends on db").as_deref(),
            Some("db")
        );
        assert_eq!(
            anchor_content(&g, "what depends on DB?").as_deref(),
            Some("db")
        );
        assert_eq!(
            anchor_content(&g, "blast radius of the id").as_deref(),
            Some("id")
        );
        let hit = try_structural(&g, "what depends on db", 5, 500).expect("dispatches");
        assert_eq!(content_of(&hit.hits), vec!["db consumer"]);
    }

    /// The intended longer anchor wins over a short concept that is one of
    /// its words, whatever the short one's type.
    #[test]
    fn the_longer_named_anchor_wins_over_a_word_inside_it() {
        for long_ty in [ConceptType::Entity, ConceptType::Logic] {
            let g = anchors(&[
                (10, "db", ConceptType::Entity),
                (11, "user db schema", long_ty),
                (12, "schema", ConceptType::Entity),
            ]);
            assert_eq!(
                anchor_content(&g, "what depends on user db schema").as_deref(),
                Some("user db schema"),
                "{long_ty:?}"
            );
            let hit =
                try_structural(&g, "what depends on user db schema", 5, 500).expect("dispatches");
            assert_eq!(content_of(&hit.hits), vec!["user db schema consumer"]);
            // The short concept still anchors where it stands alone.
            assert_eq!(
                anchor_content(&g, "what depends on user db schema or db").as_deref(),
                Some("user db schema"),
                "the first named subject wins over a later free-standing db"
            );
        }
        // Disjoint Entity matches: the longer (more specific) one wins.
        let g = anchors(&[
            (10, "cache", ConceptType::Entity),
            (11, "orders queue", ConceptType::Entity),
        ]);
        assert_eq!(
            anchor_content(&g, "what depends on cache and orders queue").as_deref(),
            Some("cache")
        );
    }

    #[test]
    fn multibyte_anchors_match_on_unicode_word_boundaries() {
        let g = anchors(&[
            (10, "café", ConceptType::Entity),
            (11, "Café-DB", ConceptType::Entity),
            (12, "数据", ConceptType::Entity),
            (13, "Ωmega", ConceptType::Entity),
        ]);
        // Case-insensitive across a multibyte letter; "café" is a word of the
        // longer match and drops.
        assert_eq!(
            anchor_content(&g, "what depends on CAFÉ-DB now").as_deref(),
            Some("Café-DB")
        );
        // An accented letter is a word character: no match inside "cafébar".
        assert_eq!(anchor_content(&g, "what depends on cafébar"), None);
        // CJK runs are one word: "数据" does not match inside "数据库".
        assert_eq!(anchor_content(&g, "what depends on 数据库"), None);
        assert_eq!(
            anchor_content(&g, "what depends on 数据").as_deref(),
            Some("数据")
        );
        assert_eq!(
            anchor_content(&g, "blast radius of ωMEGA?").as_deref(),
            Some("Ωmega")
        );
        assert_eq!(anchor_content(&g, "blast radius of ωmegas"), None);
    }

    #[test]
    fn punctuation_and_path_anchors_match_inside_a_query() {
        let g = anchors(&[
            (10, "src/main.rs", ConceptType::Resource),
            (11, "main.rs", ConceptType::Resource),
            (12, ".env", ConceptType::Resource),
            (13, "rs", ConceptType::Entity),
        ]);
        assert_eq!(
            anchor_content(&g, "what depends on src/main.rs?").as_deref(),
            Some("src/main.rs")
        );
        assert_eq!(
            anchor_content(&g, "what depends on `src/main.rs`").as_deref(),
            Some("src/main.rs")
        );
        assert_eq!(
            anchor_content(&g, "blast radius of main.rs").as_deref(),
            Some("main.rs")
        );
        assert_eq!(
            anchor_content(&g, "what uses .env").as_deref(),
            Some(".env")
        );
        assert_eq!(
            anchor_content(&g, "what uses config/.env").as_deref(),
            Some(".env")
        );
        // "main.rs" must not match inside "domain.rs".
        assert_eq!(
            anchor_content(&g, "what depends on domain.rs").as_deref(),
            Some("rs"),
            "only the whole-word rs matches"
        );
    }

    /// The question's own wording never anchors: a concept named like a
    /// marker phrase, or made only of function words, is skipped.
    #[test]
    fn marker_and_stop_word_concepts_do_not_anchor_on_question_scaffolding() {
        let g = anchors(&[
            (10, "blast radius", ConceptType::Entity),
            (11, "user schema", ConceptType::Entity),
            (12, "it", ConceptType::Entity),
            (13, "the", ConceptType::Entity),
        ]);
        assert_eq!(
            anchor_content(&g, "blast radius of user schema").as_deref(),
            Some("user schema")
        );
        assert_eq!(
            anchor_content(&g, "is it safe to delete the payments queue"),
            None
        );
        // Any "blast radius" in a query is itself a marker occurrence, so the
        // bare concept never anchors; a longer concept that only starts with
        // the marker words is not inside the marker span and does.
        assert_eq!(anchor_content(&g, "what depends on blast radius"), None);
        let g = anchors(&[(14, "blast radius report", ConceptType::Resource)]);
        assert_eq!(
            anchor_content(&g, "what depends on blast radius report").as_deref(),
            Some("blast radius report")
        );
    }

    #[test]
    fn instrumentation_reports_per_hit_arm_contributions() {
        use crate::test_util::capture_logs;

        let g = exhibit();
        let (logs, _guard) = capture_logs(tracing::Level::TRACE);

        // Drive the REAL general pipeline over the same graph to expose the
        // per-hit d/r/final contributions (the instrumentation in `assemble`),
        // plus the dispatch classification trace.
        let mut index = crate::graph::index::InvertedIndex::new();
        for c in g.concepts() {
            index.add(c);
        }
        let phase1 = crate::recall::candidates::candidates(
            &g,
            &index,
            crate::recall::candidates::Phase1Input::default(),
            "what depends on SG-Base-VPC",
            5,
        );
        let expanded = crate::recall::expand::expand(&g, phase1.clone(), 2);
        let _blended = crate::recall::assemble::assemble(
            &g,
            &expanded,
            &phase1,
            &crate::types::ScoreTable::default(),
            &std::collections::HashMap::new(),
            &query("what depends on SG-Base-VPC"),
            crate::config::RecallWeights::default(),
            ts(0),
            crate::recall::assemble::default_token_count,
        );
        let result = try_structural(&g, "what depends on SG-Base-VPC", 5, 500)
            .expect("structural question must dispatch");
        assert!(
            content_of(&result.hits).contains(&"RDS-Lambo-Demo-DB"),
            "the dependent must be surfaced in result.hits (N3)"
        );

        let text = logs.contents();
        assert!(
            text.contains("recall dispatch: classified query arm"),
            "dispatch classification must be instrumented"
        );
        assert!(
            text.contains("recall arm"),
            "per-hit arm contributions must be instrumented, got: {text}"
        );
        // The structural dependent must be visible in the instrumented output.
        assert!(
            text.contains("RDS-Lambo-Demo-DB"),
            "the dependent must appear in instrumented output, got: {text}"
        );
    }

    #[cfg(feature = "fixtures")]
    #[tokio::test]
    async fn recall_entry_dispatches_structural_query() {
        // End-to-end through Daemon::recall: a structural query short-circuits
        // to the traversal answer.
        use crate::daemon::Daemon;
        use crate::recall::cache::SharedRecallCache;

        let g = exhibit();
        let graph = Arc::new(RwLock::new(g));
        let mut index = crate::graph::index::InvertedIndex::new();
        for c in graph.read().concepts() {
            index.add(c);
        }
        let daemon = Daemon::new(
            graph.clone(),
            crate::config::ScoringWeights::default(),
            std::time::Duration::from_millis(1000),
        )
        .with_index(Arc::new(RwLock::new(index)));

        let store = crate::fixtures::load_store("session-rest-api").unwrap();
        let cache = SharedRecallCache::new();
        let res = daemon
            .recall(
                &sid(),
                query("what depends on SG-Base-VPC"),
                &store,
                None,
                crate::config::RecallWeights::default(),
                &cache,
            )
            .await;
        let contents: Vec<&str> = res.hits.iter().map(|h| h.content.as_str()).collect();
        assert!(
            contents.contains(&"RDS-Lambo-Demo-DB"),
            "Daemon::recall must dispatch the dependency question, got {contents:?}"
        );
    }

    /// #171: a structural recall resolves its anchor once, whether the
    /// dispatch fires (gather skipped, traversal answer) or not (a structural
    /// phrasing whose subject has no dependents falls through to the blend
    /// and still reports its subject). It used to resolve two or three times.
    #[cfg(feature = "fixtures")]
    #[tokio::test]
    async fn a_structural_recall_resolves_its_anchor_once() {
        use crate::daemon::Daemon;
        use crate::recall::cache::SharedRecallCache;

        let graph = Arc::new(RwLock::new(exhibit()));
        let mut index = crate::graph::index::InvertedIndex::new();
        for c in graph.read().concepts() {
            index.add(c);
        }
        let daemon = Daemon::new(
            graph.clone(),
            crate::config::ScoringWeights::default(),
            std::time::Duration::from_secs(3600),
        )
        .with_index(Arc::new(RwLock::new(index)));
        let store = crate::fixtures::load_store("session-rest-api").unwrap();
        let cache = SharedRecallCache::new();
        let leaf_q = "what depends on RDS-Lambo-Demo-DB is not publicly accessible";
        let expected_anchor = resolved_anchor_text(&graph.read(), leaf_q);
        assert!(expected_anchor.is_some(), "the leaf query names a subject");
        assert!(
            !fits_structural(&graph.read(), leaf_q),
            "and the subject has no dependents"
        );
        for (q, dispatched) in [("what depends on SG-Base-VPC", true), (leaf_q, false)] {
            ANCHOR_RESOLUTIONS.with(|n| n.set(0));
            let res = daemon
                .recall_detailed(
                    &sid(),
                    query(q),
                    &store,
                    None,
                    crate::config::RecallWeights::default(),
                    &cache,
                )
                .await;
            assert_eq!(ANCHOR_RESOLUTIONS.with(|n| n.get()), 1, "{q}");
            let traversal = res
                .response_annotations
                .iter()
                .any(|a| a.kind == crate::recall::detail::AnnotationKind::Traversal);
            assert_eq!(traversal, dispatched, "{q}");
            if !dispatched {
                assert_eq!(res.anchor, expected_anchor, "{q}");
            }
        }
    }

    /// The reuse is keyed on the epoch: a write between the gather-skip check
    /// and the dispatch makes the dispatch resolve again, on the graph it
    /// actually holds, and an unchanged graph reuses the first answer.
    #[test]
    fn a_resolved_anchor_is_reused_only_at_its_epoch() {
        let mut g = exhibit();
        let q = "what depends on SG-Base-VPC";
        let first = ResolvedAnchor::resolve(&g, q);
        assert!(matches!(first.choice(), Some(AnchorChoice::One(_))));

        ANCHOR_RESOLUTIONS.with(|n| n.set(0));
        let same = first.clone().current(&g, q);
        assert_eq!(
            ANCHOR_RESOLUTIONS.with(|n| n.get()),
            0,
            "same epoch: reused"
        );
        assert_eq!(same.choice(), first.choice());

        // Retire the anchor's concept: the stale resolution names a node
        // that no longer answers, and the epoch moved.
        let Some(AnchorChoice::One(id)) = first.choice().cloned() else {
            unreachable!()
        };
        g.remove_node(id).unwrap();
        let moved = first.current(&g, q);
        assert_eq!(
            ANCHOR_RESOLUTIONS.with(|n| n.get()),
            1,
            "epoch moved: resolved again"
        );
        assert_eq!(moved.choice().cloned(), resolve_anchor_choice(&g, q));
        assert_ne!(moved.choice(), Some(&AnchorChoice::One(id)));
    }

    /// A dedicated structural graph: a canonical `users handler` and a plain
    /// `payments handler` both depend on `app router`,
    /// so the traversal answer exercises a load-bearing annotation and a
    /// full status on structural hits.
    fn structural_exhibit() -> Graph {
        let mut g = Graph::new(sid());
        let i1 = NodeId(uuid::Uuid::from_u64_pair(1, 1));
        g.insert_interaction(Interaction {
            event_time: None,
            id: i1,
            session_id: sid(),
            agent_id: AgentId::from("agent-a"),
            prompt_text: Some("route the API".into()),
            previous_id: None,
            created_at: ts(0),
        })
        .unwrap();
        for (id, content) in [
            (1u64, "app router"),
            (2, "users handler"),
            (3, "payments handler"),
        ] {
            g.insert_concept(concept(id, content, ConceptType::Entity), i1)
                .unwrap();
        }
        // Walk the users handler to Canonical through the audited path.
        for (from, to) in [
            (CanonizationStatus::None, CanonizationStatus::Candidate),
            (CanonizationStatus::Candidate, CanonizationStatus::Venerable),
            (CanonizationStatus::Venerable, CanonizationStatus::Canonical),
        ] {
            g.apply_canonization_transition(crate::types::CanonizationEvent {
                id: NodeId::new(),
                session_id: sid(),
                node_id: NodeId(uuid::Uuid::from_u64_pair(2, 2)),
                from_status: from,
                to_status: to,
                blast_radius: None,
                last_demotion_time: None,
                occurred_at: ts(0),
                reason: None,
            })
            .unwrap();
        }
        // Both handlers depend on the router: a Dependency edge's source
        // rests on its target (#36).
        g.upsert_edge(edge(1, 2, 1, EdgeType::Dependency, 5.0))
            .unwrap();
        g.upsert_edge(edge(2, 3, 1, EdgeType::Dependency, 3.0))
            .unwrap();
        g
    }

    /// The structural payload golden — a dispatched dependency question carries
    /// one hit with a `load_bearing` annotation (its Canonical status from
    /// the same graph snapshot), one annotation-free hit, and the traversal
    /// explanation as a single response-global annotation.
    #[test]
    fn h3_structural_payload_matches_golden() {
        let g = structural_exhibit();
        let result = try_structural(&g, "what depends on app router", 5, 500)
            .expect("structural question must dispatch");

        assert_eq!(result.response_annotations.len(), 1);
        assert_eq!(
            result.response_annotations[0].kind,
            AnnotationKind::Traversal
        );
        assert_eq!(
            result.response_annotations[0].text,
            "recall: dependency question answered by graph traversal (2 dependents)"
        );
        let users = result
            .detailed
            .iter()
            .find(|h| h.content == "users handler")
            .unwrap();
        assert_eq!(users.status, Some(CanonizationStatus::Canonical));
        assert_eq!(users.annotations[0].kind, AnnotationKind::LoadBearing);
        let payments = result
            .detailed
            .iter()
            .find(|h| h.content == "payments handler")
            .unwrap();
        assert!(payments.annotations.is_empty());
        // #308: the chain `format::load_bearing` feeds. A structural hit is
        // Canonical exactly when it carries a blast radius, and exactly then
        // it carries the load-bearing line, which states that radius.
        for (hit, d) in result.hits.iter().zip(&result.detailed) {
            assert_eq!(hit.node_id, d.node_id);
            assert_eq!(hit.is_canonical, hit.blast_radius.is_some(), "{hit:?}");
            assert_eq!(
                hit.is_canonical,
                d.status == Some(CanonizationStatus::Canonical)
            );
            let lines: Vec<String> = d
                .annotations
                .iter()
                .filter(|a| a.kind == AnnotationKind::LoadBearing)
                .map(|a| a.text.clone())
                .collect();
            let want: Vec<String> = hit
                .blast_radius
                .map(format::blast_radius_warning)
                .into_iter()
                .collect();
            assert_eq!(lines, want, "{hit:?}");
        }
        assert!(result.detailed.iter().all(|h| h.included_in_context));
        // Response-global explanations never appear as hit annotations.
        assert!(result.detailed.iter().all(|h| !h
            .annotations
            .iter()
            .any(|a| a.kind == AnnotationKind::Traversal)));

        let actual = serde_json::to_value(&result).expect("payload serializes");
        let golden_path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/fixtures/recall-h3-goldens.json"
        );
        let golden: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(golden_path).expect("golden fixture present"),
        )
        .expect("golden parses");
        assert_eq!(
            actual, golden["structural"],
            "structural structured payload must match the golden"
        );
    }

    // -----------------------------------------------------------------------
    // #130: the shared budget cut (`format::fit_blocks`)
    // -----------------------------------------------------------------------

    /// A 6 KB `big handler` (the strongest dependent, so ranked first) and a
    /// short `payments handler` both depend on `app router` (#36).
    fn oversized_first_dependent() -> Graph {
        let mut g = Graph::new(sid());
        let i1 = NodeId(uuid::Uuid::from_u64_pair(1, 1));
        g.insert_interaction(Interaction {
            event_time: None,
            id: i1,
            session_id: sid(),
            agent_id: AgentId::from("agent-a"),
            prompt_text: Some("route the API".into()),
            previous_id: None,
            created_at: ts(0),
        })
        .unwrap();
        let big = format!("big handler {}", "détail 🦀 ".repeat(500));
        for (id, content) in [
            (1u64, "app router".to_string()),
            (2, big),
            (3, "payments handler".to_string()),
        ] {
            g.insert_concept(concept(id, &content, ConceptType::Entity), i1)
                .unwrap();
        }
        // Both handlers depend on the router: a Dependency edge's source
        // rests on its target (#36).
        g.upsert_edge(edge(1, 2, 1, EdgeType::Dependency, 5.0))
            .unwrap();
        g.upsert_edge(edge(2, 3, 1, EdgeType::Dependency, 3.0))
            .unwrap();
        g
    }

    /// The blocks a result's hits render, as `fit_blocks` takes them.
    fn rendered_blocks(result: &DetailedRecall) -> Vec<format::ContextBlock> {
        result
            .detailed
            .iter()
            .zip(&result.hits)
            .map(|(d, h)| {
                let lines: Vec<String> = d.annotations.iter().map(|a| a.text.clone()).collect();
                let block = format::ContextBlock::for_hit(h, &lines);
                assert_eq!(block.text, format::render_detailed_block(d));
                block
            })
            .collect()
    }

    #[test]
    fn structural_oversized_first_dependent_is_truncated_not_dropped() {
        let g = oversized_first_dependent();
        let result = try_structural(&g, "what depends on app router", 5, 500)
            .expect("structural question must dispatch");
        assert_eq!(result.hits.len(), 2, "hits are never cut by the budget");
        assert!(result.hits[0].content.starts_with("big handler"));

        let big_id = format::short_id(result.hits[0].node_id);
        assert!(
            result.context.starts_with("big handler détail"),
            "{}",
            result.context
        );
        assert!(
            result
                .context
                .ends_with(&format!("lambo_inspect {big_id} for the full concept]")),
            "{}",
            result.context
        );
        // The label survives the cut: content head, `…`, then the block's own
        // label line.
        assert!(
            result.context.contains("… [Entity] (score "),
            "{}",
            result.context
        );
        assert_eq!(result.truncation, Some(format::Truncation::WithWarnings));
        assert!(format::default_token_count(&result.context) <= 500);
        assert!(
            !result.context.contains("payments handler"),
            "a lower-ranked block never follows a truncated one"
        );
        assert!(result.detailed[0].truncated_in_context);
        assert!(!result.detailed[0].included_in_context);
        assert!(result.detailed[1..]
            .iter()
            .all(|h| !h.included_in_context && !h.truncated_in_context));
        // The headline counts the truncated dependent the context shows.
        assert_eq!(
            result.response_annotations[0].text,
            "recall: dependency question answered by graph traversal (1 dependents)"
        );
        // Additive wire: the flag is serialized on the truncated hit only.
        let wire = serde_json::to_value(&result.detailed).unwrap();
        assert_eq!(wire[0]["truncated_in_context"], serde_json::json!(true));
        assert!(wire[1].get("truncated_in_context").is_none());

        // Budget 0 and 1 still render nothing (below the marker's size).
        for budget in [0, 1] {
            let r = try_structural(&g, "what depends on app router", 5, budget).unwrap();
            assert_eq!(r.context, "", "budget {budget}");
            assert!(r.detailed.iter().all(|h| !h.truncated_in_context));
        }
    }

    /// Both cut sites (structural dispatch and blended assembly) run the
    /// one shared `fit_blocks`: over the same concepts and every budget in a
    /// sweep that crosses all three regimes (empty, truncated first block,
    /// whole blocks), each site's context and per-hit flags are exactly
    /// `fit_blocks` over the blocks it rendered, and the two sites agree on
    /// the regime and on the id the marker names.
    #[test]
    fn assemble_and_dispatch_cut_the_budget_identically() {
        use crate::config::RecallWeights;
        use crate::recall::expand::ExpandedSet;
        use crate::types::{ScoreTable, Scored};
        use std::collections::HashMap;

        let g = oversized_first_dependent();
        let big = NodeId(uuid::Uuid::from_u64_pair(2, 2));
        let payments = NodeId(uuid::Uuid::from_u64_pair(2, 3));
        let expanded = ExpandedSet {
            required: vec![Scored::new(big, 0.0), Scored::new(payments, 0.0)],
            siblings: Vec::new(),
        };
        let scores = ScoreTable {
            epoch: 0,
            ranked: vec![Scored::new(big, 1.0), Scored::new(payments, 0.6)],
        };
        let hot = HashMap::new();

        let check = |site: &str, result: &DetailedRecall, budget: usize| {
            let fitted = format::fit_blocks(
                &rendered_blocks(result),
                budget,
                format::default_token_count,
            );
            assert_eq!(result.context, fitted.context, "{site} budget {budget}");
            for (i, h) in result.detailed.iter().enumerate() {
                assert_eq!(
                    h.included_in_context,
                    i < fitted.whole,
                    "{site} budget {budget}"
                );
                assert_eq!(
                    h.truncated_in_context,
                    fitted.truncation.is_some() && i == 0,
                    "{site} budget {budget}"
                );
            }
            fitted
        };

        let mut regimes = std::collections::BTreeSet::new();
        for budget in (0..40).chain((40..2_500).step_by(37)).chain([10_000]) {
            let structural = try_structural(&g, "what depends on app router", 5, budget).unwrap();
            let blended = crate::recall::assemble::assemble(
                &g,
                &expanded,
                &[],
                &scores,
                &hot,
                &RecallQuery {
                    query: "irrelevant".into(),
                    top_k: 5,
                    max_tokens: budget,
                    traversal_depth: 2,
                },
                RecallWeights::default(),
                ts(0),
                format::default_token_count,
            );
            assert_eq!(structural.hits[0].node_id, big);
            assert_eq!(blended.hits[0].node_id, big);
            let s = check("dispatch", &structural, budget);
            let b = check("assemble", &blended, budget);
            assert_eq!(s.truncation, b.truncation, "budget {budget}");
            assert_eq!(structural.truncation, s.truncation, "budget {budget}");
            assert_eq!(blended.truncation, b.truncation, "budget {budget}");
            assert_eq!(s.rendered() == 0, b.rendered() == 0, "budget {budget}");
            if s.truncation.is_some() {
                let tail = format!(
                    "lambo_inspect {} for the full concept]",
                    format::short_id(big)
                );
                assert!(s.context.ends_with(&tail) && b.context.ends_with(&tail));
            }
            regimes.insert((s.whole.min(1), s.truncation.is_some()));
        }
        assert_eq!(
            regimes.len(),
            3,
            "the sweep must cover empty, truncated and whole: {regimes:?}"
        );
    }

    /// #165: a synthetic store of `n` ASCII concepts of realistic length
    /// (most far longer than a query), plus the anchor `SG-Base` and one
    /// non-ASCII concept that the query names.
    fn many_concepts(n: u64) -> Graph {
        let mut g = Graph::new(sid());
        let i1 = Interaction {
            event_time: None,
            id: NodeId(uuid::Uuid::from_u64_pair(1, 1)),
            session_id: sid(),
            agent_id: AgentId::from("agent-a"),
            prompt_text: Some("q".into()),
            previous_id: None,
            created_at: ts(0),
        };
        g.insert_interaction(i1.clone()).unwrap();
        for i in 0..n {
            let content = format!(
                "Decision {i}: the recall path keeps its ranking stable across \
                 restarts because the canonical key orders ties; see note {i} \
                 for the measurements and the rationale behind the bound."
            );
            g.insert_concept(concept(1_000 + i, &content, ConceptType::Logic), i1.id)
                .unwrap();
        }
        g.insert_concept(concept(1, "SG-Base", ConceptType::Entity), i1.id)
            .unwrap();
        g.insert_concept(concept(2, "Cafe\u{301}", ConceptType::Entity), i1.id)
            .unwrap();
        g
    }

    /// #165: ASCII content takes the fast path and matches `anchor_text`
    /// byte for byte; non-ASCII content still gets full normalization.
    #[test]
    fn concept_anchor_text_matches_anchor_text() {
        for s in [
            "SG-Base",
            "README.md",
            "/etc/Hosts",
            "",
            "MiXeD 42_x",
            "a\tb",
        ] {
            assert_eq!(
                concept_anchor_text(s, usize::MAX),
                Some(anchor_text(s)),
                "{s:?}"
            );
        }
        for s in [
            "Cafe\u{301}",
            "\u{130}stanbul",
            "\u{212A}elvin",
            "\u{3A3}\u{391}\u{3A3}",
        ] {
            assert_eq!(
                concept_anchor_text(s, usize::MAX),
                Some(anchor_text(s)),
                "{s:?}"
            );
        }
        // Too long for the query: skipped, on either path.
        assert_eq!(concept_anchor_text("SG-Base", 6), None);
        assert_eq!(concept_anchor_text("Cafe\u{301}", 4), None);
        // NFC shrinks this below its raw length; the bound is on the normalized form.
        assert_eq!(
            concept_anchor_text("Cafe\u{301}", 5),
            Some("caf\u{e9}".into())
        );
    }

    /// #165 regression guard: a structural query over thousands of ASCII
    /// concepts runs the full Unicode normalization only for the query, its
    /// matches and the non-ASCII concept, never once per ASCII concept.
    #[test]
    fn structural_anchor_resolution_skips_normalizing_ascii_concepts() {
        let g = many_concepts(5_000);
        let before = SLOW_NORMALIZATIONS.with(std::cell::Cell::get);
        let anchored = resolve_anchor(&g, "blast radius of SG-Base");
        let slow = SLOW_NORMALIZATIONS.with(std::cell::Cell::get) - before;
        assert_eq!(anchored, Some(NodeId(uuid::Uuid::from_u64_pair(2, 1))));
        assert!(
            slow < 10,
            "{slow} full normalizations for one query over 5,000 ASCII concepts"
        );
        // The non-ASCII concept still resolves through full normalization.
        assert_eq!(
            resolve_anchor(&g, "what depends on caf\u{e9}"),
            Some(NodeId(uuid::Uuid::from_u64_pair(2, 2)))
        );
    }

    /// #165 measurement, not a gate: time `resolve_anchor_choice` on a
    /// 9,100-concept synthetic store, the size of the store in the issue.
    /// `cargo test --release --features fixtures --lib \
    ///  recall::dispatch::tests::anchor_resolution_timing -- --ignored --nocapture`
    #[test]
    #[ignore = "measurement; run in release with --nocapture"]
    fn anchor_resolution_timing() {
        let g = many_concepts(9_100);
        let queries = [
            "blast radius warning dependents",
            "blast radius",
            "what depends on SG-Base",
        ];
        for q in queries {
            let _ = resolve_anchor_choice(&g, q);
            let runs = 20;
            let start = std::time::Instant::now();
            for _ in 0..runs {
                std::hint::black_box(resolve_anchor_choice(&g, q));
            }
            let per = start.elapsed() / runs;
            println!("anchor_resolution_timing {q:?}: {per:?} per query");
        }
    }
}

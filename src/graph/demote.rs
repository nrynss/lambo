//! Context-overflow demotion (T2.5) — spec §7 `demote()`.
//!
//! A context-overflow chunk (the caller detects the overflow) is split into
//! sentences per UAX #29 and each non-empty sentence becomes a fresh
//! [`ConceptType::Observation`] concept. Demoted observations are **new
//! information by construction**:
//!
//! * they do **not** go through the match step of the canonicalization pipeline
//!   (spec §7.1 step 5) — there is no merge with an existing concept carrying
//!   the same canonical key;
//! * they are **never deduplicated**, even when two sentences are identical —
//!   the chunk already overflowed the context, so its content is new to the
//!   graph;
//! * every observation from one chunk shares `chunk_group_id` — the T5.2
//!   sibling co-retrieval contract: recall phase 2 force-includes
//!   `chunk_group_id` siblings (spec §8).
//!
//! ## Durable names (#386)
//!
//! One kind of sentence is not new: a sentence whose key a durable name
//! holds. [`Graph::insert_concept`] refuses any concept but the name's target
//! under that key, so such a sentence cannot be stored as a fresh Observation.
//! The rule is the one every write follows for a sentence that reaches a name
//! ([`Graph::name_accepts`], #402):
//!
//! * a sentence in the word order of the target's own content **is** the
//!   target. No second concept is stored, the target is re-upserted once per
//!   call, however often the chunk states it, and its id is returned at the
//!   sentence's place;
//! * any other sentence whose key a name holds refuses the whole call, as a
//!   typed [`ReferenceRefusalKind::NameOrder`], or
//!   [`ReferenceRefusalKind::Retired`] when the name's target is gone, on the
//!   field [`ReferenceField::DemotedSentence`]. The refusal names the
//!   sentence, and offers the target's own words where a `demote` of them is
//!   the target.
//!
//! A sentence that is a name's target does not join the chunk's group: the
//! target keeps the `chunk_group_id` it had, so recall does not bring it
//! along as a sibling of the chunk's sentences. The `Derives` edge it gets is
//! evidence for its promotion, as the edge of a derive that restates it is.
//!
//! The registry is asked with the key the Observation would be stored under
//! (`canonical_key_for`, which follows the sentence's synonym): the insert
//! gate's own question, `Graph::name_holding`.
//!
//! ## All or nothing (#386)
//!
//! A call stores every sentence of the chunk or none. `plan` decides every
//! sentence first and only reads; `write` then applies the plan, and its
//! caller runs it inside one [`Graph::transaction`], so a refusal or an error
//! at any sentence leaves the graph, its mutation log and its epoch as they
//! were. [`demote`] does both for an interaction that already exists;
//! `Memory::demote` puts the interaction it opens inside the same
//! transaction. Lean: `Statement.demote`, `Statement.Spec.demote_refused_unchanged`,
//! `Statement.Spec.demote_refused_iff`, `Statement.Spec.demote_ids`,
//! `Statement.Spec.demote_unnamed_stored`.
//!
//! ## Segmentation
//!
//! Sentences are split with [`UnicodeSegmentation::split_sentence_bounds`]
//! (`unicode-segmentation`, the spec §6.3 pinned crate). A custom
//! `chunk_split_fn` is cut per spec §7 — this module adds no segmentation logic
//! of its own; whatever UAX #29 does (acronyms, abbreviations, numeric
//! expressions) is the contract. Each segment is trimmed and empty /
//! whitespace-only segments are skipped, so an empty or whitespace-only chunk
//! returns `Ok(vec![])` with zero graph changes.
//!
//! ## Writes
//!
//! All mutations flow through [`Graph::insert_concept`] (T2.1): each observation
//! gets its structural `Derives` edge from `interaction` by construction (the
//! §5.7 "every concept has ≥ 1 Derives edge" invariant holds at write time; the
//! initial weight is Graph-owned at 0.9 — this module creates no edges itself),
//! and the write-behind log stays ordered node-before-its-edge per sentence.
//! Synchronous and pure like every P2 module: the graph owns no lock and nothing
//! here holds one across an await (spec §6.4).
//!
//! ## `last_demotion_time` (COH-3)
//!
//! Every demoted observation is stamped with `last_demotion_time = Some(now)`
//! (the interaction's `created_at` — deterministic, no clock), so each one
//! starts inside the Stage 3 re-promotion cooldown (spec §10 "Demotion sets
//! `last_demotion_time`"; T6.3 cooldown / T6.4 depend on it). It is not the
//! only write path that sets the field: the canonization evaluator's budget
//! and supersession demotions carry it on their `CanonizationEvent`, and
//! `Graph::apply_canonization_transition` stamps it on the concept. The matching
//! `canonization_events` audit row for the demotion is P6's carry — demote
//! emits no `CanonizationEvent` (no `Mutation` kind exists for one), a
//! decision of the wave-3 graph review. A named ruling that a sentence
//! restates is re-upserted as it is: its `last_demotion_time` is not touched.

use std::collections::HashSet;

use unicode_segmentation::UnicodeSegmentation;

use crate::graph::canonical::ordered_stems;
use crate::graph::{canonical, Graph};
use crate::types::{
    AgentId, CanonizationStatus, Concept, ConceptName, ConceptType, LamboError, Node, NodeId,
    ReferenceField, ReferenceRefusalKind, StoreError,
};

/// One planned sentence of a chunk (Lean `Statement.Piece`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Piece {
    /// No durable name holds the sentence's key: a fresh `Observation` with
    /// this content, stored under this key.
    New {
        /// The trimmed sentence.
        content: String,
        /// Its canonical key, through the graph's synonym table.
        key: String,
    },
    /// A durable name holds the sentence's key and the sentence has the word
    /// order of the name's target: the sentence is that concept.
    Held(NodeId),
}

/// What [`write`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Demoted {
    /// One id per sentence, in sentence order. An id repeats when the chunk
    /// states one named ruling more than once, and it is the id of a concept
    /// that existed before the call when the sentence is that ruling.
    pub ids: Vec<NodeId>,
    /// The concepts the call wrote, each once, in the order written: the new
    /// Observations and the re-upserted targets. What the index mirrors.
    pub written: Vec<NodeId>,
}

/// Plan a chunk: one [`Piece`] per non-empty sentence, in order, or the
/// refusal of the first sentence that cannot be stored. Reads the graph and
/// writes nothing (Lean `Statement.demotePlan`).
///
/// A plan stays true for as long as the caller holds the graph: names and
/// their targets change only through `&mut Graph`, and what [`write`]
/// inserts has a key no name holds.
///
/// # Errors
///
/// * [`StoreError::Invariant`] for an empty `chunk_group_id`.
/// * A typed [`LamboError::Reference`] on [`ReferenceField::DemotedSentence`]
///   for a sentence whose key a durable name holds and that is not the
///   name's target ([`Graph::name_accepts`]):
///   [`ReferenceRefusalKind::NameOrder`], or
///   [`ReferenceRefusalKind::Retired`] when the target is gone. Its
///   reference is the sentence.
pub(crate) fn plan(
    graph: &Graph,
    chunk: &str,
    chunk_group_id: &str,
) -> Result<Vec<Piece>, LamboError> {
    // `chunk_group_id` is the T5.2 sibling co-retrieval key (spec §8): an empty
    // id would collapse the grouping boundary and force-include unrelated
    // Observations in recall phase 2 (grok G3). Reject it like every other
    // invalid input — up front, before any write.
    if chunk_group_id.trim().is_empty() {
        return Err(LamboError::Store(StoreError::Invariant(
            "demote: chunk_group_id must be non-empty (sibling co-retrieval key, spec §8)"
                .to_string(),
        )));
    }
    sentences(chunk)
        .map(|sentence| piece(graph, sentence).map_err(|entry| refused(graph, sentence, entry)))
        .collect()
}

/// The sentences `demote` cuts `chunk` into: the UAX #29 segments, trimmed,
/// without the empty ones.
fn sentences(chunk: &str) -> impl Iterator<Item = &str> {
    chunk
        .split_sentence_bounds()
        .map(str::trim)
        .filter(|sentence| !sentence.is_empty())
}

/// The plan for one sentence (Lean `Statement.demoteOne`). `Err` is the
/// durable name that holds the sentence's key and does not accept it, or
/// whose target is gone.
fn piece<'g>(graph: &'g Graph, sentence: &str) -> Result<Piece, &'g ConceptName> {
    let key = canonical_key_for(graph, sentence);
    // The insert gate's own question: the name that holds the key the
    // Observation would be stored under.
    let Some(entry) = graph.name_holding(crate::graph::stored_key::lookup_key(&key)) else {
        return Ok(Piece::New {
            content: sentence.to_string(),
            key,
        });
    };
    if graph.name_accepts(ConceptType::Observation, &ordered_stems(sentence), entry) {
        Ok(Piece::Held(entry.node_id))
    } else {
        Err(entry)
    }
}

/// The refusal of a `sentence` that [`piece`] answers with the name `entry`.
fn refused(graph: &Graph, sentence: &str, entry: &ConceptName) -> LamboError {
    if !matches!(graph.node(entry.node_id), Some(Node::Concept(_))) {
        return crate::surface::resolve::refusal(
            ReferenceField::DemotedSentence,
            None,
            sentence,
            ReferenceRefusalKind::Retired { target: None },
        );
    }
    graph.name_order_refusal_in(
        ReferenceField::DemotedSentence,
        ConceptType::Observation.into(),
        sentence,
        entry,
        |target| restates(graph, target),
    )
}

/// Whether the text of `target`, demoted, is `target`
/// ([`OwnWords`](crate::types::OwnWords) of the refusal): its plan is that one
/// held concept. It is not when the text does not reach the name, because the
/// name has other words, and would be a new Observation; nor when `demote`
/// cuts the text into several sentences.
fn restates(graph: &Graph, target: &Concept) -> bool {
    let mut pieces = sentences(&target.content).map(|sentence| piece(graph, sentence));
    pieces.next() == Some(Ok(Piece::Held(target.id))) && pieces.next().is_none()
}

/// Apply a [`plan`] made on this graph: one fresh `Observation` per
/// [`Piece::New`], and one re-upsert per call of each [`Piece::Held`]
/// target, all derived from `interaction`.
///
/// Not atomic by itself: the caller runs it inside a [`Graph::transaction`],
/// together with whatever else must stand or fall with the chunk.
///
/// # Errors
///
/// [`StoreError::NotFound`] when `interaction` is not an `Interaction` node,
/// before anything is written. Anything [`Graph::insert_concept`] refuses,
/// which a plan made on this graph rules out.
pub(crate) fn write(
    graph: &mut Graph,
    interaction: NodeId,
    agent: &AgentId,
    pieces: Vec<Piece>,
    chunk_group_id: &str,
) -> Result<Demoted, LamboError> {
    // The interaction's `created_at` becomes the logical timestamp for every
    // Observation below — deterministic, matching `derive`/`record_action`
    // (muse-spark S1; the pinned signature has no clock param by design).
    let interaction_created_at = interaction_created_at(graph, interaction)?;
    let mut ids: Vec<NodeId> = Vec::with_capacity(pieces.len());
    let mut written: Vec<NodeId> = Vec::new();
    let mut held: HashSet<NodeId> = HashSet::new();
    for piece in pieces {
        #[cfg(test)]
        injected_failure(ids.len())?;
        match piece {
            Piece::New { content, key } => {
                let concept = Concept {
                    id: NodeId::new(),
                    session_id: graph.session_id().clone(),
                    content,
                    canonical_key: key,
                    concept_type: ConceptType::Observation,
                    origin_interaction: interaction,
                    origin_agent: agent.clone(),
                    created_at: interaction_created_at,
                    access_count: 0,
                    last_accessed: None,
                    gc_survived: 0,
                    canonization_status: CanonizationStatus::None,
                    blast_radius: None,
                    // COH-3: this write path IS the demotion — the observation is new
                    // information demoted out of the context window, so the concept is
                    // stamped with the demotion time (the interaction's created_at,
                    // deterministic per this module's no-clock convention). T6.3's
                    // repromotion cooldown / T6.4 read this field. The matching
                    // canonization_events audit row for the demotion is P6's carry
                    // (demote emits no CanonizationEvent — no Mutation kind exists for
                    // one).
                    last_demotion_time: Some(interaction_created_at),
                    embedding: None,
                    human_confirmed: 0,
                    embedding_source: None,
                    chunk_group_id: Some(chunk_group_id.to_string()),
                };
                let id = concept.id;
                graph.insert_concept(concept, interaction)?;
                ids.push(id);
                written.push(id);
            }
            Piece::Held(target) => {
                // Once per call, as `derive` does for a match: a second
                // re-upsert would reinforce the Derives edge just written.
                if held.insert(target) {
                    let existing = match graph.node(target) {
                        Some(Node::Concept(c)) => c.clone(),
                        _ => {
                            return Err(LamboError::Store(StoreError::Invariant(format!(
                                "demote: the plan holds {target}, which is not a stored concept"
                            ))))
                        }
                    };
                    graph.insert_concept(existing, interaction)?;
                    written.push(target);
                }
                ids.push(target);
            }
        }
    }
    #[cfg(test)]
    injected_failure(ids.len())?;
    Ok(Demoted { ids, written })
}

#[cfg(test)]
thread_local! {
    /// Tests only: the number of sentences after which this thread's next
    /// [`write`] fails. A plan made on the graph it is applied to cannot
    /// fail, so this is the only way to show that an error in the middle of
    /// a chunk is undone.
    static FAIL_AFTER: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Make this thread's next [`write`] fail once it has written `sentences`
/// sentences: before the first for 0, after the last for the chunk's count.
#[cfg(test)]
pub(crate) fn fail_next_write_after(sentences: usize) {
    FAIL_AFTER.with(|f| f.set(Some(sentences)));
}

#[cfg(test)]
fn injected_failure(written: usize) -> Result<(), LamboError> {
    if FAIL_AFTER.with(std::cell::Cell::get) == Some(written) {
        FAIL_AFTER.with(|f| f.set(None));
        return Err(LamboError::Store(StoreError::Invariant(
            "demote: failure injected by a test".to_string(),
        )));
    }
    Ok(())
}

/// The `created_at` of `interaction`, or [`StoreError::NotFound`] when it is
/// not an `Interaction` node in `graph`: missing entirely, or present but a
/// concept.
fn interaction_created_at(
    graph: &Graph,
    interaction: NodeId,
) -> Result<crate::time::Timestamp, LamboError> {
    match graph.node(interaction) {
        Some(Node::Interaction(i)) => Ok(i.created_at),
        Some(_) => Err(LamboError::Store(StoreError::NotFound(format!(
            "interaction {interaction} not found (node exists but is not an interaction)"
        )))),
        None => Err(LamboError::Store(StoreError::NotFound(format!(
            "interaction {interaction} not found"
        )))),
    }
}

/// Context-overflow demotion: one new `Observation` concept per non-empty
/// sentence of `chunk`, all sharing `chunk_group_id`, but for a sentence that
/// is a named concept already; returns one concept id per sentence, in
/// sentence order.
///
/// The ids are not always new and not always distinct (#386). A sentence
/// whose key a durable name holds, written in the word order of the name's
/// target, is that target: its place holds the id of a concept that existed
/// before the call, and two such sentences give the same id twice. That
/// concept does not join the chunk's group. Every other id is a fresh
/// `Observation`, also for two identical sentences.
///
/// The call stores every sentence or nothing: on any error the graph, its
/// mutation log and its epoch are as they were.
///
/// # Errors
///
/// * [`StoreError::NotFound`] when `interaction` is not an `Interaction` node
///   in `graph` — missing entirely, or present but a concept (both are the
///   pinned "validate the interaction" contract; `insert_concept` would
///   reject a non-interaction origin with an `Invariant`, so we validate up
///   front for the typed error).
/// * [`StoreError::Invariant`] for an empty `chunk_group_id`.
/// * A typed [`LamboError::Reference`] on [`ReferenceField::DemotedSentence`]
///   when a durable name holds a sentence's key and the sentence is not in
///   the word order of the name's target
///   ([`ReferenceRefusalKind::NameOrder`]), or the target is gone
///   ([`ReferenceRefusalKind::Retired`]). Its reference is the sentence. The
///   caller writes that sentence in the target's own words, on a line of its
///   own, where the refusal's `own_words` says that they are the target;
///   rewords it; or leaves it out and cites the target.
///
/// # Behavior
///
/// 1. Validate `interaction` — must be an existing `Interaction` node.
/// 2. Segment `chunk` with UAX #29 (`split_sentence_bounds`) — the one and
///    only segmentation (custom `chunk_split_fn` is cut, spec §7).
/// 3. Plan every sentence (`plan`), reading only: trim, skip
///    empty/whitespace-only, derive the key with the graph's synonym table
///    (`canonical_key_for`) and ask the name registry with it. The key is
///    derived, never matched against stored concepts (demoted observations
///    skip spec §7.1 step 5); only a durable name is asked.
/// 4. In one [`Graph::transaction`] (`write`), per sentence no name holds,
///    create exactly one `Observation` concept:
///    * `content` = the trimmed sentence, `canonical_key` = its key;
///    * `origin_interaction` = `interaction`, `origin_agent` = `agent`;
///    * `chunk_group_id` = `Some(chunk_group_id)` (T5.2 co-retrieval contract).
///
///    No dedup across sentences — duplicates are new by construction. It is
///    inserted via [`Graph::insert_concept`], which creates the structural
///    `Derives` edge from `interaction` by construction. A named ruling the
///    chunk restates is re-upserted the same way, once per call, so it gains
///    a `Derives` edge from `interaction` and nothing else about it changes.
///
/// An empty or whitespace-only `chunk` yields `Ok(vec![])` with no mutations.
///
/// # Panics
///
/// Inside a [`Graph::transaction`], which does not nest: call it outside one,
/// or call `Memory::demote`, which opens the interaction and the transaction
/// itself.
pub fn demote(
    graph: &mut Graph,
    interaction: NodeId,
    agent: &AgentId,
    chunk: &str,
    chunk_group_id: &str,
) -> Result<Vec<NodeId>, LamboError> {
    // Step 1 — validate the interaction up front. A missing node and a node that
    // exists but is not an interaction are both `NotFound`.
    interaction_created_at(graph, interaction)?;
    let pieces = plan(graph, chunk, chunk_group_id)?;
    if pieces.is_empty() {
        return Ok(Vec::new());
    }
    graph
        .transaction(|g| write(g, interaction, agent, pieces, chunk_group_id))
        .map(|demoted| demoted.ids)
}

/// Canonical-key derivation for a demoted observation — the T2.2 pipeline with
/// the graph's synonym table, raw-input lookup first (spec §7.1 steps 1–4).
///
/// [`canonical::canonical_key`] pins `impl Fn(&str) -> Option<&str>`, whose
/// elided lifetimes make it `for<'a> Fn(&'a str) -> Option<&'a str>`; a closure
/// borrowing the graph cannot satisfy that bound (the mapped value borrows from
/// the graph, not from the input — the T2.2 constraint that pushed
/// `canonicalize` to do its own raw lookup). The raw lookup is therefore done
/// here and `canonical_key` is applied to the effective string with a
/// never-matching fn — semantically identical: direct lookup only (no chains),
/// and any whitespace difference is irrelevant because `key_tokens` splits
/// on all whitespace.
fn canonical_key_for(graph: &Graph, sentence: &str) -> String {
    let raw = sentence.trim();
    let effective = graph.synonym(raw).unwrap_or(raw);
    canonical::canonical_key(effective, no_synonym)
}

/// Never-matching synonym lookup — a `fn` item satisfies `canonical_key`'s
/// higher-ranked bound; the caller has already resolved synonyms.
fn no_synonym(_: &str) -> Option<&str> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::Timestamp;
    use uuid::Uuid;

    use crate::types::{EdgeType, Interaction, Mutation, SessionId};

    fn ts(minutes: i64) -> Timestamp {
        let base = Timestamp::new(1_752_000_000, 0).unwrap();
        base + crate::time::SignedDuration::from_mins(minutes)
    }

    fn sid() -> SessionId {
        SessionId::from("test-session")
    }

    fn agent() -> AgentId {
        AgentId::from("agent-a")
    }

    fn interaction(id: u64, prev: Option<NodeId>, at_min: i64) -> Interaction {
        Interaction {
            event_time: None,
            id: NodeId(Uuid::from_u64_pair(1, id)),
            session_id: sid(),
            agent_id: agent(),
            prompt_text: Some(format!("prompt {id}")),
            previous_id: prev,
            created_at: ts(at_min),
        }
    }

    /// `chunk_group_id: None` per the T2.1 test-helper convention.
    fn concept(id: u64, origin: NodeId, content: &str) -> Concept {
        Concept {
            id: NodeId(Uuid::from_u64_pair(2, id)),
            session_id: sid(),
            content: content.into(),
            canonical_key: content.into(),
            concept_type: ConceptType::Entity,
            origin_interaction: origin,
            origin_agent: agent(),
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

    fn uid(u: u64) -> NodeId {
        NodeId(Uuid::from_u64_pair(0, u))
    }

    /// Fresh graph with one interaction; returns (graph, interaction id).
    fn fresh_graph() -> (Graph, NodeId) {
        let mut g = Graph::new(sid());
        let i = interaction(1, None, 0);
        let iid = i.id;
        g.insert_interaction(i).unwrap();
        (g, iid)
    }

    fn concept_of(g: &Graph, id: NodeId) -> &Concept {
        match g.node(id) {
            Some(Node::Concept(c)) => c,
            other => panic!("{id} is not a concept node: {other:?}"),
        }
    }

    fn contents(g: &Graph, ids: &[NodeId]) -> Vec<String> {
        ids.iter()
            .map(|&id| concept_of(g, id).content.clone())
            .collect()
    }

    #[test]
    fn multi_sentence_chunk_yields_one_observation_per_sentence() {
        let (mut g, iid) = fresh_graph();
        let ids = demote(
            &mut g,
            iid,
            &agent(),
            "First sentence. Second sentence! Third?",
            "chunk-1",
        )
        .unwrap();

        assert_eq!(ids.len(), 3);
        assert_eq!(
            contents(&g, &ids),
            ["First sentence.", "Second sentence!", "Third?"]
        );
        for (i, c) in ids.iter().map(|&id| concept_of(&g, id)).enumerate() {
            assert_eq!(c.concept_type, ConceptType::Observation, "sentence {i}");
            assert!(
                !c.canonical_key.is_empty(),
                "sentence {i}: empty canonical key"
            );
            assert_eq!(c.origin_interaction, iid, "sentence {i}");
            assert_eq!(c.origin_agent, agent(), "sentence {i}");
            // T5.2 sibling co-retrieval contract: all share the chunk group id.
            assert_eq!(c.chunk_group_id.as_deref(), Some("chunk-1"), "sentence {i}");
            // COH-3: the demotion write path stamps last_demotion_time (the
            // interaction's created_at — deterministic, no clock).
            assert_eq!(c.last_demotion_time, Some(ts(0)), "sentence {i}");
            // §5.7 invariant, by construction via insert_concept.
            assert!(
                g.edge_between(iid, c.id, EdgeType::Derives).is_some(),
                "sentence {i}: missing Derives edge"
            );
        }
        g.assert_invariants().unwrap();
    }

    #[test]
    fn single_sentence_and_no_terminator_chunk() {
        let (mut g, iid) = fresh_graph();
        // Contraction apostrophe is not a sentence boundary (UAX #29).
        let ids = demote(&mut g, iid, &agent(), "It's one sentence.", "g1").unwrap();
        assert_eq!(ids.len(), 1);
        assert_eq!(contents(&g, &ids), ["It's one sentence."]);
        assert!(!concept_of(&g, ids[0]).canonical_key.is_empty());
        assert_eq!(concept_of(&g, ids[0]).chunk_group_id.as_deref(), Some("g1"));

        // No sentence terminator at all: the whole chunk is one sentence.
        let ids = demote(&mut g, iid, &agent(), "no terminator here", "g2").unwrap();
        assert_eq!(ids.len(), 1);
        assert_eq!(contents(&g, &ids), ["no terminator here"]);
        g.assert_invariants().unwrap();
    }

    #[test]
    fn empty_and_whitespace_only_chunks_are_noops() {
        let (mut g, iid) = fresh_graph();
        let before_nodes = g.node_count();
        let before_log = g.log_len();

        assert!(demote(&mut g, iid, &agent(), "", "g").unwrap().is_empty());
        assert!(demote(&mut g, iid, &agent(), "  \n\t  ", "g")
            .unwrap()
            .is_empty());
        // No graph changes, no mutations.
        assert_eq!(g.node_count(), before_nodes);
        assert_eq!(g.log_len(), before_log);
        g.assert_invariants().unwrap();
    }

    #[test]
    fn demote_rejects_empty_chunk_group_id() {
        // The chunk group id is the T5.2 sibling co-retrieval key (grok G3): an
        // empty id would collapse the grouping boundary. Rejected up front,
        // before any write.
        let (mut g, iid) = fresh_graph();
        let err = demote(&mut g, iid, &agent(), "A sentence.", "")
            .unwrap_err()
            .to_string();
        assert!(err.contains("non-empty"), "{err}");
        let err = demote(&mut g, iid, &agent(), "A sentence.", "   ")
            .unwrap_err()
            .to_string();
        assert!(err.contains("non-empty"), "{err}");
        // Nothing written: only the first interaction's node upsert.
        assert_eq!(g.log_len(), 1);
        assert_eq!(g.node_count(), 1);
        g.assert_invariants().unwrap();
    }

    #[test]
    fn missing_interaction_returns_not_found() {
        let (mut g, _) = fresh_graph();
        let err = demote(&mut g, uid(999), &agent(), "Hello.", "g").unwrap_err();
        assert!(
            matches!(err, LamboError::Store(StoreError::NotFound(_))),
            "{err}"
        );
        assert!(err.to_string().contains("not found"), "{err}");
        assert_eq!(g.log_len(), 1); // first interaction: node upsert only, unchanged
        g.assert_invariants().unwrap();
    }

    #[test]
    fn non_interaction_node_returns_not_found() {
        let (mut g, iid) = fresh_graph();
        let c = concept(1, iid, "user schema");
        let cid = c.id;
        g.insert_concept(c, iid).unwrap();

        let err = demote(&mut g, cid, &agent(), "Hello.", "g").unwrap_err();
        assert!(
            matches!(err, LamboError::Store(StoreError::NotFound(_))),
            "{err}"
        );
        // Nothing written by the failed demote (interaction + seeded concept).
        assert_eq!(g.node_count(), 2);
        g.assert_invariants().unwrap();
    }

    #[test]
    fn duplicate_sentences_are_not_deduped() {
        let (mut g, iid) = fresh_graph();
        let ids = demote(&mut g, iid, &agent(), "Same. Same.", "g").unwrap();
        assert_eq!(ids.len(), 2);
        assert_ne!(ids[0], ids[1]);
        let c0 = concept_of(&g, ids[0]);
        let c1 = concept_of(&g, ids[1]);
        assert_eq!(c0.content, "Same.");
        assert_eq!(c1.content, "Same.");
        // Same key, but two fresh concepts — observations never merge (spec §7).
        assert_eq!(c0.canonical_key, c1.canonical_key);
        assert_eq!(c0.chunk_group_id, c1.chunk_group_id);
        g.assert_invariants().unwrap();
    }

    #[test]
    fn trailing_punctuation_and_whitespace() {
        let (mut g, iid) = fresh_graph();
        let ids = demote(&mut g, iid, &agent(), "Lead in.  Second part!\n", "g").unwrap();
        // UAX #29 segments may carry trailing whitespace (and a leading empty
        // segment) — trim + skip empties must yield exactly the two sentences.
        assert_eq!(contents(&g, &ids), ["Lead in.", "Second part!"]);
        g.assert_invariants().unwrap();
    }

    #[test]
    fn uax29_numeric_acronym_and_abbreviation_rules() {
        let (mut g, iid) = fresh_graph();
        // SB6: no boundary between a terminator and a following digit, so "3.14"
        // stays inside one sentence; the real boundary comes before "Next.".
        let ids = demote(&mut g, iid, &agent(), "Pi is 3.14. Next.", "g").unwrap();
        assert_eq!(contents(&g, &ids), ["Pi is 3.14.", "Next."]);
        // SB7 keeps "U.S.A." whole (UpperLower ATerm × Upper), and SB8 places no
        // boundary before a Lowercase start — the chunk is one sentence.
        let ids = demote(&mut g, iid, &agent(), "U.S.A. is big.", "g").unwrap();
        assert_eq!(ids.len(), 1);
        assert_eq!(contents(&g, &ids), ["U.S.A. is big."]);
        // No locale abbreviation lists (SB6 in this crate is the numeric rule,
        // SB7 needs the ATerm immediately followed by Upper): "Dr." terminates,
        // so the abbreviation case splits into two sentences.
        let ids = demote(&mut g, iid, &agent(), "Dr. Smith left.", "g").unwrap();
        assert_eq!(contents(&g, &ids), ["Dr.", "Smith left."]);
        g.assert_invariants().unwrap();
    }

    #[test]
    fn canonical_key_resolves_synonym_before_normalization() {
        let (mut g, iid) = fresh_graph();
        g.declare_synonym("register_user", "create_user");
        // Raw-trimmed lookup BEFORE normalization (canonical_key_for): the raw
        // sentence "register_user" maps to "create_user", whose key is
        // "creat user" — NOT "regist user", the key of the raw text itself.
        let ids = demote(&mut g, iid, &agent(), "register_user", "g").unwrap();
        assert_eq!(contents(&g, &ids), ["register_user"]);
        assert_eq!(concept_of(&g, ids[0]).canonical_key, "creat user");
        // Direct lookup only, no chain: the normalized "register user" does NOT
        // match the raw synonym key, so its key is the raw text's "regist user".
        let ids = demote(&mut g, iid, &agent(), "register user", "g").unwrap();
        assert_eq!(contents(&g, &ids), ["register user"]);
        assert_eq!(concept_of(&g, ids[0]).canonical_key, "regist user");
        g.assert_invariants().unwrap();
    }

    #[test]
    fn mutation_log_is_ordered_node_then_edge_per_sentence() {
        let (mut g, iid) = fresh_graph();
        let _initial = g.drain_log(); // interaction node only — first interaction has no Temporal predecessor
        let ids = demote(&mut g, iid, &agent(), "One. Two.", "g").unwrap();
        assert_eq!(ids.len(), 2);

        let batch = g.drain_log();
        // Per sentence: one UpsertNode, then the Derives edge referencing it.
        assert_eq!(batch.mutations.len(), 2 * ids.len());
        let mut seen_nodes: Vec<NodeId> = Vec::new();
        for m in &batch.mutations {
            match m {
                Mutation::UpsertNode { node } => seen_nodes.push(node.id()),
                Mutation::UpsertEdge { edge } => {
                    assert_eq!(edge.edge_type, EdgeType::Derives);
                    assert_eq!(edge.source, iid);
                    assert!(
                        seen_nodes.contains(&edge.target),
                        "Derives edge target {} not yet upserted",
                        edge.target
                    );
                }
                other => panic!("unexpected mutation {other:?}"),
            }
        }
        // Returned ids == upsert order of the observation nodes.
        let obs_in_log: Vec<NodeId> = batch
            .mutations
            .iter()
            .filter_map(|m| match m {
                Mutation::UpsertNode { node } => match node {
                    Node::Concept(c) if c.concept_type == ConceptType::Observation => Some(c.id),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(obs_in_log, ids);
        g.assert_invariants().unwrap();
    }

    // -- #386: durable names, and all or nothing ---------------------------

    const RULING: &str = "the single writer lease";

    /// Store the Logic `RULING` under the durable name `single-writer-lease`.
    fn ruling(g: &mut Graph, iid: NodeId) -> NodeId {
        let mut c = concept(9, iid, RULING);
        c.concept_type = ConceptType::Logic;
        c.canonical_key = canonical::canonical_key(RULING, no_synonym);
        let id = c.id;
        g.insert_concept(c, iid).unwrap();
        assert!(g.declare_name("single-writer-lease", id).unwrap());
        id
    }

    /// `demote` as it was before #386: one `insert_concept` per sentence, no
    /// plan and no transaction.
    fn loop_before_386(
        graph: &mut Graph,
        interaction: NodeId,
        chunk: &str,
        chunk_group_id: &str,
    ) -> Result<Vec<NodeId>, LamboError> {
        let at = interaction_created_at(graph, interaction)?;
        let mut created = Vec::new();
        for sentence in chunk.split_sentence_bounds() {
            let sentence = sentence.trim();
            if sentence.is_empty() {
                continue;
            }
            let mut c = concept(0, interaction, sentence);
            c.id = NodeId::new();
            c.canonical_key = canonical_key_for(graph, sentence);
            c.concept_type = ConceptType::Observation;
            c.created_at = at;
            c.last_demotion_time = Some(at);
            c.chunk_group_id = Some(chunk_group_id.to_string());
            let id = c.id;
            graph.insert_concept(c, interaction)?;
            created.push(id);
        }
        Ok(created)
    }

    /// Replace every id in `value` with the place of its first appearance.
    fn number_ids(value: &mut serde_json::Value, seen: &mut Vec<String>) {
        match value {
            serde_json::Value::String(text) if Uuid::parse_str(text).is_ok() => {
                let at = seen.iter().position(|id| id == text).unwrap_or_else(|| {
                    seen.push(text.clone());
                    seen.len() - 1
                });
                *text = format!("#{at}");
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(|v| number_ids(v, seen)),
            serde_json::Value::Object(map) => map.values_mut().for_each(|v| number_ids(v, seen)),
            _ => {}
        }
    }

    /// The graph's log entries in order, then its concepts and its edges,
    /// with every id replaced by the place of its first appearance in the
    /// log, so two runs that differ only in fresh ids compare equal.
    fn numbered(g: &mut Graph) -> (Vec<String>, Vec<String>, Vec<String>) {
        let mut seen = Vec::new();
        let mut text = |item: serde_json::Value| {
            let mut item = item;
            number_ids(&mut item, &mut seen);
            item.to_string()
        };
        let log: Vec<String> = g
            .drain_log()
            .mutations
            .iter()
            .map(|m| text(serde_json::to_value(m).unwrap()))
            .collect();
        let snapshot = g.snapshot();
        let mut concepts: Vec<String> = snapshot
            .concepts
            .iter()
            .map(|c| text(serde_json::to_value(c).unwrap()))
            .collect();
        let mut edges: Vec<String> = snapshot
            .edges
            .iter()
            .map(|e| text(serde_json::to_value(e).unwrap()))
            .collect();
        concepts.sort();
        edges.sort();
        (log, concepts, edges)
    }

    /// A chunk that touches no durable name is stored as the loop before
    /// #386 stored it: the same concepts, edges and log entries in the same
    /// order, identical sentences and a sentence with an empty key included.
    #[test]
    fn a_chunk_no_name_touches_is_stored_as_before() {
        let chunk = "First fact. Same. Same. The. A heading\nwriter of the lease\nLast fact";
        let (mut new, iid) = fresh_graph();
        ruling(&mut new, iid);
        let (mut old, _) = fresh_graph();
        ruling(&mut old, iid);

        let new_ids = demote(&mut new, iid, &agent(), chunk, "g").unwrap();
        let old_ids = loop_before_386(&mut old, iid, chunk, "g").unwrap();

        assert_eq!(new_ids.len(), 7);
        assert_eq!(contents(&new, &new_ids), contents(&old, &old_ids));
        assert_eq!(new.epoch(), old.epoch());
        let (new_log, new_concepts, new_edges) = numbered(&mut new);
        let (old_log, old_concepts, old_edges) = numbered(&mut old);
        assert_eq!(new_log, old_log);
        assert_eq!(new_concepts, old_concepts);
        assert_eq!(new_edges, old_edges);
        // The ruling, then seven sentences with a node and an edge each.
        assert_eq!(new_log.len(), 1 + 2 + 1 + 7 * 2);
        new.assert_invariants().unwrap();
    }

    /// Before #386 the sentences ahead of a refused one stayed stored. The
    /// same chunk is now refused with a typed error that names the sentence
    /// and the ruling, and the graph, its log and its epoch are as they were.
    #[test]
    fn a_refused_chunk_leaves_the_graph_as_it_was() {
        for chunk in [
            "First fact. The lease of the single writer. Last fact.",
            "First fact\nThe lease of the single writer\nLast fact",
        ] {
            let (mut old, iid) = fresh_graph();
            ruling(&mut old, iid);
            let nodes = old.node_count();
            loop_before_386(&mut old, iid, chunk, "g").unwrap_err();
            assert_eq!(
                old.node_count(),
                nodes + 1,
                "the loop kept the first sentence"
            );

            let (mut g, iid) = fresh_graph();
            let target = ruling(&mut g, iid);
            let before = (g.snapshot(), g.log_len(), g.epoch());
            let err = demote(&mut g, iid, &agent(), chunk, "g").unwrap_err();
            let LamboError::Reference(refusal) = &err else {
                panic!("expected a reference refusal, got {err:?}");
            };
            assert_eq!(refusal.field, ReferenceField::DemotedSentence);
            assert!(refusal.reference.contains("The lease of the single writer"));
            assert!(
                matches!(&refusal.kind, ReferenceRefusalKind::NameOrder { target: t, .. } if t.node == target),
                "{err}"
            );
            assert_eq!((g.snapshot(), g.log_len(), g.epoch()), before, "{chunk:?}");
            g.assert_invariants().unwrap();
        }
    }

    /// A sentence in the ruling's own order is planned as the ruling, and
    /// stated twice it is written once.
    #[test]
    fn a_restated_ruling_is_planned_as_its_target_and_written_once() {
        let (mut g, iid) = fresh_graph();
        let target = ruling(&mut g, iid);
        let chunk = "The single writer lease. A fact. Single-writer leases.";
        let pieces = plan(&g, chunk, "g").unwrap();
        assert!(
            matches!(
                pieces.as_slice(),
                [Piece::Held(a), Piece::New { content, .. }, Piece::Held(b)]
                    if *a == target && *b == target && content == "A fact."
            ),
            "{pieces:?}"
        );
        let second = interaction(2, Some(iid), 1);
        let second_id = second.id;
        g.insert_interaction(second).unwrap();
        let log = g.log_len();
        let ids = demote(&mut g, second_id, &agent(), chunk, "g").unwrap();
        assert_eq!((ids[0], ids[2]), (target, target));
        // The ruling and its edge once, the new sentence and its edge.
        assert_eq!(g.log_len(), log + 4);
        assert_eq!(
            g.edge_between(second_id, target, EdgeType::Derives)
                .unwrap()
                .reinforcements,
            1
        );
        assert_eq!(concept_of(&g, target).content, RULING);
        assert_eq!(concept_of(&g, target).last_demotion_time, None);
        g.assert_invariants().unwrap();
    }

    /// The registry is asked with the key the Observation would be stored
    /// under, through the sentence's synonym, as the insert gate asks. A
    /// sentence whose own words are a name's but whose synonym row keys it
    /// elsewhere is stored, as before #386; a sentence whose synonym row
    /// leads to a name's key is refused, where the insert refused it.
    #[test]
    fn the_registry_is_asked_with_the_key_the_sentence_is_stored_under() {
        let (mut g, iid) = fresh_graph();
        let target = ruling(&mut g, iid);
        g.declare_synonym("lease of the single writer", "cache layer");
        g.declare_synonym("the lock", "writer single lease");

        let ids = demote(&mut g, iid, &agent(), "lease of the single writer", "g").unwrap();
        assert_ne!(ids[0], target);
        assert_eq!(concept_of(&g, ids[0]).canonical_key, "cach layer");

        let before = (g.snapshot(), g.log_len(), g.epoch());
        let err = demote(&mut g, iid, &agent(), "A fact.\nthe lock", "g").unwrap_err();
        assert!(
            matches!(&err, LamboError::Reference(r)
                if r.field == ReferenceField::DemotedSentence
                    && matches!(r.kind, ReferenceRefusalKind::NameOrder { .. })),
            "{err}"
        );
        assert_eq!((g.snapshot(), g.log_len(), g.epoch()), before);
        g.assert_invariants().unwrap();
    }

    /// A name whose target is gone still holds its key: `Retired`.
    #[test]
    fn a_name_without_its_target_refuses_as_retired() {
        let (mut g, iid) = fresh_graph();
        let target = ruling(&mut g, iid);
        g.remove_node(target).unwrap();
        let before = (g.snapshot(), g.log_len(), g.epoch());
        let err = demote(
            &mut g,
            iid,
            &agent(),
            "A fact. The single writer lease.",
            "g",
        )
        .unwrap_err();
        assert!(
            matches!(&err, LamboError::Reference(r)
                if r.field == ReferenceField::DemotedSentence
                    && r.kind == ReferenceRefusalKind::Retired { target: None }),
            "{err}"
        );
        assert_eq!((g.snapshot(), g.log_len(), g.epoch()), before);
    }

    /// An error after any number of sentences undoes them all.
    #[test]
    fn a_failure_in_the_middle_of_the_write_is_undone() {
        let (mut g, iid) = fresh_graph();
        ruling(&mut g, iid);
        let before = (g.snapshot(), g.log_len(), g.epoch());
        for written in 0..=3 {
            fail_next_write_after(written);
            let err = demote(
                &mut g,
                iid,
                &agent(),
                "One. The single writer lease. Two.",
                "g",
            )
            .unwrap_err();
            assert!(err.to_string().contains("injected"), "{err}");
            assert_eq!((g.snapshot(), g.log_len(), g.epoch()), before, "{written}");
        }
        g.assert_invariants().unwrap();
    }
}

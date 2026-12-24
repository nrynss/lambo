//! `derive()` — the primary write path, spec §7.
//!
//! Flow, exactly per spec §7: per concept — canonicalize → within-call
//! dedup → match or create → `Derives` edge from the current interaction →
//! pairwise `CoOccurrence` capped at `max_cooccurrence_per_derive` →
//! `Hierarchical` edges from `ParentOf` → mutation batch (every write appends to
//! `Graph`'s ordered log; [`derive`](fn@derive) emits no mutations itself) → daemon notify
//! (see the seam below).
//!
//! ## Derives edges — why `insert_concept`, not `upsert_edge`
//!
//! The pinned flow says step 4 "ensures a Derives edge from `interaction` for
//! every concept". That step is realized by [`Graph::insert_concept`]'s
//! structural edge for **both** outcomes:
//!
//! * **Unmatched → created:** `insert_concept` writes the node *and* the
//!   `Derives` edge (weight 0.9, `reinforcements = 1`, per the fixture
//!   convention). A second `upsert_edge` for the same natural key would
//!   immediately reinforce it (0.9 → 1.9 on first derive) — that is why created
//!   concepts are not re-written.
//! * **Matched → reused:** the node is **re-upserted** with `insert_concept`.
//!   This is the only public write path that emits the required `UpsertNode`,
//!   keeping the §2.4 mutation-ordering contract ("every `UpsertEdge`'s
//!   endpoints were `UpsertNode`'d earlier in the same batch") when derive
//!   writes edges to pre-existing concepts. The re-upsert is idempotent (same
//!   id, stored `Concept` cloned as-is — `gc_survived`/status/etc. preserved),
//!   and its structural `Derives` write *creates* the edge when absent (new
//!   interaction re-deriving an existing concept) or *reinforces* it when
//!   present (same interaction re-deriving — "re-derives reinforce",
//!   natural-key semantics).
//!
//! Reinforcement counting (step 7) uses [`Graph::edge_between`] *before* each
//! write: if the natural key already exists, the write is a duplicate and bumps
//! the edge (counted once per duplicate write, across `Derives` /
//! `CoOccurrence` / `Hierarchical`).
//!
//! ## Within-call dedup
//!
//! Duplicate *contents* in `concepts` are processed once (first occurrence
//! wins, including its `ConceptType`). The pre-pass has already refused a
//! repeat under another type that would be another concept (#403,
//! [`plan_ends`]), so skipping the repeat loses nothing. Two different contents that canonicalize
//! to the same key are collapsed by the matcher: every colliding content
//! resolves `Matched` to the same node and is recorded in `outcome.matched`.
//! The within-call guard tracks every node **written** this call — created, or
//! matched and re-upserted — so a later resolution to a node already written
//! earlier in the call is skipped entirely (no re-upsert, no reinforcement
//! bump): a node is never written twice within one call, and one call can never
//! self-reinforce. `ParentOf` pairs are deduped on the **resolved**
//! `(parent_node, child_node)` pair, so two pairs whose ends canonicalize to
//! the same node pair write exactly one `Hierarchical` edge (re-resolving the
//! duplicate pair's ends is a no-op thanks to the guard).
//!
//! ## Timestamps
//!
//! [`derive`](fn@derive) is synchronous and takes no clock, so every timestamp derives
//! from the interaction node's `created_at` (deterministic, rebuild-test
//! friendly): new concepts are stamped with it, and derive-created
//! `CoOccurrence`/`Hierarchical` edges carry it as `created_at` /
//! `last_reinforced`. `Derives` edges follow [`Graph::insert_concept`]'s
//! convention (edge stamped with the concept's `created_at`).
//!
//! ## `ParentOf` contents
//!
//! Both ends of every pair resolve through the same canonicalize/create path as
//! the `concepts` argument (they may be new or existing). A brand-new content
//! appearing only in `ParentOf` is created as a concept too, with
//! [`PARENT_OF_CONCEPT_TYPE`] (`Entity`) and the same `Derives` edge from the
//! interaction. `ParentOf` contents do **not** join the pairwise `CoOccurrence`
//! step (that is scoped to the call's `concepts` argument). A pair whose ends
//! resolve to the same node is rejected up front — a `Hierarchical` self-loop
//! is a cycle (§5.7) and must never be written.
//!
//! ## Validate-then-mutate (no partial writes)
//!
//! [`derive`](fn@derive) validates every fallible input up front in a read-only pre-pass
//! (interaction exists; raw- and resolved-reflexive `parent_of` pairs), so the
//! write loop that follows cannot fail mid-call — an error never leaves a
//! partial batch in the graph or the mutation log. The loop's
//! reflexive checks remain as unreachable defense-in-depth.
//!
//! ## No daemon notify from here
//!
//! [`derive`](fn@derive) does not signal the daemon. The daemon polls
//! `Graph::epoch` on its tick and reacts to what derive wrote (conflicts,
//! drift, staleness); see `crate::daemon`. `DaemonEvent` (spec §6.1) is the
//! daemon's outbound event, not an inbound notify, so this module contains no
//! channel.

use std::collections::{HashMap, HashSet};

use crate::time::{EventTime, Timestamp};

use crate::graph::canonical::CanonicalizeResult;
use crate::graph::cite::PinnedCitations;
use crate::graph::Graph;

mod cycles;
mod plan;
use crate::types::{
    AgentId, CanonizationStatus, Concept, ConceptType, Edge, EdgeType, LamboError, Node, NodeId,
    SessionId, StoreError,
};
pub(crate) use cycles::{reject_closing_edge, reject_parent_of_cycles};
use plan::{infer_in_call, PlannedNew};
pub(crate) use plan::{plan_ends, CallPlan, End, PlannedEnd};

/// Initial weight of `CoOccurrence` edges written by [`derive`](fn@derive) (module
/// constant per task contract; `Derives`/`Temporal` are Graph-owned at 0.9/1.0).
pub const COOCCURRENCE_WEIGHT: f64 = 0.5;

/// Initial weight of `Hierarchical` edges written by [`derive`](fn@derive) (module
/// constant per task contract).
pub const HIERARCHICAL_WEIGHT: f64 = 0.5;

/// `ConceptType` assigned to contents that appear only in [`ParentOf`] pairs.
/// `derive`'s caller supplies types only for the `concepts` argument; a
/// parent/child that does not already exist must still become a concept, and
/// `Entity` is the generic default (a deliberate decision, recorded at
/// T2's handoff).
pub const PARENT_OF_CONCEPT_TYPE: ConceptType = ConceptType::Entity;

/// Declaration of `Hierarchical` parent→child relationships for one [`derive`](fn@derive)
/// call. Contents are resolved through the same canonicalize/create path as the
/// `concepts` argument.
#[derive(Clone, Copy, Debug)]
pub struct ParentOf<'a> {
    pairs: &'a [(&'a str, &'a str)],
    repo_scope: Option<&'a str>,
}

impl<'a> ParentOf<'a> {
    /// No hierarchical relationships.
    pub fn none() -> Self {
        Self {
            pairs: &[],
            repo_scope: None,
        }
    }

    /// Hierarchical pairs `(parent, child)` in declaration order. Both ends of
    /// each pair resolve (and may be created) as concepts.
    pub fn from_pairs(pairs: &'a [(&'a str, &'a str)]) -> Self {
        Self {
            pairs,
            repo_scope: None,
        }
    }

    /// Repository identity for all path-like Resources of this derive, including
    /// concepts without hierarchy pairs. Existing constructors remain unscoped.
    pub fn with_repo_scope(mut self, repo_scope: Option<&'a str>) -> Self {
        self.repo_scope = repo_scope;
        self
    }

    /// Caller-asserted repository identity for this derive.
    pub fn repo_scope(&self) -> Option<&'a str> {
        self.repo_scope
    }

    /// The `(type, scoped key)` `content` takes in this derive (#129):
    /// `declared` is its type in the call's concepts (looked up there when
    /// `None`); a `parent_of` end the call does not declare is inferred.
    ///
    /// * Unscoped: the declared type, else [`PARENT_OF_CONCEPT_TYPE`]; the
    ///   legacy key.
    /// * A declared Resource takes the scoped key when it
    ///   [`is_path_like`](crate::graph::resource::is_path_like) or is a
    ///   scoped directory (below); any other declared type keeps its legacy
    ///   key.
    /// * An undeclared end that is a scoped directory, the parent of a
    ///   scoped path below it (`src` over `src/main.rs`), is that
    ///   directory's scoped Resource.
    /// * Any other undeclared end is inferred
    ///   ([`crate::graph::resource::infer_identity`]): an existing
    ///   scoped path, else an existing non-Resource concept under the legacy
    ///   key, refused as ambiguous when both exist; with neither, a new
    ///   scoped path only if it reads as a path, else new legacy text.
    ///
    /// `planned` is what the call will have created by the time this end is
    /// written: the dry run ([`plan_ends`]) passes the concepts it has
    /// planned so far, so it infers what the commit will. The commit passes
    /// none, because its earlier concepts are in `graph`.
    pub(crate) fn identity(
        &self,
        content: &str,
        declared: Option<ConceptType>,
        concepts: &[(&str, ConceptType)],
        graph: &Graph,
        planned: &[PlannedNew<'_>],
    ) -> Result<(ConceptType, Option<String>), LamboError> {
        use crate::graph::resource::{is_path_like, scoped_key_unchecked, Inferred};
        let declared = declared.or_else(|| {
            concepts
                .iter()
                .find(|(c, _)| *c == content)
                .map(|(_, t)| *t)
        });
        let Some(scope) = self.repo_scope else {
            return Ok((declared.unwrap_or(PARENT_OF_CONCEPT_TYPE), None));
        };
        if let Some(kind) = declared {
            let scoped = kind == ConceptType::Resource
                && (is_path_like(content)
                    || self.is_scoped_dir(content, concepts, graph, planned)?);
            return Ok((kind, scoped.then(|| scoped_key_unchecked(content, scope))));
        }
        if self.is_scoped_dir(content, concepts, graph, planned)? {
            return Ok((
                ConceptType::Resource,
                Some(scoped_key_unchecked(content, scope)),
            ));
        }
        match infer_in_call(content, graph, scope, planned)? {
            Inferred::Scoped(key) => Ok((ConceptType::Resource, Some(key))),
            Inferred::Legacy => Ok((PARENT_OF_CONCEPT_TYPE, None)),
            Inferred::Ambiguous(ends) => {
                use crate::types::ReferenceRefusalKind;
                let ids: Vec<NodeId> = ends.iter().filter_map(|end| end.node()).collect();
                let kind = if ids.len() == ends.len() {
                    ReferenceRefusalKind::Ambiguous {
                        candidates: crate::surface::resolve::candidates(graph, &ids),
                    }
                } else {
                    // At least one of them is a concept this call creates: it
                    // has no id to name it by.
                    ReferenceRefusalKind::AmbiguousInCall
                };
                Err(crate::surface::resolve::refusal(
                    crate::types::ReferenceField::ParentOf,
                    None,
                    content,
                    kind,
                ))
            }
        }
    }

    /// Whether `content` is the parent, in one of this call's pairs, of a
    /// scoped path directly or deeply below it (`src` over `src/main.rs`):
    /// then it names that repository's directory, not a shared Entity.
    /// Trailing separators are folded, so `src/` and `src` are
    /// one directory.
    fn is_scoped_dir(
        &self,
        content: &str,
        concepts: &[(&str, ConceptType)],
        graph: &Graph,
        planned: &[PlannedNew<'_>],
    ) -> Result<bool, LamboError> {
        if self.repo_scope.is_none() {
            return Ok(false);
        }
        let base = content.trim().trim_end_matches(['/', '\\']);
        if base.is_empty() {
            return Ok(false);
        }
        for &(parent, child) in self.pairs {
            if parent != content {
                continue;
            }
            let below = child
                .trim()
                .strip_prefix(base)
                .is_some_and(|rest| rest.len() > 1 && rest.starts_with(['/', '\\']));
            // The child is strictly longer, so this recursion ends.
            if below
                && self
                    .identity(child, None, concepts, graph, planned)?
                    .1
                    .is_some()
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// [`Self::identity`] of a concept the call declares as `kind`, against
    /// the live graph (the commit's question).
    pub(crate) fn concept_identity(
        &self,
        content: &str,
        kind: ConceptType,
        concepts: &[(&str, ConceptType)],
        graph: &Graph,
    ) -> Result<Option<String>, LamboError> {
        Ok(self.identity(content, Some(kind), concepts, graph, &[])?.1)
    }

    /// Canonicalize a concept the call declares, under [`Self::identity`],
    /// against the graph and the concepts this call has created so far
    /// (`created_this_call`; empty where nothing has been written).
    pub(crate) fn canonicalize_concept(
        &self,
        content: &str,
        kind: ConceptType,
        concepts: &[(&str, ConceptType)],
        created_this_call: &HashSet<NodeId>,
        graph: &Graph,
    ) -> Result<crate::graph::canonical::CanonicalizeResult, LamboError> {
        let key = self.concept_identity(content, kind, concepts, graph)?;
        crate::graph::resource::canonicalize_keyed(content, graph, kind, created_this_call, key)
    }

    /// Raw `(parent, child)` pairs in declaration order (read-only accessor so
    /// the async hybrid twin in [`crate::graph::hybrid`] can mirror derive's
    /// validation + Hierarchical edge steps without owning the field).
    pub fn pairs(&self) -> &'a [(&'a str, &'a str)] {
        self.pairs
    }
}
/// Summary of one `derive` call — returned by both the sync
/// [`derive`](fn@derive) and its async hybrid twin ([`crate::graph::hybrid::derive`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeriveOutcome {
    /// Concepts created by this call (fresh nodes), in resolution order:
    /// `concepts` argument first, then `ParentOf` contents.
    pub created: Vec<NodeId>,
    /// Concepts matched to pre-existing nodes (or to a node created earlier in
    /// this same call), in the same resolution order. `matched` is faithful to
    /// the `derive` contract: every entry here was re-upserted (or, within the
    /// same call, written) and carries/reinforces a `Derives` edge from the
    /// interaction. Hybrid semantic merges are NOT recorded here — see
    /// [`Self::semantic_merged`].
    pub matched: Vec<NodeId>,
    /// Targets of hybrid semantic merges (only populated by
    /// [`crate::graph::hybrid::derive`]): pre-existing concepts a hybrid write
    /// merged against via a decaying `Semantic` edge. Kept separate from
    /// [`Self::matched`] because a merge does NOT re-upsert the target nor add
    /// a `Derives` edge to it — `matched` must retain its "re-derived /
    /// Derives-reinforced" meaning for sync `derive` consumers.
    pub semantic_merged: Vec<NodeId>,
    /// Number of duplicate natural-key writes in this call that bumped an
    /// existing edge (`Derives` / `CoOccurrence` / `Hierarchical`).
    pub reinforced: usize,
    /// Concepts this call **persisted with a vector** — *applied ≠ embedded* as
    /// a first-class fact. Counts entries of [`Self::created`] whose
    /// row carries an embedding; sync (canonical) `derive` never embeds, so it
    /// is always `0` here and only [`crate::graph::hybrid::derive`] can raise
    /// it. `matched` entries are pre-existing rows and are not re-counted.
    pub embedded: usize,
    /// Citation `Dependency` edges this call **added** (#36 PR 4): a
    /// re-sent citation reinforces its edge and is counted in
    /// [`Self::reinforced`] instead.
    pub cited: usize,
    /// `Contradicts` edges this call **added** (#19(b), `against`): a
    /// re-sent contradiction reinforces its edge and is counted in
    /// [`Self::reinforced`] instead.
    pub contradicted: usize,
    /// Vector hits at or above the merge threshold that the merge guards
    /// refused (#193, hybrid only): the write did not merge into them.
    pub merge_guarded: MergeGuarded,
    /// `SuspectedSupersedes` edges this call added (#198, hybrid only): an
    /// identifier-refused hit that the trigger judged a possible undeclared
    /// replacement ([`crate::graph::suspected`]).
    pub suspected: usize,
    /// Replacement candidates (#198 part c, hybrid only): for each concept
    /// this call created, the existing concepts it most likely replaces
    /// ([`crate::graph::suspected::replacement`]), ranked by cosine and
    /// capped per concept. Informational only: nothing is recorded for
    /// them. Empty for a sync derive, which has no vectors.
    pub replacement_candidates: Vec<crate::graph::suspected::replacement::ReplacementCandidate>,
}

/// What the hybrid merge guards refused in one call (#193), per guard:
/// vector hits at or above `semantic_match_threshold` that were not merge
/// candidates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MergeGuarded {
    /// The hit's text names other identifiers (digit runs or identifier
    /// tokens differ).
    pub identifiers: usize,
    /// The written content is declared `against` the hit.
    pub contradicts: usize,
    /// The hit has the written content's canonical key in another word
    /// order, and one of the two is a sentence (#375): another statement.
    pub word_order: usize,
}

impl MergeGuarded {
    pub(crate) fn count(&mut self, why: crate::graph::hybrid::MergeGuard) {
        match why {
            crate::graph::hybrid::MergeGuard::Identifiers => self.identifiers += 1,
            crate::graph::hybrid::MergeGuard::Contradicts => self.contradicts += 1,
            crate::graph::hybrid::MergeGuard::WordOrder => self.word_order += 1,
        }
    }

    /// Whether nothing was refused.
    pub fn is_empty(&self) -> bool {
        self.identifiers == 0 && self.contradicts == 0 && self.word_order == 0
    }
}

/// The primary write path (spec §7): derive `concepts` from `interaction`,
/// declared `ParentOf` hierarchies, and pairwise `CoOccurrence` among the
/// call's concepts.
///
/// * `interaction` must name an existing `Interaction` node — otherwise
///   `NotFound`.
/// * `concepts` are deduplicated by content (first occurrence wins), then each
///   is canonicalized: an unmatched key creates a concept (with an
///   automatic `Derives` edge from `interaction`); a matched key reuses the
///   existing node (re-upserted so the mutation batch stays well-ordered).
/// * Every concept in the call is guaranteed a `Derives` edge from
///   `interaction` (created or reinforced — see module docs).
/// * Pairwise `CoOccurrence` edges in call order, at most
///   `max_cooccurrence_per_derive` per call, initial weight
///   [`COOCCURRENCE_WEIGHT`].
/// * `parent_of` pairs become `Hierarchical` edges, initial weight
///   [`HIERARCHICAL_WEIGHT`].
///
/// Returns the [`DeriveOutcome`] (created / matched / reinforced counts). All
/// mutations flow through `Graph`'s write APIs into its ordered log; [`derive`](fn@derive)
/// is synchronous and pure of I/O, and does not notify the daemon (see the
/// module docs).
pub fn derive(
    graph: &mut Graph,
    interaction: NodeId,
    agent: &AgentId,
    concepts: &[(&str, ConceptType)],
    parent_of: &ParentOf,
    max_cooccurrence_per_derive: usize,
) -> Result<DeriveOutcome, LamboError> {
    derive_cited(
        graph,
        interaction,
        agent,
        concepts,
        parent_of,
        max_cooccurrence_per_derive,
        &PinnedCitations::default(),
    )
}

/// [`derive`](fn@derive) with citations (#36 PR 4) and contradictions
/// (#19(b)), as accepted by [`crate::graph::cite::validate_planned`]. With none it
/// is exactly `derive`.
///
/// Inside the one transaction: the pinned references are re-resolved
/// against the graph before anything is written (`cite::recheck_all`), the
/// concepts and their edges are written, then the citation and
/// contradiction edges (`cite::write_all_edges`); any refusal undoes the
/// whole write.
pub(crate) fn derive_cited(
    graph: &mut Graph,
    interaction: NodeId,
    agent: &AgentId,
    concepts: &[(&str, ConceptType)],
    parent_of: &ParentOf,
    max_cooccurrence_per_derive: usize,
    pinned: &PinnedCitations,
) -> Result<DeriveOutcome, LamboError> {
    // Step 1 — validate the interaction node. Both a missing node and a node
    // that is not an Interaction are NotFound per the pinned contract.
    let (interaction_created_at, interaction_event_time) = match graph.node(interaction) {
        Some(Node::Interaction(i)) => (i.created_at, i.event_time),
        Some(_) => {
            return Err(LamboError::Store(StoreError::NotFound(format!(
                "derive: node {interaction} exists but is not an Interaction"
            ))))
        }
        None => {
            return Err(LamboError::Store(StoreError::NotFound(format!(
                "derive: interaction node {interaction} not found in graph"
            ))))
        }
    };
    let session_id = graph.session_id().clone();

    validate(graph, concepts, parent_of)?;

    // One transaction: the pre-pass above refuses everything it can see,
    // and the write loop's own refusal (a Hierarchical cycle a concurrent
    // writer closed after the pre-pass could have seen it) undoes whatever
    // the loop wrote before it.
    graph.transaction(|graph| {
        crate::graph::cite::recheck_all(graph, pinned, parent_of.repo_scope())?;
        let mut written = crate::graph::cite::Written::default();
        let mut outcome = derive_after_validation(
            graph,
            interaction,
            agent,
            concepts,
            parent_of,
            max_cooccurrence_per_derive,
            interaction_created_at,
            interaction_event_time,
            session_id.clone(),
            &mut written.by_content,
        )?;
        if !pinned.is_empty() {
            crate::graph::cite::write_all_edges(
                graph,
                pinned,
                &written,
                crate::graph::cite::Stamp {
                    created_at: interaction_created_at,
                    event_time: interaction_event_time,
                },
                &session_id,
                &mut outcome,
            )?;
        }
        Ok(outcome)
    })
}

/// [`derive`](fn@derive)'s read-only pre-pass, on its own so a caller can run
/// it **before** deciding to write.
///
/// That caller is the asynchronous ack path
/// ([`crate::Memory::derive_async_as`]): the errors below are the ones an agent
/// can fix, and they must still surface at call time rather than on a receipt.
/// Extracted rather than reimplemented — a second copy of these checks would be
/// a second set of rules, and the whole point of validate-then-mutate is that
/// there is one.
///
/// Read-only: [`canonicalize`](crate::graph::canonical::canonicalize) writes nothing, so a failure here leaves the
/// graph exactly as it was.
pub fn validate(
    graph: &Graph,
    concepts: &[(&str, ConceptType)],
    parent_of: &ParentOf,
) -> Result<(), LamboError> {
    validate_planned(graph, concepts, parent_of).map(|_| ())
}

/// [`validate`], returning the dry run it checked ([`plan_ends`]), so the
/// ack's citation and name checks read the same identities
/// ([`crate::graph::cite::validate_planned`]).
pub(crate) fn validate_planned<'a>(
    graph: &Graph,
    concepts: &[(&'a str, ConceptType)],
    parent_of: &ParentOf<'a>,
) -> Result<CallPlan<'a>, LamboError> {
    crate::graph::resource::require_repo_scope(parent_of.repo_scope())?;
    // Pre-pass (read-only): hoist every fallible input check here so the write
    // loop below cannot fail mid-call — derive is validate-then-mutate, never
    // partially applied. The dry run writes nothing. It refuses a sentence
    // that reaches a durable name in another word order (#375) and a label
    // text that matches two concepts, among the stored ones and the ones
    // this call creates (#403), and it gives
    // every text its planned identity, an [`End`], which the checks below
    // compare instead of canonical keys: two reversed statements share a key
    // and are two concepts.
    let plan = plan_ends(graph, concepts, parent_of)?;
    // Content that canonicalizes to an empty key (empty, whitespace-
    // only, or stopword-only input) would collapse onto one key-"" concept with
    // a frozen arbitrary type — rejected up front, before any write.
    // A stored Observation is never matched by its text, so re-deriving an
    // Observation that ALREADY exists as one would create a brand-new node on
    // every reference — splitting one concept in two with nothing logged. That
    // silent identity loss is refused here, up front, before any write. A
    // FIRST-time Observation still derives normally: it is a fresh
    // context-overflow record, exactly what demote produces.
    for (&(content, concept_type), planned) in concepts.iter().zip(&plan.concepts) {
        reject_empty_key(content, &planned.key)?;
        reject_repeated_observation(content, concept_type, planned, graph)?;
    }
    // A child may have at most ONE Hierarchical parent: the
    // hierarchy is a tree (see `reject_second_hierarchical_parent`;
    // `scripts/cloudops/_lambo.py::check_single_source` used to guard this
    // client-side — the engine now owns it). Checked here, up front, across
    // both this call and any Hierarchical parent already in the graph.
    let mut pending_hier_parents: HashMap<End, (&str, &PlannedEnd)> = HashMap::new();
    for (&(parent, child), [p, c]) in parent_of.pairs.iter().zip(&plan.pairs) {
        if parent == child {
            return Err(LamboError::Store(StoreError::Invariant(format!(
                "derive: parent_of pair ({parent}, {child}) is reflexive — a Hierarchical \
                 self-loop is a cycle (spec §5.7)"
            ))));
        }
        reject_empty_key(parent, &p.key)?;
        reject_empty_key(child, &c.key)?;
        if p.end == c.end {
            // An input refusal (#294): a fact about this pair against this
            // graph. Spellings that are one concept on any graph (two labels
            // "user schema" and "schema user") are refused at the ack
            // already; a synonym or name declared since the ack can make two
            // ends one concept only at apply, and a replay then settles the
            // write `failed` rather than stopping. Two statements in
            // different word orders are two concepts, so a pair of them is
            // accepted (#375).
            return Err(LamboError::Store(StoreError::input_refusal(format!(
                "derive: parent_of pair ({parent}, {child}) resolves to the same concept \
                 (canonical key {:?}) — a Hierarchical self-loop is a cycle (spec §5.7)",
                p.key
            ))));
        }
        reject_second_hierarchical_parent(child, c, (parent, p), graph, &mut pending_hier_parents)?;
    }
    // A pair that would close a Hierarchical cycle with the graph's existing
    // edges or the call's other pairs (spec §5.7); see `cycles`.
    reject_parent_of_cycles(graph, parent_of, &plan)?;
    Ok(plan)
}

/// [`derive`](fn@derive)'s write half, after [`validate`] has passed.
///
/// Split out only so the pre-pass could be lifted into its own public function
/// without moving the write loop; the two are still called back to back by
/// `derive` and by nothing else.
#[allow(clippy::too_many_arguments)]
fn derive_after_validation(
    graph: &mut Graph,
    interaction: NodeId,
    agent: &AgentId,
    concepts: &[(&str, ConceptType)],
    parent_of: &ParentOf,
    max_cooccurrence_per_derive: usize,
    interaction_created_at: Timestamp,
    interaction_event_time: Option<EventTime>,
    session_id: SessionId,
    by_content: &mut HashMap<String, NodeId>,
) -> Result<DeriveOutcome, LamboError> {
    let mut outcome = DeriveOutcome::default();
    // Nodes written earlier in THIS call (created, or matched and re-upserted).
    // Their node and Derives edge are already written; a later content that
    // canonicalizes to the same node (key collision) must not re-upsert and
    // accidentally reinforce the edge just written — one call never
    // self-reinforces.
    let mut written_this_call: HashSet<NodeId> = HashSet::new();

    // Steps 2–4 — dedup by content, canonicalize, match-or-create, and ensure
    // the Derives edge (via insert_concept's structural edge; see module docs).
    let mut seen_contents: HashSet<&str> = HashSet::with_capacity(concepts.len());
    let mut call_nodes: Vec<NodeId> = Vec::with_capacity(concepts.len());
    // The concepts THIS call CREATED, never one it only matched: what the
    // in-call lookup may match beside the stored non-Observations (#375). See
    // `resolve_concept` for why every step that may create needs it.
    let mut created_this_call: HashSet<NodeId> = HashSet::new();
    for &(content, concept_type) in concepts {
        // A repeat is the concept its first entry is, whatever its type:
        // `validate` refused the call otherwise (#403, `plan_ends`).
        if !seen_contents.insert(content) {
            continue;
        }
        let key = parent_of.concept_identity(content, concept_type, concepts, graph)?;
        let node = resolve_concept(
            graph,
            content,
            concept_type,
            interaction,
            agent,
            interaction_created_at,
            &session_id,
            &mut written_this_call,
            &mut outcome,
            &mut created_this_call,
            key,
        )?;
        // #36 PR 4: what each content was written as, for its citations.
        by_content.insert(content.to_string(), node);
        // Two different contents can canonicalize to the same node (key
        // collision); dedup by node id so the CoOccurrence step never writes a
        // self-loop for them.
        if !call_nodes.contains(&node) {
            call_nodes.push(node);
        }
    }

    // Step 5 — pairwise CoOccurrence among the call's concepts (created +
    // matched, deduped), in call order, capped at max_cooccurrence_per_derive
    // edges per call. Direction: earlier-in-call -> later-in-call (CoOccurrence
    // is symmetric; this convention keeps writes deterministic). Policy note:
    // the cap biases connectivity toward early concepts in a large call (first
    // 10 pairs = pairs among roughly the first 5 concepts of 8) —
    // spec-§7-allowed, worth revisiting if recall balancing ever cares.
    let mut written = 0usize;
    'pairs: for i in 0..call_nodes.len() {
        for j in (i + 1)..call_nodes.len() {
            if written >= max_cooccurrence_per_derive {
                break 'pairs;
            }
            let (source, target) = pair_direction(graph, call_nodes[i], call_nodes[j]);
            if graph
                .edge_between(source, target, EdgeType::CoOccurrence)
                .is_some()
            {
                outcome.reinforced += 1;
            }
            graph.upsert_edge(Edge {
                event_time: interaction_event_time,
                id: NodeId::new(),
                session_id: session_id.clone(),
                source,
                target,
                edge_type: EdgeType::CoOccurrence,
                weight: COOCCURRENCE_WEIGHT,
                reinforcements: 1,
                created_at: interaction_created_at,
                last_reinforced: interaction_created_at,
            })?;
            written += 1;
        }
    }

    // Step 6 — Hierarchical edges from parent_of. Reflexive pairs (raw-content
    // equal, or canonicalizing to the same node) are rejected up front: a
    // Hierarchical self-loop is a cycle and would trip assert_invariants.
    // Pairs are deduped on the RESOLVED (parent_node, child_node) pair: two
    // pairs whose ends canonicalize to the same node pair (key collision) must
    // write exactly one Hierarchical edge. Re-resolving the duplicate pair's
    // ends is a write no-op — the within-call guard skips already-written
    // nodes (only recording them in outcome.matched).
    let mut seen_pairs: HashSet<(NodeId, NodeId)> = HashSet::with_capacity(parent_of.pairs.len());
    for &(parent, child) in parent_of.pairs {
        // Defense-in-depth: both reflexive checks were hoisted to the pre-pass
        // (validate-then-mutate) and are unreachable here — kept
        // so a future edit cannot silently reintroduce a reflexive write.
        if parent == child {
            return Err(LamboError::Store(StoreError::Invariant(format!(
                "derive: parent_of pair ({parent}, {child}) is reflexive — a Hierarchical \
                 self-loop is a cycle (spec §5.7)"
            ))));
        }
        let (parent_type, parent_key) = parent_of.identity(parent, None, concepts, graph, &[])?;
        let parent_node = resolve_concept(
            graph,
            parent,
            parent_type,
            interaction,
            agent,
            interaction_created_at,
            &session_id,
            &mut written_this_call,
            &mut outcome,
            &mut created_this_call,
            parent_key,
        )?;
        let (child_type, child_key) = parent_of.identity(child, None, concepts, graph, &[])?;
        let child_node = resolve_concept(
            graph,
            child,
            child_type,
            interaction,
            agent,
            interaction_created_at,
            &session_id,
            &mut written_this_call,
            &mut outcome,
            &mut created_this_call,
            child_key,
        )?;
        if parent_node == child_node {
            return Err(LamboError::Store(StoreError::input_refusal(format!(
                "derive: parent_of pair ({parent}, {child}) resolves to the same concept \
                 {parent_node} — a Hierarchical self-loop is a cycle (spec §5.7)"
            ))));
        }
        if !seen_pairs.insert((parent_node, child_node)) {
            // Same resolved node pair as an earlier pair in this call — the
            // Hierarchical edge was already written; skip the duplicate.
            continue;
        }
        // The authoritative cycle check, against the graph as written so far
        // (the pre-pass already refused what it could see). `derive` runs
        // this inside one transaction, so a refusal here writes nothing.
        reject_closing_edge(graph, parent, child, parent_node, child_node)?;
        if graph
            .edge_between(parent_node, child_node, EdgeType::Hierarchical)
            .is_some()
        {
            outcome.reinforced += 1;
        }
        graph.upsert_edge(Edge {
            event_time: interaction_event_time,
            id: NodeId::new(),
            session_id: session_id.clone(),
            source: parent_node,
            target: child_node,
            edge_type: EdgeType::Hierarchical,
            weight: HIERARCHICAL_WEIGHT,
            reinforcements: 1,
            created_at: interaction_created_at,
            last_reinforced: interaction_created_at,
        })?;
    }

    Ok(outcome)
}

/// Canonicalize `content` and either create the concept (unmatched) or
/// reuse the existing node (matched), guaranteeing a `Derives` edge from
/// `interaction` in both cases (created by [`Graph::insert_concept`]'s
/// structural edge; reinforced when the natural key already exists). Records
/// the node in `outcome.created` / `outcome.matched` and counts Derives
/// reinforcements in `outcome.reinforced`. Every node written this call
/// (created, or matched and re-upserted) is tracked in `written_this_call`; a
/// later resolution to the same node skips the write and the reinforcement
/// entirely — one call never self-reinforces — but still records the match.
///
/// `created_this_call` holds only the nodes this call **created**, and is
/// what the lookup may match beside the stored non-Observations (#375):
/// a stored `Observation` is never matched by its text (agent-declared
/// content must not attach to a *demoted* context-overflow record), but that
/// rule was never meant to hide one this same derive just declared. Without
/// the set, a call carrying `concepts: [(X, Observation)]` and
/// `parent_of: [(doc, X)]` creates X twice — once as the declared
/// Observation, once as a bare `Entity` — splitting X's supporting
/// interactions in two. It is kept apart from `written_this_call`, which
/// also holds matched nodes: a stored Observation the call reached through
/// its durable name must not become matchable by its own text (Lean
/// `Statement.call_holds_created_only`). Every step that may create a
/// concept passes it, the declared concepts and the `parent_of` ends alike.
// Private helper: every parameter is a distinct input with no natural grouping
// (a params struct would obscure the call sites); kept under review by tests.
#[allow(clippy::too_many_arguments)]
fn resolve_concept(
    graph: &mut Graph,
    content: &str,
    concept_type: ConceptType,
    interaction: NodeId,
    agent: &AgentId,
    created_at: Timestamp,
    session_id: &SessionId,
    written_this_call: &mut HashSet<NodeId>,
    outcome: &mut DeriveOutcome,
    created_this_call: &mut HashSet<NodeId>,
    scoped_key: Option<String>,
) -> Result<NodeId, LamboError> {
    match crate::graph::resource::canonicalize_keyed(
        content,
        graph,
        concept_type,
        created_this_call,
        scoped_key,
    )? {
        CanonicalizeResult::Unmatched { key } => {
            let concept = Concept {
                id: NodeId::new(),
                session_id: session_id.clone(),
                content: content.to_string(),
                canonical_key: key,
                concept_type,
                origin_interaction: interaction,
                origin_agent: agent.clone(),
                created_at,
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
            };
            let id = concept.id;
            // Writes UpsertNode + the structural Derives edge (weight 0.9).
            graph.insert_concept(concept, interaction)?;
            written_this_call.insert(id);
            // The only arm that adds to the created set.
            created_this_call.insert(id);
            outcome.created.push(id);
            Ok(id)
        }
        CanonicalizeResult::Matched { node, .. } => {
            if written_this_call.contains(&node) {
                // Node + Derives edge already written earlier in this call
                // (created, or matched and re-upserted). A second text
                // resolving to it again must not re-upsert — that
                // would self-reinforce the just-written Derives edge. Record
                // the match and return.
                outcome.matched.push(node);
                return Ok(node);
            }
            let existing = match graph.node(node) {
                Some(Node::Concept(c)) => c.clone(),
                _ => {
                    return Err(LamboError::Store(StoreError::Invariant(format!(
                        "derive: canonicalize matched {node} but the stored node is not a Concept"
                    ))))
                }
            };
            // Re-upsert the node (keeps the drained batch well-ordered: every
            // edge endpoint was node-upserted earlier in the batch) and ensure
            // the Derives edge from `interaction`. A duplicate natural key
            // (re-derive from the same interaction) reinforces it — counted.
            if graph
                .edge_between(interaction, node, EdgeType::Derives)
                .is_some()
            {
                outcome.reinforced += 1;
            }
            graph.insert_concept(existing, interaction)?;
            // Matched, not created: into `written_this_call` only.
            written_this_call.insert(node);
            outcome.matched.push(node);
            Ok(node)
        }
    }
}

/// CoOccurrence is symmetric (module doc), so a pair may already exist in
/// either direction: a swapped-order re-derive (`derive([x,y])` then
/// `derive([y,x])`) must reinforce the existing edge, not create a reverse
/// duplicate (which would violate derive's exit criterion and double-count the
/// pair in the density dimension). Fresh edges keep the
/// deterministic earlier-in-call -> later-in-call direction; when only the
/// reverse edge exists, its direction is adopted so the natural-key dedup
/// reinforces instead of inserting a second edge.
fn pair_direction(graph: &Graph, a: NodeId, b: NodeId) -> (NodeId, NodeId) {
    if graph.edge_between(a, b, EdgeType::CoOccurrence).is_some() {
        (a, b)
    } else if graph.edge_between(b, a, EdgeType::CoOccurrence).is_some() {
        (b, a)
    } else {
        (a, b)
    }
}

/// Empty-key guard: reject content whose canonical key is empty — empty,
/// whitespace-only, or stopword-only input would all collapse onto one key-""
/// concept with a frozen arbitrary type. Typed `Invariant` error, raised at the
/// entry point before anything is written.
fn reject_empty_key(content: &str, key: &str) -> Result<(), LamboError> {
    if key.is_empty() {
        return Err(LamboError::Store(StoreError::Invariant(format!(
            "derive: content {:?} canonicalizes to an empty key (empty, whitespace-only, \
             or stopword-only content is rejected)",
            content
        ))));
    }
    Ok(())
}

/// Refuse re-deriving an Observation that already exists as an
/// Observation in the graph.
///
/// A stored Observation is deliberately never matched by its text
/// (`canonical::canonicalize`), so re-referencing the same Observation
/// content used to create a **brand-new node every time**, silently
/// splitting one concept in two. Deriving a fresh Observation is still
/// legitimate — a context-overflow record, the same thing `demote` writes —
/// so this refuses only the identity-losing re-reference, up front, before
/// any write (validate-then-mutate).
///
/// What counts as "already exists" has two legs (#375; Lean
/// `Statement.repeatsObservation_iff`):
///
/// * **No durable name answered.** A stored Observation with the text's
///   canonical key **and word order** is a repeat. An Observation with the
///   same words in another order is another statement, and derives.
/// * **A durable name answered and took the text.** Any stored Observation
///   whose key is the name's target's canonical key (the key the name leg
///   returns) is a repeat, **in any word order**. This leg is still needed
///   under the name rule: the name's own words, and a text whose synonym row
///   leads to the target, pass that rule without having the target's word
///   order, and when the target is an Observation each of them would fold
///   into it. So the `Canonical` strategy never folds a declared Observation
///   into a named Observation. A text the name rule refuses never reaches
///   this check.
///
/// Two limits are deliberate anti-false-refusal choices, not gaps:
/// (a) a **first** Observation derive is unguarded — the guard only stops
/// duplicate-Observation escalation, so a caller who declares a fresh
/// identifier as Observation once still gets that node; (b) Observation-over-
/// Entity is intentionally permitted, so an Observation whose key matches an
/// existing non-Observation concept still derives (it is "a note about an
/// existing concept", not a second identity record). Only a second
/// **Observation** is refused here.
///
/// `demote` is NOT subject to this refusal: demote may still produce
/// a same-key Observation (per-sentence overflow records can repeat a key), so
/// duplicate-key Observations remain legal at the store/model level — this
/// guard is derive-only (caller-declared identity).
///
/// The refusal is an [input refusal](StoreError::is_input_refusal) (#294):
/// two derives of one Observation can both pass the ack, so the second is
/// refused only when it applies, and a replay settles it `failed`.
fn reject_repeated_observation(
    content: &str,
    concept_type: ConceptType,
    planned: &PlannedEnd,
    graph: &Graph,
) -> Result<(), LamboError> {
    if concept_type != ConceptType::Observation {
        return Ok(());
    }
    let key = planned.key.as_str();
    let mut observations = graph
        .concepts()
        .filter(|c| c.concept_type == ConceptType::Observation && c.canonical_key == key);
    let exists = if planned.named {
        observations.next().is_some()
    } else {
        let order = crate::graph::canonical::ordered_stems(content);
        observations.any(|c| crate::graph::canonical::ordered_stems(&c.content) == order)
    };
    if exists {
        return Err(LamboError::Store(StoreError::input_refusal(format!(
            "derive: content {content:?} is declared as an Observation, but an Observation with \
             the same canonical key ({key:?}) already exists. Observation opts out of identity \
             (never matched), so re-deriving it would silently split one concept in two. Refusing; \
             use a non-Observation type (e.g. Entity/Resource) for stable identifiers."
        ))));
    }
    Ok(())
}

/// A concept may have at most ONE Hierarchical parent, checked
/// at the derive `parent_of` boundary (validate-then-mutate: nothing written).
///
/// The hierarchy is a tree: `parent_of` names one containing parent per
/// child. Before #36 a second parent also silently removed the child from
/// every parent's (then exclusive) blast radius; since #36 a child counts as a
/// dependent of each parent, so the guard is kept for the tree shape, not for
/// the count. `scripts/cloudops/_lambo.py::check_single_source` guarded this
/// client-side; the engine owns it, persisted across calls. Re-deriving the
/// SAME containment (same parent) is fine — it reinforces, it does not add a
/// second parent.
///
/// Child and parent are the dry run's [`End`]s, never canonical keys (#375):
/// two reversed statements share a key and are two concepts, so one may be
/// the parent of a child the other is not, and a child's existing parents
/// are read from the child's own node (only when the child is a stored
/// concept) and compared by node id.
///
/// Scope is deliberately limited to a second **Hierarchical** parent: a child
/// that also depends on something through `Dependency`/`Causal` edges is the
/// designed multi-source case (`record-action` fans
/// `produces`/`modifies`/`depends_on`). Refusing those would be wrong, not a
/// gap.
///
/// The refusal is an [input refusal](StoreError::is_input_refusal) (#294),
/// for the same reason as [`reject_repeated_observation`]'s. It names both
/// parents by their text, and a stored one by its id too: two different
/// parents can share a canonical key.
fn reject_second_hierarchical_parent<'p>(
    child: &str,
    child_end: &PlannedEnd,
    (parent, parent_end): (&'p str, &'p PlannedEnd),
    graph: &Graph,
    pending: &mut HashMap<End, (&'p str, &'p PlannedEnd)>,
) -> Result<(), LamboError> {
    let named = |content: &str, node: Option<NodeId>| match node {
        Some(id) => format!("{content:?} (concept {id})"),
        None => format!("{content:?}"),
    };
    let second_parent = |prev: String| {
        let declared = named(parent, parent_end.end.node());
        LamboError::Store(StoreError::input_refusal(format!(
            "derive: child {child:?} already has Hierarchical parent {prev}; declaring \
             parent {declared} would give it a second Hierarchical parent. A concept has at \
             most one Hierarchical parent: the hierarchy is a tree. Keep the existing parent \
             {prev} and express the other relationship as a record-action edge."
        )))
    };
    // In-batch: the child was already assigned a (different) parent this call.
    if let Some((prev_parent, prev)) = pending.get(&child_end.end) {
        if prev.end == parent_end.end {
            return Ok(()); // same containment re-declared — deduped later, fine
        }
        return Err(second_parent(named(prev_parent, prev.end.node())));
    }
    // Cross-call: the child's stored concept already has a Hierarchical
    // parent that is not the declared one. A child the call creates has none.
    if let End::Node(child_node) = child_end.end {
        let other = graph
            .hierarchical_parents(child_node)
            .filter(|parent| *parent != child_node && Some(*parent) != parent_end.end.node())
            .find_map(|parent| match graph.node(parent) {
                Some(Node::Concept(pc)) => Some(pc),
                _ => None,
            });
        if let Some(prev) = other {
            return Err(second_parent(named(&prev.content, Some(prev.id))));
        }
    }
    pending.insert(child_end.end, (parent, parent_end));
    Ok(())
}

#[cfg(test)]
mod statement_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::Timestamp;
    use uuid::Uuid;

    use crate::graph::canonical::canonical_key;
    use crate::graph::demote::demote;
    use crate::types::{Interaction, Mutation};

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

    /// Same shape as graph.rs's `concept()` helper (chunk_group_id: None);
    /// `canonical_key` is computed the way derive's matcher would, so a
    /// pre-seeded concept is actually matchable by `derive`.
    fn concept(id: u64, origin: NodeId, content: &str) -> Concept {
        Concept {
            id: NodeId(Uuid::from_u64_pair(2, id)),
            session_id: sid(),
            content: content.into(),
            canonical_key: canonical_key(content, |_| None),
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

    /// Fresh graph with one interaction (chain head), returning (graph, iid).
    fn graph_with_interaction(id: u64, at_min: i64) -> (Graph, NodeId) {
        let mut g = Graph::new(sid());
        let i = interaction(id, None, at_min);
        let iid = i.id;
        g.insert_interaction(i).unwrap();
        (g, iid)
    }

    fn derives_of(g: &Graph, concept: NodeId) -> Vec<NodeId> {
        g.in_neighbors_typed(concept, EdgeType::Derives)
    }

    fn concept_of(g: &Graph, id: NodeId) -> &Concept {
        match g.node(id) {
            Some(Node::Concept(c)) => c,
            other => panic!("{id} is not a concept node: {other:?}"),
        }
    }

    #[test]
    fn derive_creates_concepts_derives_and_cooccurrence() {
        let (mut g, iid) = graph_with_interaction(1, 0);
        let out = derive(
            &mut g,
            iid,
            &agent(),
            &[
                ("user schema", ConceptType::Entity),
                ("auth middleware", ConceptType::Logic),
            ],
            &ParentOf::none(),
            10,
        )
        .unwrap();

        assert_eq!(out.created.len(), 2);
        assert!(out.matched.is_empty());
        assert_eq!(out.reinforced, 0);

        let a = g.node(out.created[0]).unwrap();
        let b = g.node(out.created[1]).unwrap();
        assert!(matches!(a, Node::Concept(_)));
        assert!(matches!(b, Node::Concept(_)));

        // Two Derives edges, weight 0.9 / reinforcements 1 (fresh, NOT bumped).
        for &cid in &out.created {
            let d = g
                .edge_between(iid, cid, EdgeType::Derives)
                .expect("derives");
            assert_eq!(d.weight, 0.9);
            assert_eq!(d.reinforcements, 1);
        }
        // One CoOccurrence edge, weight 0.5.
        let c = g
            .edge_between(out.created[0], out.created[1], EdgeType::CoOccurrence)
            .expect("cooccurrence");
        assert_eq!(c.weight, 0.5);
        assert_eq!(g.edge_count(), 3); // derives x2 + cooccurrence
        g.assert_invariants().unwrap();
    }

    #[test]
    fn derive_dedupes_within_call() {
        let (mut g, iid) = graph_with_interaction(1, 0);
        let out = derive(
            &mut g,
            iid,
            &agent(),
            &[
                ("user schema", ConceptType::Entity),
                ("user schema", ConceptType::Logic), // duplicate content — first wins
            ],
            &ParentOf::none(),
            10,
        )
        .unwrap();

        assert_eq!(out.created.len(), 1);
        assert!(out.matched.is_empty());
        assert_eq!(g.node_count(), 2); // interaction + one concept
        assert_eq!(g.edge_count(), 1); // single Derives
        assert_eq!(derives_of(&g, out.created[0]), vec![iid]);
        g.assert_invariants().unwrap();
    }

    #[test]
    fn derive_matches_existing_concept_from_new_interaction() {
        let (mut g, i1) = graph_with_interaction(1, 0);
        let i2 = interaction(2, Some(i1), 5);
        let i2id = i2.id;
        g.insert_interaction(i2).unwrap();
        // Pre-seed a concept via the Graph API (canonical_key computed the same
        // way derive's matcher does).
        let c = concept(1, i1, "user schema");
        let cid = c.id;
        g.insert_concept(c, i1).unwrap();

        let out = derive(
            &mut g,
            i2id,
            &agent(),
            &[("user schema", ConceptType::Entity)],
            &ParentOf::none(),
            10,
        )
        .unwrap();

        assert!(out.created.is_empty(), "matched concepts are NOT recreated");
        assert_eq!(out.matched, vec![cid]);
        assert_eq!(out.reinforced, 0);
        assert_eq!(g.node_count(), 3); // i1, i2, c — nothing new

        // New interaction -> exactly one new Derives edge (i2 -> c).
        let mut derives = derives_of(&g, cid);
        derives.sort_by_key(|id| id.0);
        assert_eq!(derives, {
            let mut v = vec![i1, i2id];
            v.sort_by_key(|id| id.0);
            v
        });
        let d = g.edge_between(i2id, cid, EdgeType::Derives).unwrap();
        assert_eq!(d.reinforcements, 1, "fresh edge, not reinforced");
        g.assert_invariants().unwrap();
    }

    #[test]
    fn derive_caps_cooccurrence_edges() {
        let (mut g, iid) = graph_with_interaction(1, 0);
        let out = derive(
            &mut g,
            iid,
            &agent(),
            &[
                // Single-letter labels, but not stopwords — the empty-key guard
                // rejects content that canonicalizes to an empty key ("a"/"an"
                // are stopwords).
                ("x", ConceptType::Entity),
                ("y", ConceptType::Entity),
                ("z", ConceptType::Entity),
                ("w", ConceptType::Entity),
            ],
            &ParentOf::none(),
            2, // cap: exactly 2 CoOccurrence edges for 4 concepts
        )
        .unwrap();

        assert_eq!(out.created.len(), 4);
        let [a, b, c, d] = [
            out.created[0],
            out.created[1],
            out.created[2],
            out.created[3],
        ];
        // Deterministic call-order pairs (0,1) and (0,2).
        assert!(g.edge_between(a, b, EdgeType::CoOccurrence).is_some());
        assert!(g.edge_between(a, c, EdgeType::CoOccurrence).is_some());
        assert!(g.edge_between(a, d, EdgeType::CoOccurrence).is_none());
        assert!(g.edge_between(b, c, EdgeType::CoOccurrence).is_none());
        assert!(g.edge_between(c, d, EdgeType::CoOccurrence).is_none());
        assert_eq!(out.reinforced, 0);
        g.assert_invariants().unwrap();
    }

    #[test]
    fn derive_creates_hierarchical_edges_and_parent_of_concepts() {
        let (mut g, i1) = graph_with_interaction(1, 0);
        let i2 = interaction(2, Some(i1), 5);
        let i2id = i2.id;
        g.insert_interaction(i2).unwrap();
        // "user schema" is a real concept (derived from i1); "api layer" is
        // brand-new and must be created by the parent_of resolution (as Entity).
        let pre = concept(1, i1, "user schema");
        let pre_id = pre.id;
        g.insert_concept(pre, i1).unwrap();

        let out = derive(
            &mut g,
            i2id,
            &agent(),
            &[],
            &ParentOf::from_pairs(&[("user schema", "api layer")]),
            10,
        )
        .unwrap();

        assert_eq!(out.created.len(), 1, "parent_of brand-new content created");
        assert_eq!(out.matched, vec![pre_id]);
        let api = out.created[0];
        match g.node(api).unwrap() {
            Node::Concept(c) => {
                assert_eq!(c.concept_type, ConceptType::Entity);
                assert_eq!(c.origin_interaction, i2id);
            }
            _ => panic!("concept"),
        }
        let h = g
            .edge_between(pre_id, api, EdgeType::Hierarchical)
            .expect("hierarchical");
        assert_eq!(h.weight, 0.5);
        assert_eq!(h.reinforcements, 1, "fresh hierarchical edge");
        // The parent_of-created concept also carries a Derives edge (§5.7).
        assert_eq!(derives_of(&g, api), vec![i2id]);
        // The matched parent gained one Derives edge from the new interaction.
        assert_eq!(derives_of(&g, pre_id).len(), 2);
        assert_eq!(out.reinforced, 0);
        g.assert_invariants().unwrap();
    }

    /// `MatchStrategy::Canonical` twin of hybrid's
    /// `parent_of_child_resolves_to_a_concept_declared_in_the_same_call`.
    ///
    /// The split is not strategy-specific: `canonicalize` is shared, so both
    /// paths created the declared `Observation` and then a second bare
    /// `Entity` for the same content. `reject_repeated_observation` already
    /// refuses the *cross-call* version of this identity loss; this is the
    /// same loss inside ONE call, arriving through `parent_of` rather than
    /// through `concepts`, where that guard does not reach.
    ///
    /// Asserting the node COUNT is the point — a Hierarchical-edge assertion
    /// passes on the duplicate.
    #[test]
    fn parent_of_child_resolves_to_a_concept_declared_in_the_same_call() {
        for concept_type in [ConceptType::Observation, ConceptType::Entity] {
            let (mut g, iid) = graph_with_interaction(1, 0);
            let pairs = [("document:src.md", "shared content")];
            derive(
                &mut g,
                iid,
                &AgentId::from("agent-a"),
                &[("shared content", concept_type)],
                &ParentOf::from_pairs(&pairs),
                10,
            )
            .unwrap();

            let mine: Vec<_> = g
                .concepts()
                .filter(|c| c.content == "shared content")
                .collect();
            assert_eq!(
                mine.len(),
                1,
                "{concept_type:?}: one content must be one node, got {:?}",
                mine.iter().map(|c| c.concept_type).collect::<Vec<_>>()
            );
            assert_eq!(
                mine[0].concept_type, concept_type,
                "the surviving node keeps its declared type"
            );
            let id = mine[0].id;
            let parent = g
                .concepts()
                .find(|c| c.content == "document:src.md")
                .expect("parent end created")
                .id;
            assert!(
                g.edge_between(parent, id, EdgeType::Hierarchical).is_some(),
                "{concept_type:?}: the Hierarchical edge lands on that same node"
            );
            assert!(
                g.edge_between(iid, id, EdgeType::Derives).is_some(),
                "{concept_type:?}: and it keeps its Derives edge"
            );
            g.assert_invariants().unwrap();
        }
    }

    #[test]
    fn derive_second_hierarchy_parent_is_refused() {
        // The hierarchy is a tree: a second Hierarchical
        // parent is refused (before #36 it also silently removed the child
        // from every parent's exclusive blast radius). It was guarded
        // client-side by `scripts/cloudops/_lambo.py::check_single_source`;
        // the engine now refuses it at the derive boundary, both within one
        // call and across calls.
        let (mut g, iid) = graph_with_interaction(1, 0);
        // First call parents "api layer" under "user schema". Succeeds.
        derive(
            &mut g,
            iid,
            &agent(),
            &[],
            &ParentOf::from_pairs(&[("user schema", "api layer")]),
            10,
        )
        .unwrap();

        // A later call parents the SAME child under a DIFFERENT parent → REFUSAL,
        // naming the parent that already claims the child.
        let err = derive(
            &mut g,
            iid,
            &agent(),
            &[],
            &ParentOf::from_pairs(&[("auth middleware", "api layer")]),
            10,
        )
        .unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("\"user schema\" (concept ") && msg.contains("\"auth middleware\""),
            "refusal must name the parent already claiming the child: {msg}"
        );
        assert!(
            msg.contains("second Hierarchical parent"),
            "refusal must say the child would get a second parent: {msg}"
        );
        // #294: an input refusal, which a replay settles `failed`.
        assert!(
            matches!(&err, LamboError::Store(e) if e.is_input_refusal()),
            "{err:?}"
        );

        // The child still has exactly ONE Hierarchical parent: nothing was
        // written.
        let api = g
            .concepts()
            .find(|c| c.canonical_key == "api layer")
            .map(|c| c.id)
            .expect("api layer exists");
        let hier = g
            .edges()
            .filter(|e| e.edge_type == EdgeType::Hierarchical && e.target == api)
            .count();
        assert_eq!(hier, 1, "only one Hierarchical parent for the child");

        // In-batch: the same child declared under two parents in ONE call is
        // also refused.
        let (mut g2, iid2) = graph_with_interaction(1, 0);
        let err2 = derive(
            &mut g2,
            iid2,
            &agent(),
            &[],
            &ParentOf::from_pairs(&[
                ("user schema", "email column"),
                ("auth middleware", "email column"),
            ]),
            10,
        )
        .unwrap_err();
        assert!(
            err2.to_string().contains("second Hierarchical parent"),
            "in-batch second parent must refuse: {err2}"
        );
        assert!(
            matches!(&err2, LamboError::Store(e) if e.is_input_refusal()),
            "{err2:?}"
        );
        g.assert_invariants().unwrap();
    }

    #[test]
    fn derive_rederive_reinforces_edges() {
        let (mut g, iid) = graph_with_interaction(1, 0);
        let first = derive(
            &mut g,
            iid,
            &agent(),
            &[
                ("user schema", ConceptType::Entity),
                ("auth middleware", ConceptType::Logic),
            ],
            &ParentOf::none(),
            10,
        )
        .unwrap();
        let second = derive(
            &mut g,
            iid,
            &agent(),
            &[
                ("user schema", ConceptType::Entity),
                ("auth middleware", ConceptType::Logic),
            ],
            &ParentOf::none(),
            10,
        )
        .unwrap();

        // No duplicate nodes: same ids across calls.
        assert_eq!(second.created, Vec::<NodeId>::new());
        assert_eq!(second.matched, first.created);
        // 2 Derives duplicates + 1 CoOccurrence duplicate.
        assert_eq!(second.reinforced, 3);
        assert_eq!(g.node_count(), 3); // interaction + 2 concepts, unchanged

        let co = g
            .edge_between(first.created[0], first.created[1], EdgeType::CoOccurrence)
            .unwrap();
        assert_eq!(co.reinforcements, 2);
        assert_eq!(co.weight, 0.5 + 1.0);
        for &cid in &first.created {
            let d = g.edge_between(iid, cid, EdgeType::Derives).unwrap();
            assert_eq!(d.reinforcements, 2);
            assert_eq!(d.weight, 0.9 + 1.0);
        }
        g.assert_invariants().unwrap();
    }

    #[test]
    fn derive_parent_of_rederive_reinforces_hierarchical() {
        let (mut g, iid) = graph_with_interaction(1, 0);
        let pairs = ParentOf::from_pairs(&[("user schema", "api layer")]);
        let first = derive(&mut g, iid, &agent(), &[], &pairs, 10).unwrap();
        let second = derive(&mut g, iid, &agent(), &[], &pairs, 10).unwrap();

        assert_eq!(first.reinforced, 0);
        // 2 Derives duplicates (both ends) + 1 Hierarchical duplicate.
        assert_eq!(second.reinforced, 3);
        let (p, c) = (first.created[0], first.created[1]);
        let h = g.edge_between(p, c, EdgeType::Hierarchical).unwrap();
        assert_eq!(h.reinforcements, 2);
        assert_eq!(h.weight, 0.5 + 1.0);
        g.assert_invariants().unwrap();
    }

    #[test]
    fn reject_second_hierarchical_parent_same_parent_reinforces() {
        // Pin the cross-call SAME-parent reinforce branch of
        // `reject_second_hierarchical_parent` in isolation. A child whose
        // existing Hierarchical parent IS the one being re-declared must
        // return Ok (reinforce), not refuse — this is what lets re-deriving an
        // identical containment reinforce instead of error. (The cross-call
        // refusal for a DIFFERENT parent is covered by
        // `derive_second_hierarchy_parent_is_refused`.)
        let (mut g, iid) = graph_with_interaction(1, 0);
        let parent = concept(1, iid, "user schema");
        let parent_id = parent.id;
        let parent_key = parent.canonical_key.clone();
        let child = concept(2, iid, "api layer");
        let child_id = child.id;
        let child_key = child.canonical_key.clone();
        g.insert_concept(parent, iid).unwrap();
        g.insert_concept(child, iid).unwrap();
        g.upsert_edge(Edge {
            event_time: None,
            id: NodeId(Uuid::from_u64_pair(3, 1)),
            session_id: sid(),
            source: parent_id,
            target: child_id,
            edge_type: EdgeType::Hierarchical,
            weight: 0.5,
            reinforcements: 1,
            created_at: ts(0),
            last_reinforced: ts(0),
        })
        .unwrap();

        // Re-declaring the SAME parent (by its node, which is what the
        // cross-call edge filter compares) must not refuse.
        let planned = |id: NodeId, key: &str| PlannedEnd {
            end: End::Node(id),
            key: key.to_string(),
            named: false,
        };
        let (child_end, parent_end) = (
            planned(child_id, &child_key),
            planned(parent_id, &parent_key),
        );
        let mut pending = HashMap::new();
        let res = reject_second_hierarchical_parent(
            "api layer",
            &child_end,
            ("user schema", &parent_end),
            &g,
            &mut pending,
        );
        assert!(
            res.is_ok(),
            "re-deriving the same Hierarchical parent must not refuse: {res:?}"
        );
        assert_eq!(
            pending.get(&child_end.end),
            Some(&("user schema", &parent_end)),
            "the (child, parent) still tracks the containment"
        );
    }

    #[test]
    fn derive_missing_interaction_returns_not_found() {
        let mut g = Graph::new(sid());
        let missing = NodeId(Uuid::from_u64_pair(9, 9));
        let err = derive(
            &mut g,
            missing,
            &agent(),
            &[("x", ConceptType::Entity)],
            &ParentOf::none(),
            10,
        )
        .unwrap_err();
        assert!(
            matches!(&err, LamboError::Store(StoreError::NotFound(_))),
            "{err}"
        );
        // Nothing was written.
        assert_eq!(g.log_len(), 0);
        assert_eq!(g.node_count(), 0);
        g.assert_invariants().unwrap();
    }

    #[test]
    fn derive_non_interaction_node_returns_not_found() {
        let (mut g, iid) = graph_with_interaction(1, 0);
        let c = concept(1, iid, "user schema");
        let cid = c.id;
        g.insert_concept(c, iid).unwrap();
        let err = derive(
            &mut g,
            cid,
            &agent(),
            &[("x", ConceptType::Entity)],
            &ParentOf::none(),
            10,
        )
        .unwrap_err();
        assert!(
            matches!(&err, LamboError::Store(StoreError::NotFound(_))),
            "{err}"
        );
        // Only the seed writes remain: interaction (1) + concept (2: node + Derives).
        assert_eq!(g.log_len(), 3);
        g.assert_invariants().unwrap();
    }

    #[test]
    fn derive_reflexive_parent_of_is_rejected() {
        let (mut g, iid) = graph_with_interaction(1, 0);
        let err = derive(
            &mut g,
            iid,
            &agent(),
            &[],
            &ParentOf::from_pairs(&[("user schema", "user schema")]),
            10,
        )
        .unwrap_err();
        assert!(
            matches!(&err, LamboError::Store(StoreError::Invariant(_))),
            "{err}"
        );
        // No concepts were created by the rejected call.
        assert_eq!(g.node_count(), 1);
        assert_eq!(g.edge_count(), 0);
        g.assert_invariants().unwrap();
    }

    #[test]
    fn derive_collapses_contents_sharing_a_canonical_key() {
        let (mut g, iid) = graph_with_interaction(1, 0);
        // "user schema" and "schema user" canonicalize to the same key
        // ("schema user"): one node is created, the second content matches it,
        // and no CoOccurrence self-loop is written for the collision.
        let out = derive(
            &mut g,
            iid,
            &agent(),
            &[
                ("user schema", ConceptType::Entity),
                ("schema user", ConceptType::Entity),
                ("auth middleware", ConceptType::Logic),
            ],
            &ParentOf::none(),
            10,
        )
        .unwrap();

        assert_eq!(out.created.len(), 2); // "user schema" + "auth middleware"
        assert_eq!(out.matched.len(), 1); // "schema user" -> the first node
        assert_eq!(out.matched[0], out.created[0]);
        assert_eq!(g.node_count(), 3); // interaction + 2 concepts
        assert!(
            g.edge_between(out.created[0], out.created[0], EdgeType::CoOccurrence)
                .is_none(),
            "no self-loop from a key collision"
        );
        assert!(g
            .edge_between(out.created[0], out.created[1], EdgeType::CoOccurrence)
            .is_some());
        g.assert_invariants().unwrap();
    }

    #[test]
    fn derive_key_collision_on_preexisting_concept_does_not_self_reinforce() {
        // Regression: two distinct contents in ONE call that canonicalize
        // to the same PRE-EXISTING concept ("user schema" and "schema user"
        // both canonicalize to "schema user") must both resolve to that node,
        // but only the first may write. The second must not re-enter the write
        // path and bump the just-created Derives edge — one call never
        // self-reinforces.
        let (mut g, i1) = graph_with_interaction(1, 0);
        let i2 = interaction(2, Some(i1), 5);
        let i2id = i2.id;
        g.insert_interaction(i2).unwrap();
        // Pre-seed the concept (canonical key "schema user") derived from i1.
        let c = concept(1, i1, "user schema");
        let cid = c.id;
        g.insert_concept(c, i1).unwrap();

        let out = derive(
            &mut g,
            i2id,
            &agent(),
            &[
                ("user schema", ConceptType::Entity),
                ("schema user", ConceptType::Entity),
            ],
            &ParentOf::none(),
            10,
        )
        .unwrap();

        assert!(
            out.created.is_empty(),
            "both contents matched the pre-existing node"
        );
        // Every content that resolved Matched is recorded: one entry per
        // colliding content, both resolving to the same node.
        assert_eq!(out.matched, vec![cid, cid]);
        assert_eq!(
            out.reinforced, 0,
            "a collision within one call must not self-reinforce"
        );

        // Exactly ONE Derives edge from the new interaction, written fresh
        // (weight 0.9, reinforcements 1) — not bumped to 1.9 by the collision.
        let mut derives = derives_of(&g, cid);
        derives.sort_by_key(|id| id.0);
        assert_eq!(derives, {
            let mut v = vec![i1, i2id];
            v.sort_by_key(|id| id.0);
            v
        });
        let d = g.edge_between(i2id, cid, EdgeType::Derives).unwrap();
        assert_eq!(
            d.reinforcements, 1,
            "single write, never reinforced within the call"
        );
        assert_eq!(d.weight, 0.9);
        assert_eq!(g.node_count(), 3); // i1, i2, c — nothing created
        assert_eq!(g.edge_count(), 3); // Temporal (i2->i1) + seed Derives (i1->c) + derive Derives (i2->c)
        g.assert_invariants().unwrap();
    }

    #[test]
    fn derive_parent_of_colliding_pairs_write_one_hierarchical_edge() {
        // Regression: two parent_of pairs whose ends canonicalize to the
        // SAME resolved node pair ("user schema" and "schema user" both
        // resolve to the pre-existing concept, child "api layer" is shared)
        // must write exactly ONE Hierarchical edge — the second pair must not
        // reinforce the fresh edge (0.5 -> 1.5) — and the shared parent must
        // not be double-written (the within-call guard covers parent_of
        // resolution too).
        let (mut g, i1) = graph_with_interaction(1, 0);
        let i2 = interaction(2, Some(i1), 5);
        let i2id = i2.id;
        g.insert_interaction(i2).unwrap();
        let pre = concept(1, i1, "user schema"); // canonical key "schema user"
        let pre_id = pre.id;
        g.insert_concept(pre, i1).unwrap();

        let out = derive(
            &mut g,
            i2id,
            &agent(),
            &[],
            &ParentOf::from_pairs(&[("user schema", "api layer"), ("schema user", "api layer")]),
            10,
        )
        .unwrap();

        assert_eq!(out.created.len(), 1, "api layer created exactly once");
        let api = out.created[0];
        // Parent matched by both pairs; child matched again by the second
        // pair's re-resolution (a write no-op thanks to the within-call guard).
        assert_eq!(out.matched, vec![pre_id, pre_id, api]);
        assert_eq!(out.reinforced, 0, "no within-call reinforcement anywhere");

        // Exactly ONE Hierarchical edge, fresh (weight 0.5, reinforcements 1).
        let h = g
            .edge_between(pre_id, api, EdgeType::Hierarchical)
            .expect("hierarchical");
        assert_eq!(
            h.reinforcements, 1,
            "single write, never bumped within the call"
        );
        assert_eq!(h.weight, 0.5);
        // The shared parent gained exactly one Derives edge — no double write.
        let mut derives = derives_of(&g, pre_id);
        derives.sort_by_key(|id| id.0);
        assert_eq!(derives, {
            let mut v = vec![i1, i2id];
            v.sort_by_key(|id| id.0);
            v
        });
        let d = g.edge_between(i2id, pre_id, EdgeType::Derives).unwrap();
        assert_eq!(d.reinforcements, 1);
        assert_eq!(d.weight, 0.9);
        assert_eq!(derives_of(&g, api), vec![i2id]);
        assert_eq!(g.node_count(), 4); // i1, i2, pre, api
        assert_eq!(g.edge_count(), 5); // Temporal (i2->i1) + seed Derives + derive Derives x2 + Hierarchical
        g.assert_invariants().unwrap();
    }

    #[test]
    fn derive_empty_call_is_noop() {
        let (mut g, iid) = graph_with_interaction(1, 0);
        let out = derive(&mut g, iid, &agent(), &[], &ParentOf::none(), 10).unwrap();
        assert_eq!(out, DeriveOutcome::default());
        assert_eq!(g.log_len(), 1); // the interaction seed only
        g.assert_invariants().unwrap();
    }

    #[test]
    fn derive_repeated_observation_refuses_identity_split() {
        // Observations never match a canonical key (the step-5
        // matcher filters them out), so re-deriving the same Observation
        // content used to create a brand-new node every time: silent identity
        // loss. The FIRST derive stays legitimate (a fresh context-overflow
        // record, what demote writes), but a re-derive whose canonical key
        // already exists as an Observation must REFUSE, before any write.
        // Two anti-false-refusal limits hold: a first Observation
        // derive is unguarded, and an Observation-over-non-Observation (e.g.
        // over an Entity) is permitted — asserted below.
        let (mut g, iid) = graph_with_interaction(1, 0);
        let first = derive(
            &mut g,
            iid,
            &agent(),
            &[("Drift note", ConceptType::Observation)],
            &ParentOf::none(),
            10,
        )
        .unwrap();
        assert_eq!(first.created.len(), 1, "first Observation derives normally");
        let obs_id = first.created[0];
        assert_eq!(
            concept_of(&g, obs_id).concept_type,
            ConceptType::Observation
        );

        // Re-referencing the same content as Observation → refusal, not a node.
        let err = derive(
            &mut g,
            iid,
            &agent(),
            &[("Drift note", ConceptType::Observation)],
            &ParentOf::none(),
            10,
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("opts out of identity"),
            "refusal must explain the Observation identity opt-out: {err}"
        );
        // #294: an input refusal, which a replay settles `failed`.
        assert!(
            matches!(&err, LamboError::Store(e) if e.is_input_refusal()),
            "{err:?}"
        );

        // The graph still holds exactly ONE Observation — no silent split.
        let obs_count = g
            .concepts()
            .filter(|c| c.concept_type == ConceptType::Observation)
            .count();
        assert_eq!(obs_count, 1, "no duplicate Observation node was written");

        // A non-Observation derive of a fresh key is unaffected.
        let entity = derive(
            &mut g,
            iid,
            &agent(),
            &[("UserSchema", ConceptType::Entity)],
            &ParentOf::none(),
            10,
        )
        .unwrap();
        assert_eq!(entity.created.len(), 1, "Entity derive unaffected");
        // A FRESH Observation whose key matches an existing
        // non-Observation (the Entity above, canonical key "schema user") still
        // derives Ok BY DESIGN: it is "a note about an existing concept", not a
        // second identity record. Only a second same-key Observation is refused
        // (asserted above). It reuses the Entity rather than creating a second
        // same-key node.
        derive(
            &mut g,
            iid,
            &agent(),
            &[("UserSchema", ConceptType::Observation)],
            &ParentOf::none(),
            10,
        )
        .expect("Observation-over-Entity must derive Ok, never refuse");
        assert_eq!(
            g.concepts()
                .filter(|c| c.canonical_key == "schema user")
                .count(),
            1,
            "Observation-over-Entity reuses the concept; no second same-key node"
        );
        g.assert_invariants().unwrap();
    }

    #[test]
    fn derive_after_demote_creates_new_concept_not_observation_match() {
        // Regression: demote creates an Observation keyed "schema user";
        // a later derive of an Entity with that key must create a NEW concept
        // (Unmatched) — Observations skip the step-5 matcher per spec §7 and
        // must never capture agent-declared content.
        let (mut g, iid) = graph_with_interaction(1, 0);
        let obs = demote(&mut g, iid, &agent(), "user schema", "chunk-1").unwrap();
        assert_eq!(obs.len(), 1);
        assert_eq!(
            concept_of(&g, obs[0]).canonical_key,
            "schema user",
            "the Observation carries the same key derive will produce"
        );

        let out = derive(
            &mut g,
            iid,
            &agent(),
            &[("UserSchema", ConceptType::Entity)],
            &ParentOf::none(),
            10,
        )
        .unwrap();
        assert_eq!(
            out.created.len(),
            1,
            "derive must create a NEW concept, not match the Observation"
        );
        assert!(out.matched.is_empty());
        let entity = concept_of(&g, out.created[0]);
        assert_eq!(entity.concept_type, ConceptType::Entity);
        assert_ne!(entity.id, obs[0]);
        // Observation + Entity coexist under one canonical key (partial UNIQUE
        // errata — non-Observations stay unique).
        assert_eq!(g.node_count(), 3); // interaction + observation + entity
        g.assert_invariants().unwrap();
    }

    #[test]
    fn derive_with_duplicate_observation_keys_is_deterministic() {
        // Duplicate Observation keys are legal (partial-UNIQUE errata);
        // the matcher must skip ALL of them deterministically — the outcome
        // must never depend on HashMap iteration order.
        for _ in 0..5 {
            let (mut g, iid) = graph_with_interaction(1, 0);
            // Two Observations sharing the key "schema user" (different chunks).
            demote(&mut g, iid, &agent(), "user schema", "chunk-1").unwrap();
            demote(&mut g, iid, &agent(), "user schema", "chunk-2").unwrap();
            let out = derive(
                &mut g,
                iid,
                &agent(),
                &[("UserSchema", ConceptType::Entity)],
                &ParentOf::none(),
                10,
            )
            .unwrap();
            assert_eq!(out.created.len(), 1, "always creates, never matches");
            assert!(out.matched.is_empty());
            assert_eq!(g.node_count(), 4); // interaction + 2 observations + entity
            g.assert_invariants().unwrap();
        }
    }

    #[test]
    fn demote_may_duplicate_observation_key_but_derive_still_refuses() {
        // Reconcile the demote/derive asymmetry at the seam. The
        // store/model permits duplicate-key Observations (partial-UNIQUE
        // errata), and `demote` creates per-sentence overflow records that can
        // repeat a key — so a demote producing the SAME Observation key as one
        // already written does NOT trip the derive refusal (demote never goes
        // through derive's pre-pass). The guard in `reject_repeated_observation`
        // is derive-only (caller-declared identity): re-deriving that same key
        // AS an Observation still refuses.
        let (mut g, iid) = graph_with_interaction(1, 0);
        demote(&mut g, iid, &agent(), "user schema", "chunk-1").unwrap();
        demote(&mut g, iid, &agent(), "user schema", "chunk-2").unwrap();
        assert_eq!(
            g.concepts()
                .filter(|c| c.concept_type == ConceptType::Observation)
                .count(),
            2,
            "demote may legally write two same-key Observations"
        );

        // ... but deriving that same key as an Observation IS refused: the
        // guard is derive-only, so the asymmetry is deliberate.
        let err = derive(
            &mut g,
            iid,
            &agent(),
            &[("UserSchema", ConceptType::Observation)],
            &ParentOf::none(),
            10,
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("opts out of identity"),
            "derive refuses a second same-key Observation even when a demote wrote the first: {err}"
        );
        // The two demote Observations are untouched — the graph is unchanged.
        assert_eq!(
            g.concepts()
                .filter(|c| c.concept_type == ConceptType::Observation)
                .count(),
            2,
            "the refusal wrote nothing"
        );
        g.assert_invariants().unwrap();
    }

    #[test]
    fn derive_swapped_order_reinforces_single_cooccurrence_edge() {
        // Regression: derive([x,y]) then derive([y,x]) must reinforce
        // the existing CoOccurrence edge (one 1.5-weight edge), not create a
        // reverse duplicate (derive's exit criterion; density double-count).
        let (mut g, iid) = graph_with_interaction(1, 0);
        let first = derive(
            &mut g,
            iid,
            &agent(),
            &[("x", ConceptType::Entity), ("y", ConceptType::Entity)],
            &ParentOf::none(),
            10,
        )
        .unwrap();
        let second = derive(
            &mut g,
            iid,
            &agent(),
            &[("y", ConceptType::Entity), ("x", ConceptType::Entity)],
            &ParentOf::none(),
            10,
        )
        .unwrap();

        // Exactly ONE CoOccurrence edge, reinforced to 0.5 + 1.0.
        assert_eq!(g.edge_count(), 3); // derives x2 + cooccurrence
        let co = g
            .edge_between(first.created[0], first.created[1], EdgeType::CoOccurrence)
            .expect("the original-direction edge");
        assert_eq!(co.reinforcements, 2);
        assert_eq!(co.weight, 1.5);
        assert!(
            g.edge_between(first.created[1], first.created[0], EdgeType::CoOccurrence)
                .is_none(),
            "no reverse duplicate"
        );
        // Both calls counted the CoOccurrence duplicate reinforcement.
        assert_eq!(second.reinforced, 3); // 2 Derives + 1 CoOccurrence
        g.assert_invariants().unwrap();
    }

    #[test]
    fn derive_rejects_empty_and_stopword_only_content() {
        // Empty/whitespace-only/stopword-only content would collapse
        // onto one key-"" concept — rejected at the entry point, before any
        // write.
        let (mut g, iid) = graph_with_interaction(1, 0);
        for bad in ["", "   ", "the and of", "-_"] {
            let err = derive(
                &mut g,
                iid,
                &agent(),
                &[(bad, ConceptType::Entity)],
                &ParentOf::none(),
                10,
            )
            .unwrap_err();
            assert!(
                matches!(&err, LamboError::Store(StoreError::Invariant(_))),
                "{bad:?}: {err}"
            );
            assert!(err.to_string().contains("empty key"), "{bad:?}: {err}");
        }
        // parent_of ends are guarded too.
        let err = derive(
            &mut g,
            iid,
            &agent(),
            &[],
            &ParentOf::from_pairs(&[("user schema", "the and of")]),
            10,
        )
        .unwrap_err();
        assert!(matches!(&err, LamboError::Store(StoreError::Invariant(_))));
        // Nothing was written by any rejected call.
        assert_eq!(g.node_count(), 1);
        assert_eq!(g.log_len(), 1);
        g.assert_invariants().unwrap();
    }

    #[test]
    fn derive_mutation_log_is_well_ordered() {
        // One accumulated batch: interaction seed + a full derive (fresh
        // concepts + parent_of-created content). Every UpsertEdge's endpoints
        // must have been UpsertNode'd earlier in the same batch, and no
        // deletion may precede them.
        let (mut g, iid) = graph_with_interaction(1, 0);
        derive(
            &mut g,
            iid,
            &agent(),
            &[
                ("user schema", ConceptType::Entity),
                ("auth middleware", ConceptType::Logic),
            ],
            &ParentOf::from_pairs(&[("user schema", "api layer")]),
            10,
        )
        .unwrap();

        let batch = g.drain_log();
        let mut seen_nodes: std::collections::HashSet<NodeId> = std::collections::HashSet::new();
        let mut edge_upserts = 0usize;
        for m in &batch.mutations {
            match m {
                Mutation::UpsertNode { node } => {
                    seen_nodes.insert(node.id());
                }
                Mutation::UpsertEdge { edge } => {
                    edge_upserts += 1;
                    assert!(seen_nodes.contains(&edge.source), "{m:?}");
                    assert!(seen_nodes.contains(&edge.target), "{m:?}");
                }
                Mutation::SetRootGoal { .. }
                | Mutation::SetEmbedding { .. }
                | Mutation::PutWriteIntent { .. }
                | Mutation::ConsumeWriteIntent { .. } => {}
                Mutation::DeleteNode { .. } | Mutation::DeleteEdge { .. } => {
                    panic!("derive must not delete: {m:?}");
                }
                Mutation::RecordAccess { .. } => {
                    panic!("derive must not record a read access: {m:?}");
                }
                Mutation::CanonizationTransition { .. }
                | Mutation::SetConceptName { .. }
                | Mutation::RetireAlias { .. } => {}
            }
        }
        // interaction + 3 concepts node-upserted; edges: 3 Derives + 1
        // CoOccurrence + 1 Hierarchical.
        assert_eq!(seen_nodes.len(), 4);
        assert_eq!(edge_upserts, 5);
        assert!(g.drain_log().is_empty());
        g.assert_invariants().unwrap();
    }
}

//! `record_action()` (T2.4) — spec §7 write-path entry point.
//!
//! Records one agent action as a `Resource` concept plus its structural edges:
//! `Causal` to each produce/modify, `Dependency` to each dependency. Implicit
//! concept creation runs the full canonicalization pipeline (T2.2) — every
//! content string resolves through [`canonicalize`], so a repeated phrase is
//! one concept, never a duplicate. The graph is never left half-written:
//! resolution, planning, and the cycle check all run read-only, and mutation
//! happens only after every check passes (validate-then-mutate).
//!
//! ## Edge direction (pinned by the fixture convention)
//!
//! `Dependency` edges point from the *dependent* to the *dependency*
//! (`fixtures/session-rest-api.json`: `"create user" -> "user schema"`); the
//! action node is the dependent, its `depends_on` are the dependencies. By the
//! same rule the action node **causes** its produces/modifies, so every edge
//! this module creates has the action node as its source.
//!
//! ## Cycle rejection (spec §5.7 — "enforced at write time by BFS")
//!
//! Adding a `Causal`/`Dependency` edge that would close a cycle is rejected
//! with `LamboError::Store(StoreError::Invariant)` **before anything is
//! written**. The check is a BFS over `Causal`/`Dependency` out-neighbors of
//! the graph plus the call's planned edges: for every planned edge `a -> b`,
//! if `b` can reach `a` (through existing or planned edges), the write would
//! close a cycle. [`Graph::upsert_edge`] deliberately stores what it is given
//! (T2.1); this module is the spec-mandated write-time gate.
//!
//! ## Determinism
//!
//! The pinned signature has no clock, so created concepts and edges are
//! timestamped with the **interaction's** `created_at` (the action is part of
//! that interaction). No `Timestamp::now()` — tests stay deterministic and snapshot
//! round-trips are stable.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::graph::canonical::{canonicalize, ordered_stems, CanonicalizeResult};
use crate::graph::resource::{
    canonicalize_action, canonicalize_resource, infer_identity, scoped_resource_key, Inferred,
};
use crate::graph::stored_key::StoredKey;
use crate::graph::Graph;
use crate::surface::resolve::{
    is_hyphenated_id, is_short_id_shaped, parse_full_id, short_id_matches,
};
use crate::types::{
    AgentId, CanonizationStatus, Concept, ConceptType, Edge, EdgeType, LamboError, Node, NodeId,
    ReferenceField, ReferenceRefusalKind, StoreError,
};

/// Initial weight of `Causal` edges created by [`record_action`] — the
/// module-owned structural default (0.5, same initial value as the other
/// module-created structural edges; the Graph-owned `Derives`/`Temporal`
/// defaults are 0.9/1.0, T2.1). Fixture `Dependency` weights are
/// story-specific hand-set values (`scripts/gen-fixtures.py`), not a
/// convention this module mirrors.
const CAUSAL_WEIGHT: f64 = 0.5;

/// Initial weight of `Dependency` edges created by [`record_action`] — see
/// [`CAUSAL_WEIGHT`].
const DEPENDENCY_WEIGHT: f64 = 0.5;

/// One agent action to record (pinned T2.4 contract, spec §6.1).
///
/// `event_time` is D's optional about-time: the instant the action was
/// originally made, supplied by an ingester replaying history. `None` — the
/// live default — keeps every timestamp flush-domain. The interaction this
/// call opens carries the value, and every edge the call creates inherits the
/// interaction's resolved about-time at creation; see
/// `crate::canon::event_time` for the design decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Action<'a> {
    /// Caller-asserted repository identity for path-like Resources.
    pub repo_scope: Option<&'a str>,
    /// The action itself — becomes a `Resource` concept.
    pub action: &'a str,
    /// Resources this action creates; `Causal` edges from the action node.
    pub produces: &'a [&'a str],
    /// Resources this action mutates; `Causal` edges from the action node.
    pub modifies: &'a [&'a str],
    /// Things this action depends on; `Dependency` edges from the action node.
    pub depends_on: &'a [&'a str],
    /// When the action was originally made, when the caller knows it
    /// (`None` = live fact; the fallback rule is then the interaction's own
    /// flush stamp). The MCP `lambo_record_action` wire surface accepts the
    /// same optional RFC3339 about-time.
    pub event_time: Option<crate::time::Timestamp>,
}

/// Result of a successful [`record_action`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionOutcome {
    /// The `Resource` concept for the action (existing or newly created).
    pub action_node: NodeId,
    /// Concepts newly created by this call (implicit creation), in encounter
    /// order (action, produces, modifies, depends_on), deduplicated by
    /// canonical key. Matched contents are reused, never listed here.
    pub created: Vec<NodeId>,
    /// Number of edges newly inserted by this call — the deduplicated planned
    /// edges whose natural key did not already exist. Re-recorded edges
    /// reinforce instead (see [`Graph::upsert_edge`]) and are not counted.
    pub edges: usize,
    /// How many of `created` were written **with** a vector. Always `0` from
    /// the keyword-only [`record_action`]; from
    /// [`record_action_with_embeddings`] it is `created.len()` unless a content
    /// string was missing from the map. Reported rather than inferred so a
    /// caller can tell "embedded nothing because it created nothing" from
    /// "created concepts and left them unembedded", which is the exact
    /// distinction whose absence hid this defect for two weeks.
    pub embedded: usize,
}

/// Record an agent action (spec §7).
///
/// # Flow
///
/// 1. `interaction` must name an existing `Interaction` node — else
///    `StoreError::NotFound`.
/// 2. Resolve every content string through [`canonicalize`] (read-only): the
///    action string, each produce/modify -> `Resource`, each dependency ->
///    `Entity`. Unmatched strings become *planned* concepts — `NodeId`s are
///    allocated during planning, but nothing is written yet.
/// 3. Plan edges, source = the action node: `Causal` to each produce/modify,
///    `Dependency` to each dependency. Deduplicated by natural key.
/// 4. Cycle check — BFS over `Causal`/`Dependency` out-neighbors (graph ∪
///    planned edges): if any planned edge `a -> b` has `b` reaching `a`, the
///    write would close a cycle -> `Invariant` error, graph untouched.
/// 5. Mutate: `insert_concept` for each planned concept (`origin_interaction`
///    = `interaction` — this also creates the structural `Derives` edge), then
///    `upsert_edge` for each planned edge.
///
/// Validate-then-mutate is the contract: every failure path leaves the graph
/// byte-identical — `snapshot()` unchanged, no log entries appended, `epoch`
/// and `log_len` untouched.
///
/// Concepts created here carry **no vector**: this is the keyword-only entry
/// point. Callers that hold an embedder use
/// [`record_action_with_embeddings`] instead — see its doc for why the
/// distinction is not cosmetic.
pub fn record_action(
    graph: &mut Graph,
    interaction: NodeId,
    agent: &AgentId,
    action: &Action,
) -> Result<ActionOutcome, LamboError> {
    record_action_with_embeddings(graph, interaction, agent, action, &ActionEmbeddings::new())
}

/// Vectors for the content strings a [`record_action`] call may create, keyed
/// by the **exact** content string the caller passed (never the canonical
/// key): the planned concept stores that string verbatim, and matching on it
/// keeps this map independent of how canonicalization folds case or spacing.
///
/// A content string absent from the map creates a concept with `embedding:
/// None`, which is the pre-2026-09-01 behaviour for every action.
pub type ActionEmbeddings = HashMap<String, Vec<f32>>;

/// The distinct content strings [`embed_action_contents`] embeds, in order:
/// the action, then `produces`, `modifies` and `depends_on`.
fn action_embed_texts<'a>(action: &Action<'a>) -> Vec<&'a str> {
    let mut seen: HashSet<&str> = HashSet::new();
    std::iter::once(action.action)
        .chain(action.produces.iter().copied())
        .chain(action.modifies.iter().copied())
        .chain(action.depends_on.iter().copied())
        .filter(|content| seen.insert(content))
        .collect()
}

/// Embed every distinct content string an [`Action`] may turn into a concept:
/// the action itself, and each `produces` / `modifies` / `depends_on` entry.
///
/// Runs **outside** the graph write lock, like `hybrid::derive`'s embed phase,
/// because these are real model calls. Distinct strings only, so an action
/// that lists the same path under both `produces` and `depends_on` costs one
/// embed, not two.
///
/// An embedder failure fails the call and no vector is returned for anything
/// (J3-R3-1's rule, applied here for the same reason it was applied to
/// `derive`: a per-input embedder surprise that silently degrades to
/// `embedding: NULL` is invisible in the write's own ack, and invisibility is
/// what let the dogfood store reach 555 unembedded concepts unnoticed).
///
/// Note the asymmetry with the content strings the graph will actually keep:
/// this embeds every candidate, including ones that turn out to match an
/// existing concept and are therefore never written. Embedding before
/// canonicalization is what keeps the model call off the write lock; the
/// wasted vectors are discarded by
/// [`record_action_with_embeddings`], which reads the map only for concepts it
/// creates.
pub async fn embed_action_contents(
    embedder: &dyn crate::embed::Embedder,
    action: &Action<'_>,
) -> Result<ActionEmbeddings, LamboError> {
    // One deadline for the whole call, not per string, matching
    // `hybrid::derive`: an action listing twenty resources must not be able to
    // hold the write path for twenty times the budget.
    let io_deadline = tokio::time::Instant::now() + crate::graph::hybrid::HYBRID_IO_TIMEOUT;
    let texts = action_embed_texts(action);
    // #125: every string in batched rounds when the embedder batches; a
    // string the rounds did not embed is embedded alone below, so a failure
    // is still that string's own, with its own class.
    let mut out: ActionEmbeddings =
        crate::graph::hybrid::embed_gathered(embedder, &texts, io_deadline)
            .await
            .into_iter()
            .collect();
    for content in texts {
        if out.contains_key(content) {
            continue;
        }
        // The transient/permanent split is the same one `hybrid::derive` makes
        // and for the same downstream reason: the durable-intent replay's
        // consume-or-keep decision turns on whether anything was learned about
        // this input. A timeout learned nothing, so it is `EmbedUnavailable`.
        // Review H2: an embed is not started once the budget is spent.
        let embedded = if tokio::time::Instant::now() >= io_deadline {
            Err(())
        } else {
            tokio::time::timeout_at(io_deadline, embedder.embed(content))
                .await
                .map_err(|_| ())
        };
        match embedded {
            Err(()) => {
                return Err(LamboError::EmbedUnavailable(format!(
                    "record_action embed timed out after {:?}; nothing was written — the write \
                     is refused rather than applied without its vectors (a concept stored with \
                     no embedding is unfindable by semantic recall)",
                    crate::graph::hybrid::HYBRID_IO_TIMEOUT
                )))
            }
            Ok(Err(e)) if e.is_transient() => {
                return Err(LamboError::EmbedUnavailable(format!(
                    "the embedder could not be reached ({e}); nothing was written — the write \
                     is refused rather than applied without its vectors (a concept stored with \
                     no embedding is unfindable by semantic recall)"
                )))
            }
            Ok(Err(e)) => {
                return Err(LamboError::Embed(format!(
                    "the embedder refused this content ({e}); nothing was written — the write \
                     is refused rather than applied without its vectors (a concept stored with \
                     no embedding is unfindable by semantic recall)"
                )))
            }
            Ok(Ok(vector)) => {
                out.insert(content.to_string(), vector);
            }
        }
    }
    Ok(out)
}

/// [`record_action`] with vectors for the concepts it creates.
///
/// Why this exists (found dogfooding 2026-09-01): `record_action` had no
/// embedder hop of its own, so every concept it created stored
/// `embedding: NULL` while `derive`'s concepts were embedded. On the dogfood
/// session that was 555 of 946 concepts, all of them `Resource` and `Entity`,
/// reachable only by keyword match and graph traversal and never by vector
/// similarity. The effect is an inversion: everything an agent *concluded* was
/// semantically searchable, everything it *did* was not.
///
/// Only concepts this call actually creates take a vector. A content string
/// that canonicalizes onto an existing concept is left exactly as it is — its
/// vector, present or absent, belongs to the write that created it.
///
/// The caller owns the embedder hop because embedding is I/O and this function
/// runs under the graph write lock. It also owns the contract: stamp it
/// ([`Graph::stamp_embedding`]) before calling, exactly as `hybrid::derive`
/// does, or a vector lands in a session with no declared space.
pub fn record_action_with_embeddings(
    graph: &mut Graph,
    interaction: NodeId,
    agent: &AgentId,
    action: &Action,
    embeddings: &ActionEmbeddings,
) -> Result<ActionOutcome, LamboError> {
    record_action_pinned(graph, interaction, agent, action, embeddings, &[])
}

/// [`record_action_with_embeddings`], checking the `depends_on` entries that
/// named a concept by id against what they named at the ack (#36 PR 4):
/// `pins` is [`validate_pinned`]'s answer, one entry per `depends_on` entry,
/// or empty to resolve afresh (an intent from before #36 PR 4, or a
/// synchronous call that validates and applies under one lock). An entry
/// that resolves differently now refuses the whole call with
/// [`crate::types::ReferenceRefusalKind::Changed`].
pub(crate) fn record_action_pinned(
    graph: &mut Graph,
    interaction: NodeId,
    agent: &AgentId,
    action: &Action,
    embeddings: &ActionEmbeddings,
    pins: &[Option<NodeId>],
) -> Result<ActionOutcome, LamboError> {
    // Step 1 — the interaction must exist (a concept id is equally rejected:
    // `record_action` attaches the action to a specific interaction).
    let (created_at, event_time) = match graph.node(interaction) {
        Some(Node::Interaction(i)) => (i.created_at, i.event_time),
        _ => {
            return Err(LamboError::Store(StoreError::NotFound(format!(
                "interaction {interaction} not found"
            ))))
        }
    };
    let session_id = graph.session_id().clone();

    let Plan {
        action_node,
        planned,
        planned_edges,
        ..
    } = plan(graph, action, pins)?;

    // Step 5 — every check passed; mutate. Concepts first (their Derives edges
    // are emitted by insert_concept), then the planned edges, so the mutation
    // log never references an endpoint that was not upserted earlier.
    let mut created: Vec<NodeId> = Vec::with_capacity(planned.len());
    let mut embedded = 0usize;
    for c in &planned {
        let vector = embeddings.get(&c.content).cloned();
        if vector.is_some() {
            embedded += 1;
        }
        let concept = Concept {
            id: c.id,
            session_id: session_id.clone(),
            content: c.content.clone(),
            canonical_key: c.key.clone(),
            concept_type: c.concept_type,
            origin_interaction: interaction,
            origin_agent: agent.clone(),
            created_at,
            access_count: 0,
            last_accessed: None,
            gc_survived: 0,
            canonization_status: CanonizationStatus::None,
            blast_radius: None,
            last_demotion_time: None,
            embedding: vector,
            human_confirmed: 0,
            embedding_source: None,
            chunk_group_id: None,
        };
        graph.insert_concept(concept, interaction)?;
        created.push(c.id);
    }

    let mut edges = 0usize;
    for &(src, tgt, ty) in &planned_edges {
        let weight = match ty {
            EdgeType::Causal => CAUSAL_WEIGHT,
            EdgeType::Dependency => DEPENDENCY_WEIGHT,
            _ => unreachable!("record_action only plans Causal/Dependency edges"),
        };
        let edge = Edge {
            event_time,
            id: NodeId::new(),
            session_id: session_id.clone(),
            source: src,
            target: tgt,
            edge_type: ty,
            weight,
            reinforcements: 1,
            created_at,
            last_reinforced: created_at,
        };
        let is_new = graph.edge_between(src, tgt, ty).is_none();
        graph.upsert_edge(edge)?;
        if is_new {
            edges += 1;
        }
    }

    Ok(ActionOutcome {
        action_node,
        created,
        edges,
        embedded,
    })
}

/// The `against` pre-pass of a `record_action` (#19(b)): resolve each entry
/// to exactly one existing concept of `graph` through the shared resolver,
/// refusing a missing, ambiguous, interaction or self reference (the action
/// contradicting its own `Resource` concept) and an over-long list, with
/// [`LamboError::Reference`]. Returns what it accepted, to pin on the job
/// (`content` is the action). Read-only.
pub(crate) fn validate_against(
    graph: &Graph,
    action: &Action<'_>,
    against: &[String],
) -> Result<Vec<crate::types::PinnedReference>, LamboError> {
    crate::graph::resource::require_repo_scope(action.repo_scope)?;
    // #129: under the action's repo scope, path text resolves to the scoped
    // key, as its `depends_on` does.
    let pinned = crate::graph::cite::pin_scoped(
        graph,
        &[(action.action, ConceptType::Resource)],
        &crate::graph::cite::ACTION_AGAINST,
        &[(action.action, against)],
        action.repo_scope,
        // The one content is the action's text, a sentence (#385).
        &|content, _| canonicalize_action(content, graph, action.repo_scope),
    )?;
    if !pinned.is_empty() {
        refuse_depended_and_contradicted(graph, action, &[], &pinned)?;
    }
    Ok(pinned)
}

/// #19(b) review M2: an `against` target that one of the action's own
/// `depends_on` entries resolves to (by id or by text, as the action would
/// write it) is refused with
/// [`ReferenceRefusalKind::DependsOnAndAgainst`]. Read-only; run at the
/// pre-pass and again at the commit, since a text entry can come to match
/// a concept in between.
fn refuse_depended_and_contradicted(
    graph: &Graph,
    action: &Action<'_>,
    pins: &[Option<NodeId>],
    against: &[crate::types::PinnedReference],
) -> Result<(), LamboError> {
    let plan = plan(graph, action, pins)?;
    for p in against {
        if plan
            .planned_edges
            .iter()
            .any(|&(_, t, ty)| ty == EdgeType::Dependency && t == p.target)
        {
            return Err(crate::surface::resolve::refusal(
                ReferenceField::ActionAgainst,
                Some(action.action),
                &p.reference,
                ReferenceRefusalKind::DependsOnAndAgainst,
            ));
        }
    }
    Ok(())
}

/// [`record_action_pinned`] with the action's contradictions (#19(b)):
/// inside one transaction, every pinned `against` reference is re-resolved
/// before anything is written (a target removed or shadowed since the ack
/// refuses the call with [`ReferenceRefusalKind::Changed`]), the action is
/// recorded, then `action -Contradicts-> target` is written for each,
/// counted in [`ActionOutcome::edges`] when new. Any refusal undoes the
/// whole call. With no contradictions it is exactly
/// [`record_action_pinned`], outside any transaction as before.
///
/// `stamp` is the session's embedding contract when the call writes
/// vectors (the caller stamped it before #19(b) review L3). It is stamped
/// here: before the record without contradictions, as before; with them,
/// inside the transaction and after the recheck, so a refused
/// contradiction leaves no contract stamped on the session.
#[allow(clippy::too_many_arguments)]
pub(crate) fn record_action_against(
    graph: &mut Graph,
    interaction: NodeId,
    agent: &AgentId,
    action: &Action,
    embeddings: &ActionEmbeddings,
    pins: &[Option<NodeId>],
    against: &[crate::types::PinnedReference],
    stamp: Option<crate::types::EmbeddingContract>,
) -> Result<ActionOutcome, LamboError> {
    use crate::graph::cite;
    if against.is_empty() {
        if let Some(contract) = stamp {
            graph.stamp_embedding(contract)?;
        }
        return record_action_pinned(graph, interaction, agent, action, embeddings, pins);
    }
    graph.transaction(|graph| {
        let spec = &cite::ACTION_AGAINST;
        cite::recheck(graph, spec, against, action.repo_scope)?;
        refuse_depended_and_contradicted(graph, action, pins, against)?;
        if let Some(contract) = stamp {
            graph.stamp_embedding(contract)?;
        }
        let mut outcome =
            record_action_pinned(graph, interaction, agent, action, embeddings, pins)?;
        let stamp = match graph.node(interaction) {
            Some(Node::Interaction(i)) => cite::Stamp {
                created_at: i.created_at,
                event_time: i.event_time,
            },
            _ => unreachable!("record_action_pinned found the interaction"),
        };
        let mut written = cite::Written::default();
        written
            .by_content
            .insert(action.action.to_string(), outcome.action_node);
        let session_id = graph.session_id().clone();
        let counts = cite::write_edges(graph, spec, against, &written, stamp, &session_id)?;
        outcome.edges += counts.added;
        Ok(outcome)
    })
}

/// [`record_action`]'s planned write: what it would create, before it creates
/// anything.
struct Plan {
    action_node: NodeId,
    planned: Vec<PlannedConcept>,
    planned_edges: Vec<(NodeId, NodeId, EdgeType)>,
    /// Per `depends_on` entry, the concept it named by id (#36 PR 4), or
    /// `None` for an entry resolved the legacy way (canonical match or
    /// create). Empty when no entry named a concept by id.
    pins: Vec<Option<NodeId>>,
}

/// [`record_action`]'s read-only steps 2 to 4 — resolve, plan, cycle-check —
/// with the plan handed back instead of applied.
///
/// One function rather than two copies of the same three steps, because J3's
/// asynchronous ack path has to run exactly these checks on the call path (see
/// [`validate`]) while `record_action` needs the plan they produce. The cycle
/// check is inseparable from the planning — it reasons about edges landing on
/// not-yet-created nodes — so a "cheap validation" that skipped it would not be
/// the same check.
fn plan(graph: &Graph, action: &Action, expected: &[Option<NodeId>]) -> Result<Plan, LamboError> {
    crate::graph::resource::require_repo_scope(action.repo_scope)?;
    // Step 2 — resolve + plan concepts (read-only; nothing touches the graph).
    let mut call = Call::default();
    let action_node = resolve_action(graph, &mut call, action.action, action.repo_scope)?;
    call.action_node = Some(action_node);

    // Step 3 — plan edges, deduplicated by natural key.
    let mut planned_edges: Vec<(NodeId, NodeId, EdgeType)> = Vec::new();
    let mut edge_keys: HashSet<(NodeId, NodeId, EdgeType)> = HashSet::new();
    for p in action.produces {
        let tgt = resolve(
            graph,
            &mut call,
            ReferenceField::ConceptText,
            action.action,
            p,
            ConceptType::Resource,
            action.repo_scope,
        )?;
        plan_edge(
            &mut planned_edges,
            &mut edge_keys,
            action_node,
            tgt,
            EdgeType::Causal,
        );
    }
    for m in action.modifies {
        let tgt = resolve(
            graph,
            &mut call,
            ReferenceField::ConceptText,
            action.action,
            m,
            ConceptType::Resource,
            action.repo_scope,
        )?;
        plan_edge(
            &mut planned_edges,
            &mut edge_keys,
            action_node,
            tgt,
            EdgeType::Causal,
        );
    }
    let mut pins: Vec<Option<NodeId>> = Vec::with_capacity(action.depends_on.len());
    for (i, d) in action.depends_on.iter().enumerate() {
        let (tgt, pin) = resolve_dependency(
            graph,
            &mut call,
            action.action,
            d,
            expected.get(i).copied(),
            action.repo_scope,
        )?;
        pins.push(pin);
        plan_edge(
            &mut planned_edges,
            &mut edge_keys,
            action_node,
            tgt,
            EdgeType::Dependency,
        );
    }

    // #403: every text that matched a stored statement, again, against the
    // concepts this call creates. Read-only, like the rest of the plan.
    call.refuse_ambiguous(graph, action.action)?;
    let planned = call.planned;

    // Step 4 — cycle check (read-only). Rejection leaves the graph byte-identical.
    if let Some((src, tgt, ty)) = closing_edge(graph, &planned_edges) {
        return Err(LamboError::Store(StoreError::cycle_refusal(
            crate::types::CycleKind::CausalOrDependency,
            format!("{ty:?} edge {src} -> {tgt} would create a cycle"),
        )));
    }

    // Kept whenever an entry reads as an id, so an id-shaped entry that
    // named nothing at the ack (to be created) is refused at the apply if it
    // has come to name a concept since; dropped otherwise, so a request with
    // no id-shaped entry carries exactly what it carried before #36 PR 4.
    Ok(Plan {
        action_node,
        planned,
        planned_edges,
        pins,
    })
}

/// Pre-#146 pending actions pinned only id-shaped dependencies. Resolve their
/// ordinary text anew at apply, preserving every original id pin. New named
/// intents never call this compatibility path.
pub(crate) fn legacy_replay_pins(
    graph: &Graph,
    action: &Action,
    pins: &[Option<NodeId>],
) -> Result<Vec<Option<NodeId>>, LamboError> {
    let mut effective = pins.to_vec();
    if !effective.is_empty() {
        let current = validate_pinned(graph, action)?;
        for (i, reference) in action.depends_on.iter().enumerate() {
            if !crate::surface::resolve::is_id_shaped(reference)
                && let (Some(pin), Some(now)) = (effective.get_mut(i), current.get(i))
            {
                *pin = *now;
            }
        }
    }
    Ok(effective)
}

/// [`record_action`]'s read-only pre-pass, for a caller that must validate
/// **before** deciding to write — J3's asynchronous ack path
/// ([`crate::Memory::record_action_async_as`]).
///
/// Runs the real steps 2 to 4 through `plan` and discards the plan, so the
/// errors an agent can fix (an unresolvable content, an empty canonical key, an
/// edge that would close a cycle) surface at call time instead of on a receipt.
/// Nothing is written whether it passes or fails.
pub fn validate(graph: &Graph, action: &Action) -> Result<(), LamboError> {
    plan(graph, action, &[]).map(|_| ())
}

/// [`validate`], returning what each `depends_on` entry named by id (#36 PR
/// 4), for the apply to check with [`record_action_pinned`]. Empty when no
/// entry named a concept by id.
pub(crate) fn validate_pinned(
    graph: &Graph,
    action: &Action,
) -> Result<Vec<Option<NodeId>>, LamboError> {
    plan(graph, action, &[]).map(|p| p.pins)
}

/// A concept planned for creation by [`record_action`] — resolved but not yet
/// written. Ids are allocated during planning so the cycle check can reason
/// about edges that would land on not-yet-created nodes.
struct PlannedConcept {
    id: NodeId,
    content: String,
    key: String,
    concept_type: ConceptType,
}

/// The action a call creates, when it is a sentence (#385): the one planned
/// concept that is not a label.
struct OwnAction {
    id: NodeId,
    /// The canonical key of its text, which a label text of the call can
    /// share.
    key: String,
    /// Its word order ([`ordered_stems`]).
    order: Vec<String>,
    content: String,
    /// The first text of the call that is this action: a `produces`,
    /// `modifies` or `depends_on` text with its key and word order.
    cited_by: Option<(ReferenceField, String)>,
}

/// What [`plan`] has resolved so far: the concepts the call will create,
/// and the texts it matched to a stored statement.
#[derive(Default)]
struct Call {
    /// The planned labels' ids, by canonical key: every planned concept but
    /// a new action that is a sentence ([`Call::own`]). Two labels are one
    /// concept on the key alone.
    resolved: HashMap<String, NodeId>,
    /// The action the call creates, when it is a sentence.
    own: Option<OwnAction>,
    /// The action, stored or created.
    action_node: Option<NodeId>,
    /// The concepts the call will create, in encounter order.
    planned: Vec<PlannedConcept>,
    /// The texts of the call that matched a stored statement, for
    /// [`Call::refuse_ambiguous`].
    statements: Vec<StatementText>,
}

/// A text of the call that matched a stored statement by its key and word
/// order (never a durable name, a scoped path or an id).
struct StatementText {
    /// [`ReferenceField::ActionDependsOn`] for a `depends_on` entry, which
    /// an id can replace, else [`ReferenceField::ConceptText`].
    field: ReferenceField,
    content: String,
    key: String,
    node: NodeId,
}

impl Call {
    /// Record that `content`, a text of `field`, matched the stored concept
    /// `node` under `key`, when it did so by its text and `node` is a
    /// statement.
    fn matched(
        &mut self,
        graph: &Graph,
        field: ReferenceField,
        content: &str,
        key: &str,
        node: NodeId,
    ) {
        // An action is a Resource and a statement all the same (#385).
        let statement = matches!(graph.node(node), Some(Node::Concept(c)) if !c.is_label());
        if statement
            && !crate::graph::resource::is_scoped_key(key)
            && graph.name_for_text(content).is_none()
        {
            self.statements.push(StatementText {
                field,
                content: content.to_string(),
                key: key.to_string(),
                node,
            });
        }
    }

    /// Refuse a text that matched a stored statement in its own word order
    /// when the call also creates a label with the same key (#403): once
    /// the call is written the text matches both, so it is ambiguous now.
    /// The lookups in [`resolve`] see the graph alone, where the text has
    /// one match, and the label may be planned before or after the text is
    /// resolved, so this runs once, after everything is planned. A stored
    /// label is refused by the lookup itself
    /// ([`crate::graph::canonical::canonicalize`]).
    fn refuse_ambiguous(&self, graph: &Graph, action: &str) -> Result<(), LamboError> {
        // #385: a text that is the action this call creates, when the call
        // also creates a label with the action's key. Written, the text
        // would match both.
        if let Some(own) = &self.own
            && let Some((field, content)) = &own.cited_by
            && let Some(label) = self
                .resolved
                .get(&own.key)
                .and_then(|id| self.planned.iter().find(|p| p.id == *id))
        {
            return Err(crate::surface::resolve::refusal(
                *field,
                (*field == ReferenceField::ActionDependsOn).then_some(action),
                content,
                ReferenceRefusalKind::AmbiguousText {
                    label: crate::types::TextMatch::new(None, label.concept_type, &label.content),
                    statement: own.as_match(),
                },
            ));
        }
        for text in &self.statements {
            let Some(label) = self
                .resolved
                .get(&text.key)
                .and_then(|id| self.planned.iter().find(|p| p.id == *id))
            else {
                continue;
            };
            return Err(crate::surface::resolve::refusal(
                text.field,
                (text.field == ReferenceField::ActionDependsOn).then_some(action),
                &text.content,
                ReferenceRefusalKind::AmbiguousText {
                    label: crate::types::TextMatch::new(None, label.concept_type, &label.content),
                    statement: crate::surface::resolve::text_match(graph, text.node, false),
                },
            ));
        }
        Ok(())
    }
}

impl OwnAction {
    /// This action as the statement side of an ambiguous label text. It has
    /// no id to show: the refused call writes nothing.
    fn as_match(&self) -> crate::types::TextMatch {
        crate::types::TextMatch::new(None, ConceptType::Resource, &self.content).action(true)
    }

    /// Whether a label text with canonical key `key` has this action's key
    /// and word order, so that it is this action once the call is written.
    fn is_text(&self, content: &str, key: &str) -> bool {
        self.key == key && self.order == ordered_stems(content)
    }
}

/// Resolve the `action` text (#385): a sentence, so it is a stored concept
/// only in that concept's own word order
/// ([`canonicalize_action`]), and otherwise a new `Resource` under its
/// action key. A text that is a path of the repository under `repo_scope`
/// is a label under its scoped key, as `produces` text is.
fn resolve_action(
    graph: &Graph,
    call: &mut Call,
    content: &str,
    repo_scope: Option<&str>,
) -> Result<NodeId, LamboError> {
    match canonicalize_action(content, graph, repo_scope)? {
        CanonicalizeResult::Matched { key, node } => {
            reject_empty_key(content, &key)?;
            Ok(node)
        }
        CanonicalizeResult::Unmatched { key } => {
            let id = NodeId::new();
            match StoredKey::of(&key) {
                StoredKey::Action { key: inner, .. } => {
                    reject_empty_key(content, inner)?;
                    call.own = Some(OwnAction {
                        id,
                        key: inner.to_string(),
                        order: ordered_stems(content),
                        content: content.to_string(),
                        cited_by: None,
                    });
                }
                _ => {
                    reject_empty_key(content, &key)?;
                    call.resolved.insert(key.clone(), id);
                }
            }
            call.planned.push(PlannedConcept {
                id,
                content: content.to_string(),
                key,
                concept_type: ConceptType::Resource,
            });
            Ok(id)
        }
    }
}

/// What a label text of the call is with respect to the action the call
/// creates (#385), given how the graph alone answered it (`stored`, the
/// concept it matched by its text): `Ok(Some(id))` when it is that action,
/// `Ok(None)` when the action does not come into it, and the refusal when
/// it would match both the action and the stored label `stored` once the
/// call is written.
fn own_action(
    graph: &Graph,
    call: &mut Call,
    field: ReferenceField,
    action: &str,
    content: &str,
    key: &str,
    stored: Option<NodeId>,
) -> Result<Option<NodeId>, LamboError> {
    let Some(own) = call.own.as_mut().filter(|own| own.is_text(content, key)) else {
        return Ok(None);
    };
    match stored {
        // The action's own text matched nothing, so no stored concept has
        // this key and word order: `stored` is a label in another order.
        Some(label) => Err(crate::surface::resolve::refusal(
            field,
            (field == ReferenceField::ActionDependsOn).then_some(action),
            content,
            ReferenceRefusalKind::AmbiguousText {
                label: crate::surface::resolve::text_match(graph, label, false),
                statement: own.as_match(),
            },
        )),
        None => {
            own.cited_by
                .get_or_insert_with(|| (field, content.to_string()));
            Ok(Some(own.id))
        }
    }
}

/// Resolve one label text to a concept id: [`canonicalize`] against the
/// graph, reusing a matched concept or a concept already planned in this call
/// (dedup by canonical key). Unmatched strings become planned concepts; the
/// first encounter wins on duplicate keys with conflicting requested types
/// (e.g. the same phrase in both `produces` and `depends_on`).
///
/// A label text that matches both a stored label in another word order and
/// a stored statement in its own is refused (#403,
/// [`ReferenceRefusalKind::AmbiguousText`]); [`Call::refuse_ambiguous`]
/// covers a label this call creates.
fn resolve(
    graph: &Graph,
    call: &mut Call,
    field: ReferenceField,
    action: &str,
    content: &str,
    concept_type: ConceptType,
    repo_scope: Option<&str>,
) -> Result<NodeId, LamboError> {
    // Every text resolved here is a label: `Resource` for `produces` and
    // `modifies`, `Entity` for `depends_on` text. Two labels are one
    // concept on the key alone, which is why `resolved` can stay keyed by
    // canonical key, and why the durable-name rule never refuses one
    // (#375). A label can still be refused as ambiguous (#403). The
    // action's own text is a sentence and is resolved by `resolve_action`
    // (#385).
    debug_assert!(
        crate::graph::canonical::is_label(concept_type),
        "produces, modifies and depends_on texts are labels"
    );
    // Under a scope an action text that starts with a path is a sentence,
    // and the same text here would be the path: it is the action itself.
    // Paths are compared as paths, exactly: `src/Foo.rs` is not `src/foo.rs`.
    if let Some(node) = call.action_node
        && let Some(path) = scoped_resource_key(content, repo_scope)
        && scoped_resource_key(action, repo_scope) == Some(path)
        && ordered_stems(content) == ordered_stems(action)
    {
        return Ok(node);
    }
    match canonicalize_resource(content, graph, concept_type, repo_scope)? {
        CanonicalizeResult::Matched { key, node } => {
            // GRAPH-8: a concept with an empty canonical key is junk regardless
            // of how it got in — reject at the entry point.
            reject_empty_key(content, &key)?;
            if graph.name_for_text(content).is_none() {
                own_action(graph, call, field, action, content, &key, Some(node))?;
            }
            call.matched(graph, ReferenceField::ConceptText, content, &key, node);
            Ok(node)
        }
        CanonicalizeResult::Unmatched { key } => {
            reject_empty_key(content, &key)?;
            if let Some(id) = own_action(graph, call, field, action, content, &key, None)? {
                return Ok(id);
            }
            if let Some(&id) = call.resolved.get(&key) {
                return Ok(id);
            }
            let id = NodeId::new();
            call.resolved.insert(key.clone(), id);
            call.planned.push(PlannedConcept {
                id,
                content: content.to_string(),
                key,
                concept_type,
            });
            Ok(id)
        }
    }
}

/// The `depends_on` entries in the hyphenated id form that name no concept
/// of `graph`, by id or by text: the ones `record_action` would mint as new
/// text. The caller asks other scopes about them (a cross-session id is
/// refused, not minted). Read-only.
pub(crate) fn unresolved_ids<'a>(
    graph: &Graph,
    action: &Action<'a>,
) -> Result<Vec<&'a str>, LamboError> {
    let mut out = Vec::new();
    for &d in action.depends_on {
        if !is_hyphenated_id(d) {
            continue;
        }
        // An id that names a node is never read as text, so its text is not
        // judged: it could be ambiguous (#403).
        if parse_full_id(d).is_some_and(|id| graph.node(id).is_some()) {
            continue;
        }
        // `depends_on` text is a label (#375).
        if let CanonicalizeResult::Unmatched { .. } = canonicalize(d, ConceptType::Entity, graph)? {
            out.push(d);
        }
    }
    Ok(out)
}

/// Resolve one `depends_on` entry (#36 PR 4, review M1).
///
/// * An entry in the canonical hyphenated id form that names a concept of
///   this session cites it, and is pinned; one that names an interaction is
///   refused. One that names nothing is text (below), so a re-sent 0.5.0
///   request whose id text was minted as an Entity still lands on it.
/// * An entry of exactly 8 hex characters (the short id recall prints)
///   whose text names no concept cites the one concept whose id it
///   prefixes, and is pinned; a prefix two concepts share is refused. So an
///   8-character commit hash that happens to prefix a concept's id cites
///   that concept: the chance is about (concepts in the session) / 2^32. A
///   text match wins over the prefix, as in 0.5.0.
/// * Every other entry, and an id-shaped one that names nothing, keeps the
///   0.5.0 rule: canonical match, else create (9 to 32 hex characters, the
///   unhyphenated simple form, `urn:uuid:` and braced spellings included).
///
/// `expected` is the pin from the ack, when the caller has one: the entry
/// must resolve the same way now, or the call is refused as
/// [`ReferenceRefusalKind::Changed`].
///
/// An entry that matches both a stored label in another word order and a
/// stored statement in its own is refused as
/// [`ReferenceRefusalKind::Ambiguous`], naming both (#403): a full node id
/// selects either. When the action itself creates the label there is only
/// one id, and [`Call::refuse_ambiguous`] refuses the entry with
/// [`ReferenceRefusalKind::AmbiguousText`], which gives it.
fn resolve_dependency(
    graph: &Graph,
    call: &mut Call,
    action: &str,
    entry: &str,
    expected: Option<Option<NodeId>>,
    repo_scope: Option<&str>,
) -> Result<(NodeId, Option<NodeId>), LamboError> {
    let refuse = |kind| {
        crate::surface::resolve::refusal(ReferenceField::ActionDependsOn, Some(action), entry, kind)
    };
    // `node`, if the ack resolved the entry to it too.
    let pinned = |node| match expected {
        Some(accepted) if accepted != Some(node) => Err(refuse(ReferenceRefusalKind::Changed {
            accepted,
            now: Some(node),
        })),
        _ => Ok((node, Some(node))),
    };
    // A `depends_on` entry can be given as a full node id, so its ambiguity
    // is the citation's refusal, with both ids, not the one for a text the
    // write creates.
    let ambiguous = |err: LamboError| match err {
        LamboError::Reference(r) => match &r.kind {
            ReferenceRefusalKind::AmbiguousText { label, statement } => {
                match (label.node, statement.node) {
                    (Some(a), Some(b)) => {
                        let mut ids = [a, b];
                        ids.sort_by_key(|id| id.0);
                        refuse(ReferenceRefusalKind::Ambiguous {
                            candidates: crate::surface::resolve::candidates(graph, &ids),
                        })
                    }
                    _ => LamboError::Reference(r),
                }
            }
            _ => LamboError::Reference(r),
        },
        other => other,
    };
    if crate::surface::resolve::is_id_shaped(entry)
        && let crate::surface::resolve::Resolved::Retired { target, .. } =
            crate::surface::resolve::resolve_reference_scoped(graph, entry, repo_scope)
    {
        return Err(refuse(ReferenceRefusalKind::Retired { target }));
    }
    if graph.name_target(entry).is_some() {
        let (node, _) = crate::surface::resolve::resolve_existing_scoped(
            graph,
            ReferenceField::ActionDependsOn,
            Some(action),
            entry,
            repo_scope,
        )?;
        return pinned(node);
    }
    // An id that names a concept cites it, whatever its text would match: the
    // text is not judged, since it could be ambiguous (#403).
    if is_hyphenated_id(entry) {
        match parse_full_id(entry).map(|id| (id, graph.node(id))) {
            Some((id, Some(Node::Concept(_)))) => return pinned(id),
            Some((_, Some(Node::Interaction(_)))) => {
                return Err(refuse(ReferenceRefusalKind::NotAConcept))
            }
            _ => {}
        }
    }
    // #129 (review M1): under a repo scope, entry text is inferred. An
    // existing (or, earlier in this action, planned) scoped path is that
    // Resource, so producing a file and depending on it name one concept; an
    // existing non-Resource concept under the legacy key (a Logic
    // `config.toml`, an Entity `TCP/IP`) is that concept, not a duplicate;
    // both is ambiguous; with neither, a new scoped path only if the entry
    // reads as one, else new legacy text as before.
    let text_kind = match repo_scope {
        None => ConceptType::Entity,
        Some(scope) => match infer_identity(entry, graph, scope, |k| call.resolved.get(k).copied())
            .map_err(ambiguous)?
        {
            Inferred::Scoped(_) => ConceptType::Resource,
            Inferred::Legacy => ConceptType::Entity,
            // A path this action creates has no id yet: the one planned for
            // it would name nothing once the call is refused.
            Inferred::Ambiguous(ids) if ids.iter().any(|id| graph.node(*id).is_none()) => {
                return Err(refuse(ReferenceRefusalKind::AmbiguousInCall))
            }
            Inferred::Ambiguous(ids) => {
                return Err(refuse(ReferenceRefusalKind::Ambiguous {
                    candidates: crate::surface::resolve::candidates(graph, &ids),
                }))
            }
        },
    };
    let mut pin = if is_short_id_shaped(entry)
        && !matches!(
            canonicalize_resource(entry, graph, text_kind, repo_scope).map_err(ambiguous)?,
            CanonicalizeResult::Matched { .. }
        ) {
        match short_id_matches(graph, entry).as_slice() {
            [] => None,
            [one] => Some(*one),
            many => {
                return Err(refuse(ReferenceRefusalKind::Ambiguous {
                    candidates: crate::surface::resolve::candidates(graph, many),
                }))
            }
        }
    } else {
        None
    };
    if pin.is_none()
        && let CanonicalizeResult::Matched { node, key } =
            canonicalize_resource(entry, graph, text_kind, repo_scope).map_err(ambiguous)?
    {
        if graph.name_for_text(entry).is_none() {
            own_action(
                graph,
                call,
                ReferenceField::ActionDependsOn,
                action,
                entry,
                &key,
                Some(node),
            )?;
        }
        call.matched(graph, ReferenceField::ActionDependsOn, entry, &key, node);
        pin = Some(node);
    }
    if let Some(accepted) = expected
        && accepted != pin
    {
        return Err(refuse(ReferenceRefusalKind::Changed { accepted, now: pin }));
    }
    match pin {
        Some(node) => Ok((node, pin)),
        None => Ok((
            resolve(
                graph,
                call,
                ReferenceField::ActionDependsOn,
                action,
                entry,
                text_kind,
                repo_scope,
            )
            .map_err(ambiguous)?,
            None,
        )),
    }
}

/// Register one planned edge unless its natural key is already planned.
fn plan_edge(
    planned: &mut Vec<(NodeId, NodeId, EdgeType)>,
    seen: &mut HashSet<(NodeId, NodeId, EdgeType)>,
    src: NodeId,
    tgt: NodeId,
    ty: EdgeType,
) {
    if seen.insert((src, tgt, ty)) {
        planned.push((src, tgt, ty));
    }
}

/// Returns the first planned edge `a -> b` whose insertion would close a cycle
/// — `b` can reach `a` through `Causal`/`Dependency` out-neighbors of the
/// graph plus the other planned edges — or `None` when the write is acyclic.
///
/// The planned edge under test is never traversed by the BFS (it is an
/// *incoming* edge of `b`, and reaching `a` is the termination condition), so
/// the search over the combined graph is exact. A self-loop (`a == b`) is a
/// cycle by definition — an action node in its own produces/depends_on (e.g.
/// action `"x"` producing `["x"]`) would create one. `Hierarchical` is
/// deliberately excluded: spec §5.7 asks for no cycles in `Causal` or
/// `Dependency`, and `Hierarchical` is a separate DAG that `parent_of`'s own
/// gate (`reject_closing_edge`) keeps acyclic. A cycle that mixes the kinds,
/// such as a child citing its own parent, passes both gates, and the load
/// check (`Graph::assert_invariants`) checks the same two conditions
/// separately, so it loads (#325; `formal/LamboProofs/Cite.lean`,
/// `cite_gate_preserves`).
pub(crate) fn closing_edge(
    graph: &Graph,
    planned: &[(NodeId, NodeId, EdgeType)],
) -> Option<(NodeId, NodeId, EdgeType)> {
    let mut planned_out: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
    for &(src, tgt, _) in planned {
        planned_out.entry(src).or_default().push(tgt);
    }
    for &(src, tgt, ty) in planned {
        if src == tgt {
            return Some((src, tgt, ty));
        }
        let mut seen: HashSet<NodeId> = HashSet::new();
        let mut queue: VecDeque<NodeId> = VecDeque::new();
        seen.insert(tgt);
        queue.push_back(tgt);
        while let Some(cur) = queue.pop_front() {
            let next = graph
                .out_neighbors_typed(cur, EdgeType::Causal)
                .into_iter()
                .chain(graph.out_neighbors_typed(cur, EdgeType::Dependency))
                .chain(planned_out.get(&cur).into_iter().flatten().copied());
            for n in next {
                if n == src {
                    return Some((src, tgt, ty));
                }
                if seen.insert(n) {
                    queue.push_back(n);
                }
            }
        }
    }
    None
}

/// GRAPH-8 guard: reject content whose canonical key is empty — empty,
/// whitespace-only, or stopword-only input would all collapse onto one key-""
/// concept with a frozen arbitrary type. Typed `Invariant` error, raised during
/// the read-only planning phase (validate-then-mutate: nothing is written).
fn reject_empty_key(content: &str, key: &str) -> Result<(), LamboError> {
    if key.is_empty() {
        return Err(LamboError::Store(StoreError::Invariant(format!(
            "record_action: content {:?} canonicalizes to an empty key (empty, \
             whitespace-only, or stopword-only content is rejected)",
            content
        ))));
    }
    Ok(())
}

#[cfg(test)]
mod proptests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::Timestamp;
    use crate::types::{Interaction, Mutation, SessionId};
    use uuid::Uuid;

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

    fn uid(u: u64) -> NodeId {
        NodeId(Uuid::from_u64_pair(0, u))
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

    /// Test concept helper (chunk_group_id: None, per repo convention). The
    /// canonical key is explicit — `canonicalize` matches on the canonical
    /// form, which is sorted + stemmed, not the raw content.
    fn concept(id: u64, origin: NodeId, content: &str, key: &str) -> Concept {
        Concept {
            id: NodeId(Uuid::from_u64_pair(2, id)),
            session_id: sid(),
            content: content.into(),
            canonical_key: key.into(),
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

    fn edge(id: u64, src: NodeId, tgt: NodeId, ty: EdgeType, w: f64) -> Edge {
        Edge {
            event_time: None,
            id: NodeId(Uuid::from_u64_pair(3, id)),
            session_id: sid(),
            source: src,
            target: tgt,
            edge_type: ty,
            weight: w,
            reinforcements: 1,
            created_at: ts(0),
            last_reinforced: ts(0),
        }
    }

    fn graph_with_interaction() -> (Graph, NodeId) {
        let mut g = Graph::new(sid());
        let i = interaction(1, None, 0);
        let iid = i.id;
        g.insert_interaction(i).unwrap();
        (g, iid)
    }

    fn action<'a>(
        action: &'a str,
        produces: &'a [&'a str],
        modifies: &'a [&'a str],
        depends_on: &'a [&'a str],
    ) -> Action<'a> {
        Action {
            repo_scope: None,
            event_time: None,
            action,
            produces,
            modifies,
            depends_on,
        }
    }

    /// A 4-wide test space. `record_action_with_embeddings` deliberately does
    /// NOT stamp one itself: the graph refuses a vector in a session with no
    /// contract, and stamping from inside the write would let a repair or a
    /// side path silently choose a session's embedding space. Its production
    /// callers stamp first, exactly as `hybrid::derive` does.
    fn stamp_test_space(g: &mut Graph) {
        g.stamp_embedding(crate::types::EmbeddingContract {
            kind: "fixture".into(),
            model: Some("test".into()),
            dim: 4,
        })
        .unwrap();
    }

    /// The 2026-09-01 defect: every concept `record_action` created stored
    /// `embedding: NULL`, so an action was findable by keyword and by graph
    /// traversal but never by vector similarity. This pins the fixed shape —
    /// a vector on each created concept — and its counted report.
    #[test]
    fn record_action_with_embeddings_stores_a_vector_on_every_concept_it_creates() {
        let (mut g, iid) = graph_with_interaction();
        let act = action(
            "created migrations/003.sql",
            &["migrations/003.sql"],
            &["auth middleware"],
            &["user schema"],
        );
        stamp_test_space(&mut g);
        let mut embeddings = ActionEmbeddings::new();
        for content in [
            "created migrations/003.sql",
            "migrations/003.sql",
            "auth middleware",
            "user schema",
        ] {
            embeddings.insert(content.to_string(), vec![0.5, 0.5, 0.5, 0.5]);
        }

        let out = record_action_with_embeddings(&mut g, iid, &agent(), &act, &embeddings).unwrap();

        assert_eq!(out.created.len(), 4);
        assert_eq!(out.embedded, 4, "every created concept took a vector");
        for id in &out.created {
            match g.node(*id).unwrap() {
                Node::Concept(c) => assert_eq!(
                    c.embedding.as_deref(),
                    Some(&[0.5, 0.5, 0.5, 0.5][..]),
                    "concept {id} ({}) stored no vector",
                    c.content
                ),
                _ => panic!("created node is not a concept"),
            }
        }
    }

    /// The keyword-only entry point keeps its old behaviour exactly: this is
    /// what every caller without an embedder still gets, and `embedded: 0`
    /// says so out loud rather than leaving it to be inferred.
    #[test]
    fn plain_record_action_stays_keyword_only_and_reports_zero_embedded() {
        let (mut g, iid) = graph_with_interaction();
        let act = action("shipped the thing", &["artifact.tar"], &[], &[]);
        let out = record_action(&mut g, iid, &agent(), &act).unwrap();

        assert_eq!(out.created.len(), 2);
        assert_eq!(out.embedded, 0);
        for id in &out.created {
            match g.node(*id).unwrap() {
                Node::Concept(c) => assert!(c.embedding.is_none()),
                _ => panic!("created node is not a concept"),
            }
        }
    }

    /// A content string that resolves onto an existing concept is NOT written,
    /// so its vector must not be counted — and the pre-existing concept keeps
    /// whatever vector state it already had. Guards against a future "embed
    /// everything in the map" simplification silently overwriting vectors.
    #[test]
    fn record_action_embeddings_only_count_concepts_actually_created() {
        let (mut g, iid) = graph_with_interaction();
        // First call creates "user schema" with no vector at all.
        let first = action("wrote the schema", &[], &[], &["user schema"]);
        let before = record_action(&mut g, iid, &agent(), &first).unwrap();
        assert_eq!(before.embedded, 0);

        // Second call names the same dependency and offers a vector for it.
        let second = action("queried the schema", &[], &[], &["user schema"]);
        stamp_test_space(&mut g);
        let mut embeddings = ActionEmbeddings::new();
        embeddings.insert("queried the schema".to_string(), vec![1.0, 0.0, 0.0, 0.0]);
        embeddings.insert("user schema".to_string(), vec![0.0, 1.0, 0.0, 0.0]);
        let out =
            record_action_with_embeddings(&mut g, iid, &agent(), &second, &embeddings).unwrap();

        // Only the new action concept was created, so only it was embedded.
        assert_eq!(out.created.len(), 1);
        assert_eq!(out.embedded, 1);
        let dep = g
            .concepts()
            .find(|c| c.content == "user schema")
            .expect("the earlier dependency concept is still there");
        assert!(
            dep.embedding.is_none(),
            "a matched concept must keep its own vector state, not take the caller's"
        );
    }

    #[test]
    fn record_action_creates_resource_concept_and_structural_edges() {
        let (mut g, iid) = graph_with_interaction();
        let act = action(
            "created migrations/003.sql",
            &["migrations/003.sql"],
            &["auth middleware"],
            &["user schema"],
        );
        let out = record_action(&mut g, iid, &agent(), &act).unwrap();

        // Action node is a Resource concept with a Derives edge from the
        // interaction (auto via insert_concept).
        let action_concept = match g.node(out.action_node).unwrap() {
            Node::Concept(c) => c,
            _ => panic!("action node is not a concept"),
        };
        assert_eq!(action_concept.concept_type, ConceptType::Resource);
        assert_eq!(action_concept.content, "created migrations/003.sql");
        assert_eq!(action_concept.origin_interaction, iid);
        assert_eq!(action_concept.origin_agent.as_str(), "agent-a");
        let derives = g
            .edge_between(iid, out.action_node, EdgeType::Derives)
            .expect("action concept derives from the interaction");
        assert_eq!(derives.weight, 0.9);

        // Encounter order: action, produces, modifies, depends_on.
        assert_eq!(out.created.len(), 4);
        assert_eq!(out.created[0], out.action_node);
        let prod = out.created[1];
        let modi = out.created[2];
        let dep = out.created[3];
        let prod_type = match g.node(prod).unwrap() {
            Node::Concept(c) => c.concept_type,
            _ => panic!(),
        };
        let dep_type = match g.node(dep).unwrap() {
            Node::Concept(c) => c.concept_type,
            _ => panic!(),
        };
        assert_eq!(prod_type, ConceptType::Resource);
        assert_eq!(dep_type, ConceptType::Entity);

        // Causal to produces/modifies, Dependency to depends_on; direction is
        // action -> target, never the reverse.
        let causal_prod = g
            .edge_between(out.action_node, prod, EdgeType::Causal)
            .expect("causal to produce");
        assert_eq!(causal_prod.weight, CAUSAL_WEIGHT);
        assert!(g
            .edge_between(prod, out.action_node, EdgeType::Causal)
            .is_none());
        assert!(g
            .edge_between(out.action_node, modi, EdgeType::Causal)
            .is_some());
        let dep_edge = g
            .edge_between(out.action_node, dep, EdgeType::Dependency)
            .expect("dependency to depends_on");
        assert_eq!(dep_edge.weight, DEPENDENCY_WEIGHT);
        assert!(g
            .edge_between(dep, out.action_node, EdgeType::Dependency)
            .is_none());

        // Outcome counts: 3 planned edges, all new.
        assert_eq!(out.edges, 3);
        g.assert_invariants().unwrap();
    }

    #[test]
    fn record_action_resolves_existing_concepts_and_creates_missing() {
        let (mut g, iid) = graph_with_interaction();
        // Pre-existing concept; canonicalize("user schema") -> key "schema user".
        let us = concept(1, iid, "user schema", "schema user");
        let us_id = us.id;
        g.insert_concept(us, iid).unwrap();
        let nodes_before = g.node_count();

        let act = action(
            "created migrations/003.sql",
            &["migrations/003.sql"],
            &[],
            &["user schema"],
        );
        let out = record_action(&mut g, iid, &agent(), &act).unwrap();

        // depends_on resolved to the EXISTING concept; only the action + the
        // produce are created.
        assert_eq!(out.created.len(), 2);
        assert!(!out.created.contains(&us_id));
        assert!(g
            .edge_between(out.action_node, us_id, EdgeType::Dependency)
            .is_some());
        assert_eq!(g.node_count(), nodes_before + 2);
        g.assert_invariants().unwrap();
    }

    #[test]
    fn record_action_rejects_missing_or_non_interaction() {
        let (mut g, iid) = graph_with_interaction();
        let act = action("x", &[], &[], &[]);

        // Unknown node id.
        let err = record_action(&mut g, uid(999), &agent(), &act).unwrap_err();
        assert!(matches!(err, LamboError::Store(StoreError::NotFound(_))));

        // A concept id is not an interaction.
        let c = concept(1, iid, "c", "c");
        let cid = c.id;
        g.insert_concept(c, iid).unwrap();
        let log_before = g.log_len();
        let err = record_action(&mut g, cid, &agent(), &act).unwrap_err();
        assert!(matches!(err, LamboError::Store(StoreError::NotFound(_))));

        // Rejections leave the graph untouched (no log entries appended).
        assert_eq!(g.log_len(), log_before);
        g.assert_invariants().unwrap();
    }

    #[test]
    fn record_action_rejects_dependency_cycle_and_leaves_graph_unchanged() {
        let (mut g, iid) = graph_with_interaction();
        // X -> Y (action "x" depends on "y").
        // Labels are single letters but NOT stopwords: "a"/"an" canonicalize
        // to an empty key and are rejected by the GRAPH-8 content guard.
        let out_a = record_action(&mut g, iid, &agent(), &action("x", &[], &[], &["y"])).unwrap();
        assert_eq!(out_a.created.len(), 2);
        let a_id = out_a.action_node;
        let b_id = out_a.created[1];
        assert!(g.edge_between(a_id, b_id, EdgeType::Dependency).is_some());

        // B -> A would close the cycle. Must be rejected BEFORE any mutation.
        let before = g.snapshot();
        let log_before = g.log_len();
        let epoch_before = g.epoch();
        let err = record_action(&mut g, iid, &agent(), &action("y", &[], &[], &["x"])).unwrap_err();
        assert!(matches!(err, LamboError::Store(StoreError::Invariant(_))));
        assert!(err.to_string().contains("would create a cycle"));

        // Byte-identical: snapshot, mutation log, and epoch all unchanged.
        assert_eq!(g.snapshot(), before);
        assert_eq!(g.log_len(), log_before);
        assert_eq!(g.epoch(), epoch_before);
        g.assert_invariants().unwrap();
    }

    #[test]
    fn record_action_rejects_three_hop_chain_cycle() {
        let (mut g, iid) = graph_with_interaction();
        record_action(&mut g, iid, &agent(), &action("x", &[], &[], &["y"])).unwrap();
        record_action(&mut g, iid, &agent(), &action("y", &[], &[], &["z"])).unwrap();
        let before = g.snapshot();
        let log_before = g.log_len();

        // c -> a closes a -> b -> c.
        let err = record_action(&mut g, iid, &agent(), &action("z", &[], &[], &["x"])).unwrap_err();
        assert!(matches!(err, LamboError::Store(StoreError::Invariant(_))));
        assert!(err.to_string().contains("would create a cycle"));
        assert_eq!(g.snapshot(), before);
        assert_eq!(g.log_len(), log_before);
        g.assert_invariants().unwrap();
    }

    #[test]
    fn record_action_rejects_self_referential_planned_edges() {
        let (mut g, iid) = graph_with_interaction();
        let before = g.snapshot();
        // Baseline includes the interaction's own UpsertNode log entry.
        let log_before = g.log_len();

        // Action node in its own produces: planned X -> X Causal self-loop.
        let err = record_action(&mut g, iid, &agent(), &action("x", &["x"], &[], &[])).unwrap_err();
        assert!(matches!(err, LamboError::Store(StoreError::Invariant(_))));
        assert_eq!(g.snapshot(), before);
        assert_eq!(g.log_len(), log_before);

        // Same via depends_on: planned Y -> Y Dependency self-loop.
        let err = record_action(&mut g, iid, &agent(), &action("y", &[], &[], &["y"])).unwrap_err();
        assert!(matches!(err, LamboError::Store(StoreError::Invariant(_))));
        assert_eq!(g.snapshot(), before);
        assert_eq!(g.log_len(), log_before);
    }

    #[test]
    fn record_action_rejects_cycle_closing_existing_edges() {
        let (mut g, iid) = graph_with_interaction();
        // Seed an existing structural edge b -> c (upsert_edge stores what it
        // is given — write-time rejection is this module's job, T2.1). Note
        // "a" is a stopword (canonical key ""), so the seeds use "b"/"c".
        let b = concept(1, iid, "b", "b");
        let c = concept(2, iid, "c", "c");
        let b_id = b.id;
        let c_id = c.id;
        g.insert_concept(b, iid).unwrap();
        g.insert_concept(c, iid).unwrap();
        g.upsert_edge(edge(1, b_id, c_id, EdgeType::Dependency, 0.7))
            .unwrap();

        let before = g.snapshot();
        let log_before = g.log_len();
        let epoch_before = g.epoch();

        // Action "c" (matches the existing concept) depends on "b": planned
        // c -> b closes the existing b -> c.
        let err = record_action(&mut g, iid, &agent(), &action("c", &[], &[], &["b"])).unwrap_err();
        assert!(matches!(err, LamboError::Store(StoreError::Invariant(_))));
        assert!(err.to_string().contains("would create a cycle"));
        assert_eq!(g.snapshot(), before);
        assert_eq!(g.log_len(), log_before);
        assert_eq!(g.epoch(), epoch_before);
        g.assert_invariants().unwrap();
    }

    #[test]
    fn record_action_orders_nodes_before_edges_in_log() {
        let (mut g, iid) = graph_with_interaction();
        record_action(
            &mut g,
            iid,
            &agent(),
            &action("act", &["prod"], &[], &["dep"]),
        )
        .unwrap();

        let batch = g.drain_log();
        let mut seen_nodes: HashSet<NodeId> = HashSet::new();
        let mut edge_writes = 0usize;
        for m in &batch.mutations {
            match m {
                Mutation::UpsertNode { node } => {
                    seen_nodes.insert(node.id());
                }
                Mutation::UpsertEdge { edge } => {
                    assert!(
                        seen_nodes.contains(&edge.source),
                        "edge {edge:?}: source not upserted earlier in the batch"
                    );
                    assert!(
                        seen_nodes.contains(&edge.target),
                        "edge {edge:?}: target not upserted earlier in the batch"
                    );
                    edge_writes += 1;
                }
                other => panic!("unexpected mutation in batch: {other:?}"),
            }
        }
        // 1 interaction + 3 concepts = 4 node upserts; 3 Derives + Causal +
        // Dependency = 5 edge upserts, all after their endpoints.
        assert_eq!(batch.mutations.len(), 9);
        assert_eq!(edge_writes, 5);
        g.assert_invariants().unwrap();
    }

    #[test]
    fn record_action_dedups_within_call() {
        let (mut g, iid) = graph_with_interaction();
        // "x" appears twice in produces and once in depends_on.
        let act = action("act", &["x", "x"], &[], &["x"]);
        let out = record_action(&mut g, iid, &agent(), &act).unwrap();

        // One concept for "x" (first encounter wins: Resource from produces),
        // one Causal + one Dependency edge.
        assert_eq!(out.created.len(), 2);
        assert_eq!(out.edges, 2);
        let x = out.created[1];
        assert_eq!(
            g.out_neighbors_typed(out.action_node, EdgeType::Causal),
            vec![x]
        );
        assert_eq!(
            g.out_neighbors_typed(out.action_node, EdgeType::Dependency),
            vec![x]
        );
        g.assert_invariants().unwrap();
    }

    #[test]
    fn record_action_repeat_is_reinforcement_not_duplication() {
        let (mut g, iid) = graph_with_interaction();
        let act = action("deploy", &["app"], &[], &["db"]);
        let first = record_action(&mut g, iid, &agent(), &act).unwrap();
        let nodes_before = g.node_count();
        let edges_before = g.edge_count();

        // Re-recording the same action: same action node, nothing created,
        // nothing inserted — existing edges reinforce.
        let second = record_action(&mut g, iid, &agent(), &act).unwrap();
        assert_eq!(second.action_node, first.action_node);
        assert!(second.created.is_empty());
        assert_eq!(second.edges, 0);
        assert_eq!(g.node_count(), nodes_before);
        assert_eq!(g.edge_count(), edges_before);

        let dep = g
            .edge_between(first.action_node, first.created[2], EdgeType::Dependency)
            .unwrap();
        assert_eq!(dep.reinforcements, 2);
        g.assert_invariants().unwrap();
    }

    #[test]
    fn record_action_rejects_empty_and_stopword_only_content() {
        // GRAPH-8: empty/whitespace-only/stopword-only content would collapse
        // onto one key-"" concept — rejected at the entry point during the
        // read-only planning phase, before anything is written.
        let (mut g, iid) = graph_with_interaction();
        // Blank action string.
        let err = record_action(&mut g, iid, &agent(), &action("", &[], &[], &[])).unwrap_err();
        assert!(
            matches!(&err, LamboError::Store(StoreError::Invariant(_))),
            "{err}"
        );
        assert!(err.to_string().contains("empty key"), "{err}");
        // Stopword-only action.
        let err =
            record_action(&mut g, iid, &agent(), &action("the and of", &[], &[], &[])).unwrap_err();
        assert!(matches!(&err, LamboError::Store(StoreError::Invariant(_))));
        // Empty produce.
        let err = record_action(&mut g, iid, &agent(), &action("deploy", &["   "], &[], &[]))
            .unwrap_err();
        assert!(matches!(&err, LamboError::Store(StoreError::Invariant(_))));
        // Stopword-only dependency.
        let err = record_action(
            &mut g,
            iid,
            &agent(),
            &action("deploy", &[], &[], &["the a an"]),
        )
        .unwrap_err();
        assert!(matches!(&err, LamboError::Store(StoreError::Invariant(_))));
        // Nothing was written by any rejected call.
        assert_eq!(g.node_count(), 1);
        assert_eq!(g.log_len(), 1);
        g.assert_invariants().unwrap();
    }
}

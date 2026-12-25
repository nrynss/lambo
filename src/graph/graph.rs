//! [`Graph`] — the in-RAM bipartite graph (T2.1).
//!
//! Structure: `HashMap<NodeId, Node>` for nodes, `HashMap<NodeId, Edge>` keyed by
//! edge id (schema PK) with a natural-key index `(source, target, edge_type) -> id`
//! (schema `UNIQUE`), plus per-node out/in adjacency grouped by [`EdgeType`] so
//! recall BFS (P5) and canonization queries (P6) never scan the edge table.
//!
//! Invariants (spec §5.7) are enforced at write time:
//! * every non-first interaction has exactly one `Temporal` predecessor —
//!   [`Graph::insert_interaction`] builds the chain by construction;
//! * every concept has at least one `Derives` edge from its origin interaction —
//!   [`Graph::insert_concept`] creates it by construction;
//! * no duplicate `(source, target, edge_type)` — the natural-key index is the
//!   authority; a duplicate write reinforces instead of inserting;
//! * weights ≥ 0 and finite — NaN/±Inf clamp to 0.0, negatives are rejected;
//! * no cycles in `Causal ∪ Dependency`, and, separately, none in
//!   `Hierarchical` — write-time rejection is `closing_edge`'s BFS over
//!   `Causal`/`Dependency` (`record_action`, `depends_on` citations) and
//!   `reject_closing_edge` over `Hierarchical` (`parent_of`);
//!   [`Graph::assert_invariants`] checks the same two conditions as a safety
//!   net. A cycle that mixes the kinds (a child citing its own parent) is
//!   allowed: neither write gate refuses it and nothing needs it refused
//!   (#325);
//!
//! Load path: [`Graph::from_snapshot`] seeds state without touching the mutation
//! log (a loaded session's history is already durable) and runs
//! `assert_invariants` before returning.
//!
//! ## Layout
//!
//! This file holds the [`Graph`] struct, so its fields stay private to this
//! module, together with construction, the structural write path
//! (`insert_interaction`, `insert_concept`, `upsert_edge`, `remove_node`,
//! `remove_edge`), the structural reads and neighbour queries, and the private
//! helpers every write goes through (`append_mutation`, `record_edge`, the
//! adjacency index, the cycle DFS). The other `impl Graph` blocks live in child
//! modules by responsibility; as descendants they reach the fields and helpers
//! without any of them being widened:
//!
//! * `snapshot.rs`: `from_snapshot` and `snapshot`;
//! * `transitions.rs`: the §10 canonization write gate, GC survivor and human
//!   confirmation counters;
//! * `embeddings.rs`: the embedding contract, re-embed and backfill;
//! * `mutation_log.rs`: the log, the epoch, write intents, GC's mark and clock;
//! * `accesses.rs`: read-access bookkeeping (issue #30);
//! * `unflushed.rs`: what the durable store has not seen yet (#60);
//! * `root_goal.rs`: the root goal, synonyms and reservations;
//! * `invariants.rs`: [`Graph::assert_invariants`], the single §5.7 checker.

use std::collections::{BTreeMap, HashMap, HashSet};

#[allow(unused_imports)] // rustdoc links in the struct docs; the tests' `super::*`
use crate::types::GraphSnapshot;
use crate::types::{
    CanonizationEvent, Concept, ConceptType, Edge, EdgeType, GcMark, Interaction, LamboError,
    Mutation, Node, NodeId, Reservation, SessionId, StoreError,
};

mod accesses;
mod embeddings;
mod invariants;
mod keys;
mod mutation_log;
pub mod names;
mod root_goal;
mod snapshot;
mod transitions;
mod txn;
mod unflushed;

pub use keys::ConceptMatch;
pub use root_goal::root_goal_texts;
pub(crate) use txn::NODE_WRITE_WINDOW;

/// Edge-weight bump per reinforcement (v0.6.0 §5.4 semantics; see module docs).
pub const REINFORCE_BUMP: f64 = 1.0;
/// Cap on reinforced edge weight so decay thresholds stay meaningful and weights
/// stay finite by construction.
pub const MAX_EDGE_WEIGHT: f64 = 10.0;
/// Initial weight of the structural `Temporal` edge (matches fixture convention).
const TEMPORAL_WEIGHT: f64 = 1.0;
/// Initial weight of the structural `Derives` edge (matches fixture convention).
const DERIVES_WEIGHT: f64 = 0.9;

type EdgeKey = (NodeId, NodeId, EdgeType);

/// In-RAM session graph. Owns no lock (see `src/graph/mod.rs`).
#[derive(Clone, Debug)]
pub struct Graph {
    session_id: SessionId,
    nodes: HashMap<NodeId, Node>,
    /// Non-`Observation` concepts by canonical key, lowest id first (#102;
    /// see `keys.rs`). Derived from `nodes`, RAM-only.
    concept_keys: HashMap<String, Vec<NodeId>>,
    edges: HashMap<NodeId, Edge>,
    edge_keys: HashMap<EdgeKey, NodeId>,
    out: HashMap<NodeId, HashMap<EdgeType, HashSet<NodeId>>>,
    incoming: HashMap<NodeId, HashMap<EdgeType, HashSet<NodeId>>>,
    /// Interactions in temporal chain order (`chain[i].previous_id == chain[i-1]`).
    temporal_chain: Vec<NodeId>,
    /// source_key -> canonical_key (direct lookup only, no transitivity).
    synonyms: BTreeMap<String, String>,
    names: BTreeMap<String, crate::types::ConceptName>,
    retired_aliases: BTreeMap<String, crate::types::RetiredAlias>,
    /// Advisory soft locks (spec §11). RAM-local: no `Mutation` kind exists, so
    /// these round-trip through [`GraphSnapshot`] but never enter the write-behind log.
    reservations: Vec<Reservation>,
    canonization_events: Vec<CanonizationEvent>,
    root_goal: Option<serde_json::Value>,
    created_at: Option<crate::time::Timestamp>,
    closed_at: Option<crate::time::Timestamp>,
    embedding: Option<crate::types::EmbeddingContract>,
    /// Ordered write-behind log; drained by the flush task (T3.4). Append-only
    /// here; [`Graph::drain_log`] is the only way out.
    mutation_log: Vec<Mutation>,
    pub(crate) replay_flush: crate::store::replay_flush::ReplayFlush,
    /// Startup replay may still stage effects in the graph.
    pub(crate) replay_producing: bool,
    /// `MutationEpoch` — bumps once per appended mutation. Recall-cache invalidation
    /// key (spec §8); GC's step 7 is redundant but harmless (any mutation already
    /// bumps the epoch).
    ///
    /// The counter is **deployment-lifetime, not process-lifetime** (issue #17):
    /// [`Graph::from_snapshot`] resumes it from [`GraphSnapshot::mutation_epoch`]
    /// and [`Graph::drain_log`] stamps it back onto every flushed batch, so a
    /// writer restart neither resets GC's `gc_interval` measure nor rewinds the
    /// epoch scale the recall cache keys on. RAM-local bumps (reservations,
    /// synonyms) are counted while they last and ride along with the next
    /// flushed stamp — a crash before that flush sheds their contribution, one
    /// after it does not. The durable watermark is therefore never behind the
    /// count of durable mutations; it may run ahead of it by RAM-local bumps.
    epoch: u64,
    /// GC's sweep accounting (issue #29): the epoch the next sweep interval is
    /// measured from and the time of the last sweep. Graph state for the same
    /// reason `epoch` is — [`Graph::from_snapshot`] resumes it and
    /// [`Graph::drain_log`] stamps it onto every flushed batch, so a writer
    /// restart neither re-runs a sweep nobody owed nor resets the
    /// `gc_max_interval` clock. Setting it is **not** a mutation: it never
    /// bumps `epoch` and never enters the log (it rides the next batch's
    /// stamp, the way `epoch` does).
    gc_mark: GcMark,
    /// Concepts whose access columns changed since they were last handed to
    /// the flush ([`Graph::record_accesses`] / [`Graph::drain_accesses`],
    /// issue #30). A set, not a log: however many reads land while the store
    /// is unreachable, it holds at most one entry per concept, and the values
    /// are read from the node when drained. RAM-only, like the log.
    access_dirty: HashSet<NodeId>,
    /// Ids whose latest upsert or delete is not yet durable, with the epoch
    /// of that write (#60; see `unflushed.rs`). RAM-only, like the log.
    unflushed: HashMap<NodeId, u64>,
    /// The epoch of a `SetEmbedding` not yet durable (#60).
    unflushed_contract: Option<u64>,
    /// Whether the holder has logged its first whole-graph fallback for an
    /// overflowing unflushed set (#60 review L-2). RAM-only.
    unflushed_overflow_logged: unflushed::LoggedOnce,
    /// The receipt ids of the write intents whose `PutWriteIntent` was in a
    /// batch the flush dead-lettered and whose write has not settled (#345;
    /// see `unflushed.rs`). A close answers such a receipt `close_unflushed`,
    /// never `intent_durable`. The lane worker's settle removes its receipt
    /// ([`Graph::settled_write`]). RAM-only, like the log.
    dead_lettered_intents: HashSet<String>,
    /// The receipt ids of the writes a lane worker has consumed and not yet
    /// settled (#345 re-review; see `unflushed.rs`): one per worker between
    /// its commit and its settle, and one per worker that panicked in
    /// between. RAM-only.
    consumed_unsettled: HashSet<String>,
    /// The most recent plan-relevant concept writes with their epochs (#116; see
    /// `txn.rs`). RAM-only.
    node_writes: txn::NodeWrites,
    /// The open [`Graph::transaction`]'s undo record (#102). `None` outside
    /// one.
    undo: Option<Box<txn::UndoLog>>,
}

impl Graph {
    pub fn new(session_id: SessionId) -> Self {
        Self {
            session_id,
            nodes: HashMap::new(),
            concept_keys: HashMap::new(),
            edges: HashMap::new(),
            edge_keys: HashMap::new(),
            out: HashMap::new(),
            incoming: HashMap::new(),
            temporal_chain: Vec::new(),
            synonyms: BTreeMap::new(),
            names: BTreeMap::new(),
            retired_aliases: BTreeMap::new(),
            reservations: Vec::new(),
            canonization_events: Vec::new(),
            root_goal: None,
            created_at: None,
            closed_at: None,
            embedding: None,
            mutation_log: Vec::new(),
            replay_flush: Default::default(),
            replay_producing: false,
            epoch: 0,
            gc_mark: GcMark::default(),
            access_dirty: HashSet::new(),
            unflushed: HashMap::new(),
            unflushed_contract: None,
            unflushed_overflow_logged: unflushed::LoggedOnce::default(),
            dead_lettered_intents: HashSet::new(),
            consumed_unsettled: HashSet::new(),
            node_writes: txn::NodeWrites::default(),
            undo: None,
        }
    }

    // -----------------------------------------------------------------------
    // Write path — node entry points
    // -----------------------------------------------------------------------

    /// Insert an interaction, extending the temporal chain by construction.
    ///
    /// * First interaction: `previous_id` must be `None`.
    /// * Subsequent: `previous_id` must be the current chain tail.
    /// * The structural `Temporal` edge (new -> previous) is created automatically,
    ///   so the §5.7 predecessor invariant holds by construction.
    ///
    /// Re-upserting an existing interaction is idempotent (no duplicate chain
    /// entry) but must keep its chain position (`previous_id` unchanged). An id
    /// that already names a concept is refused.
    pub fn insert_interaction(&mut self, i: Interaction) -> Result<(), LamboError> {
        if self.retired_alias(i.id).is_some() {
            return Err(invariant("a retired alias id cannot be reused"));
        }
        if i.session_id != self.session_id {
            return Err(invariant(format!(
                "interaction {} session {} != graph {}",
                i.id, i.session_id, self.session_id
            )));
        }
        // A caller error, not chain corruption: say so before the chain match
        // (whose `(true, None)` arm would otherwise report it as corruption).
        if matches!(self.nodes.get(&i.id), Some(Node::Concept(_))) {
            return Err(invariant(format!(
                "interaction {} id already names a concept in this graph; \
                 node ids are unique across interactions and concepts",
                i.id
            )));
        }
        let known = self.nodes.contains_key(&i.id);
        let pos = self.temporal_chain.iter().position(|&x| x == i.id);
        match (known, pos) {
            (false, None) => {
                // Fresh interaction: validate chain position.
                let tail = self.temporal_chain.last().copied();
                match (tail, i.previous_id) {
                    (None, None) => {}
                    (None, Some(_)) => {
                        return Err(invariant(format!(
                            "first interaction {} must have previous_id = None",
                            i.id
                        )));
                    }
                    (Some(_), None) => {
                        return Err(invariant(format!(
                            "non-first interaction {} needs previous_id = current tail",
                            i.id
                        )));
                    }
                    (Some(tail), Some(prev)) if prev == tail => {}
                    (Some(tail), Some(prev)) => {
                        return Err(invariant(format!(
                            "interaction {} previous {prev} != chain tail {tail}",
                            i.id
                        )));
                    }
                }
            }
            (true, Some(pos)) => {
                // Re-upsert: chain position is fixed.
                let expected = if pos == 0 {
                    None
                } else {
                    Some(self.temporal_chain[pos - 1])
                };
                if i.previous_id != expected {
                    return Err(invariant(format!(
                        "re-upsert of interaction {} would move it within the chain",
                        i.id
                    )));
                }
            }
            (true, None) => {
                return Err(invariant(format!(
                    "interaction {} exists but is missing from the temporal chain",
                    i.id
                )));
            }
            // Chain references a node that is not in `nodes` — internal corruption.
            (false, Some(_)) => {
                return Err(invariant(format!(
                    "temporal chain references interaction {} which is not stored",
                    i.id
                )));
            }
        }

        let node = Node::Interaction(i.clone());
        self.undo_node(i.id);
        self.nodes.insert(i.id, node.clone());
        if !known {
            self.temporal_chain.push(i.id);
        }
        self.append_mutation(Mutation::UpsertNode { node });

        if let Some(prev) = i.previous_id {
            let edge = Edge {
                event_time: i.event_time,
                id: NodeId::new(),
                session_id: self.session_id.clone(),
                source: i.id,
                target: prev,
                edge_type: EdgeType::Temporal,
                weight: TEMPORAL_WEIGHT,
                reinforcements: 1,
                created_at: i.created_at,
                last_reinforced: i.created_at,
            };
            // Endpoints exist by construction (prev is on the chain, i just stored).
            let final_edge = self.record_edge(edge)?;
            self.append_mutation(Mutation::UpsertEdge { edge: final_edge });
        }
        Ok(())
    }

    /// Insert a concept, creating its structural `Derives` edge from
    /// `derives_from` (the interaction that produced it) by construction, so the
    /// §5.7 invariant "every concept has ≥ 1 Derives edge" holds at write time.
    ///
    /// `derives_from` must name an existing interaction node, and `c.id` must
    /// not name an existing interaction (interactions are append-only and are
    /// never re-typed). Re-upserting an existing concept is idempotent; its
    /// `Derives` edge reinforces if already present (duplicate natural-key
    /// write).
    pub fn insert_concept(&mut self, c: Concept, derives_from: NodeId) -> Result<(), LamboError> {
        if self.retired_alias(c.id).is_some() {
            return Err(invariant("a retired alias id cannot be reused"));
        }
        if let Some(name) = self.names.get(c.lookup_key())
            && name.node_id != c.id
        {
            return Err(invariant(format!(
                "concept key is reserved by durable name for {}",
                name.node_id
            )));
        }
        if c.session_id != self.session_id {
            return Err(invariant(format!(
                "concept {} session {} != graph {}",
                c.id, c.session_id, self.session_id
            )));
        }
        // Refused before any node write or log append: overwriting an
        // interaction would leave the chain and its Temporal edges touching a
        // concept, and the flush would persist both rows under one id.
        if matches!(self.nodes.get(&c.id), Some(Node::Interaction(_))) {
            return Err(invariant(format!(
                "concept {} id already names an interaction in this graph; \
                 interactions are append-only and cannot be re-typed",
                c.id
            )));
        }
        let interaction_event_time = match self.nodes.get(&derives_from) {
            Some(Node::Interaction(i)) => i.event_time,
            _ => {
                return Err(invariant(format!(
                    "concept {} derives from {derives_from}, which is not an interaction in this graph",
                    c.id
                )));
            }
        };
        if let Some(vector) = &c.embedding {
            let contract = self.embedding.as_ref().ok_or_else(|| {
                invariant(format!(
                    "concept {} carries a vector without a session embedding contract",
                    c.id
                ))
            })?;
            if vector.len() != contract.dim || vector.iter().any(|x| !x.is_finite()) {
                return Err(invariant(format!(
                    "concept {} vector is non-finite or has width {} != contract {}",
                    c.id,
                    vector.len(),
                    contract.dim
                )));
            }
        }
        // One concept per canonical key and word order (#375): a
        // non-Observation may not enter while another non-Observation is the
        // same concept (`same_concept`: equal keys and, unless both are
        // labels, equal word order). Two statements in different word orders
        // may share a key; two labels, or two concepts in one order, may
        // not: the second would fragment the graph, and two labels would
        // also fail the stores' unique index at flush time. Demoted
        // Observations skip the match step by design (spec §7) and may share
        // a key and an order, so they are exempt (spec errata 2026-08-11);
        // an Observation's key may also shadow another concept's (grok G7).
        // A re-upsert that changes content is asked the same question.
        // Answered from the canonical-key index (#102), which holds exactly
        // the non-Observation concepts this gate compares against. Lean:
        // `Statement.insert_uniq`.
        // #385: an action key that does not say what the content says is
        // refused here as the load check refuses it.
        if let Some(wrong) =
            crate::graph::stored_key::action_key_error(&c, self.synonym(c.content.trim()).is_some())
        {
            return Err(invariant(wrong));
        }
        if c.concept_type != ConceptType::Observation
            && let Some(other) = self.same_concept_other_than(&c)
        {
            return Err(invariant(format!(
                "concept {} canonical_key {:?} collides with concept {other}: two labels, or \
                 two concepts with one word order, cannot share a canonical key (#375; \
                 Observations exempt)",
                c.id,
                c.lookup_key()
            )));
        }
        let node = Node::Concept(c.clone());
        self.undo_node(c.id);
        // #116: only a change a hybrid plan could have read enters the
        // node-write window; a re-upsert that rewrites counters or status (a
        // canonical re-derive of an existing concept) does not. A changed
        // content does: a concept's word order comes from it, and the match
        // depends on the word order (#375).
        let plan_relevant = match self.nodes.insert(c.id, node.clone()) {
            Some(Node::Concept(previous)) => {
                self.unindex_key(&previous);
                txn::plan_relevant_change(&previous, &c)
            }
            _ => true,
        };
        self.index_key(&c);
        self.append_mutation(Mutation::UpsertNode { node });
        if plan_relevant {
            self.note_plan_relevant_write(c.id);
        }

        let edge = Edge {
            id: NodeId::new(),
            session_id: self.session_id.clone(),
            source: derives_from,
            target: c.id,
            edge_type: EdgeType::Derives,
            weight: DERIVES_WEIGHT,
            reinforcements: 1,
            created_at: c.created_at,
            last_reinforced: c.created_at,
            event_time: interaction_event_time,
        };
        let final_edge = self.record_edge(edge)?;
        self.append_mutation(Mutation::UpsertEdge { edge: final_edge });
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Write path — edge entry point
    // -----------------------------------------------------------------------

    /// Upsert an edge. Enforces session match, existing endpoints, and weight
    /// sanity (NaN/±Inf clamp to 0.0, negatives rejected). A duplicate natural key
    /// `(source, target, edge_type)` reinforces the existing edge instead of
    /// inserting a second one: weight bumps by [`REINFORCE_BUMP`] capped at
    /// [`MAX_EDGE_WEIGHT`], `reinforcements += 1`, `last_reinforced` moves to the
    /// write time; the original id and `created_at` are preserved.
    ///
    /// On reinforcement the incoming edge's `weight` is **intentionally ignored** —
    /// a duplicate write is a reinforcement (fixed bump, v0.6.0 §5.4), not a
    /// re-weight. Callers that want a different weight must delete the edge first
    /// (adve-review T2.1 S1).
    ///
    /// Cycle rejection is the write paths' (`closing_edge` for
    /// `Causal`/`Dependency`, `reject_closing_edge` for `Hierarchical`) — this
    /// primitive stores what it is given; `assert_invariants` detects a cycle
    /// in `Causal ∪ Dependency` or in `Hierarchical` as a safety net.
    pub fn upsert_edge(&mut self, edge: Edge) -> Result<(), LamboError> {
        let final_edge = self.record_edge(edge)?;
        self.append_mutation(Mutation::UpsertEdge { edge: final_edge });
        Ok(())
    }

    /// Remove a concept node and every incident edge. Emits `DeleteEdge` for each
    /// incident edge (before the `DeleteNode`, per §2.4 deletion ordering), then
    /// the `DeleteNode` itself. Missing node -> `NotFound`.
    ///
    /// Interactions are **append-only** in v0.1 (interaction compaction is cut,
    /// spec §9) — removing one is rejected as an invariant violation, so the
    /// temporal chain can never be left with a dangling `previous_id`
    /// (adve-review T2.1 S2).
    pub fn remove_node(&mut self, id: NodeId) -> Result<(), LamboError> {
        if !self.nodes.contains_key(&id) {
            return Err(not_found(format!("node {id}")));
        }
        if matches!(self.nodes.get(&id), Some(Node::Interaction(_))) {
            return Err(invariant(format!(
                "interaction {id} is append-only; node removal is not supported for \
                 interactions in v0.1 (interaction compaction is cut, spec §9)"
            )));
        }
        // Incident edges come from the adjacency index (O(degree)), not a full
        // edge scan (adve-review T2.1 S3). A self-loop appears in both out and in
        // maps, so dedup before removing.
        let mut incident: Vec<NodeId> = Vec::new();
        let mut seen: HashSet<NodeId> = HashSet::new();
        if let Some(by_type) = self.out.get(&id) {
            for (ty, targets) in by_type {
                for &tgt in targets {
                    if let Some(&eid) = self.edge_keys.get(&(id, tgt, *ty))
                        && seen.insert(eid)
                    {
                        incident.push(eid);
                    }
                }
            }
        }
        if let Some(by_type) = self.incoming.get(&id) {
            for (ty, sources) in by_type {
                for &src in sources {
                    if let Some(&eid) = self.edge_keys.get(&(src, id, *ty))
                        && seen.insert(eid)
                    {
                        incident.push(eid);
                    }
                }
            }
        }
        self.undo_node(id);
        self.undo_removal_bookkeeping(id);
        for eid in incident {
            self.remove_edge(eid)?;
        }
        if let Some(Node::Concept(removed)) = self.nodes.remove(&id) {
            self.unindex_key(&removed);
        }
        // Issue #30: nothing left to count against; keep the dirty set bounded
        // by the live concepts even while the flush is not draining it.
        self.access_dirty.remove(&id);
        self.temporal_chain.retain(|&x| x != id);
        self.reservations.retain(|r| r.node_id != id);
        self.append_mutation(Mutation::DeleteNode { id });
        self.note_plan_relevant_write(id);
        Ok(())
    }

    /// Remove an edge by id. Missing edge -> `NotFound`.
    pub fn remove_edge(&mut self, id: NodeId) -> Result<(), LamboError> {
        let edge = self
            .edges
            .get(&id)
            .cloned()
            .ok_or_else(|| not_found(format!("edge {id}")))?;
        let key = (edge.source, edge.target, edge.edge_type);
        self.undo_edge(id);
        self.edges.remove(&id);
        self.edge_keys.remove(&key);
        self.remove_adjacency(edge.source, edge.target, edge.edge_type);
        self.append_mutation(Mutation::DeleteEdge { id });
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Read path
    // -----------------------------------------------------------------------

    pub fn session_id(&self) -> &SessionId {
        &self.session_id
    }

    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(&id)
    }

    pub fn edge(&self, id: NodeId) -> Option<&Edge> {
        self.edges.get(&id)
    }

    pub fn edge_between(&self, source: NodeId, target: NodeId, ty: EdgeType) -> Option<&Edge> {
        self.edge_keys
            .get(&(source, target, ty))
            .and_then(|id| self.edges.get(id))
    }

    /// Every edge, in unspecified order. For whole-graph folds that would
    /// otherwise pay `incident_edges` per node (session-level staleness, T4.6);
    /// callers needing determinism sort by `id`.
    pub fn edges(&self) -> impl Iterator<Item = &Edge> {
        self.edges.values()
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Live concepts. Every node is a concept or an interaction, and the
    /// temporal chain contains each interaction exactly once.
    pub(crate) fn concept_count(&self) -> usize {
        self.nodes.len() - self.temporal_chain.len()
    }

    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.edges.is_empty()
    }

    pub fn interactions(&self) -> impl Iterator<Item = &Interaction> {
        self.nodes.values().filter_map(|n| match n {
            Node::Interaction(i) => Some(i),
            _ => None,
        })
    }

    pub fn concepts(&self) -> impl Iterator<Item = &Concept> {
        self.nodes.values().filter_map(|n| match n {
            Node::Concept(c) => Some(c),
            _ => None,
        })
    }

    pub fn temporal_chain(&self) -> &[NodeId] {
        &self.temporal_chain
    }

    /// Out-neighbors (all edge types). Deduplicated; returned in deterministic
    /// (id-ascending) order so callers never see HashMap iteration order.
    pub fn out_neighbors(&self, src: NodeId) -> Vec<NodeId> {
        let mut v: Vec<NodeId> = self
            .out
            .get(&src)
            .map(|by_type| {
                by_type
                    .values()
                    .flatten()
                    .copied()
                    .collect::<HashSet<_>>()
                    .into_iter()
                    .collect()
            })
            .unwrap_or_default();
        v.sort_by_key(|id| id.0);
        v
    }

    pub fn out_neighbors_typed(&self, src: NodeId, ty: EdgeType) -> Vec<NodeId> {
        let mut v: Vec<NodeId> = self
            .out
            .get(&src)
            .and_then(|by_type| by_type.get(&ty))
            .map(|targets| targets.iter().copied().collect())
            .unwrap_or_default();
        v.sort_by_key(|id| id.0);
        v
    }

    /// In-neighbors (all edge types). Deduplicated; deterministic id-ascending order.
    pub fn in_neighbors(&self, tgt: NodeId) -> Vec<NodeId> {
        let mut v: Vec<NodeId> = self
            .incoming
            .get(&tgt)
            .map(|by_type| {
                by_type
                    .values()
                    .flatten()
                    .copied()
                    .collect::<HashSet<_>>()
                    .into_iter()
                    .collect()
            })
            .unwrap_or_default();
        v.sort_by_key(|id| id.0);
        v
    }

    pub fn in_neighbors_typed(&self, tgt: NodeId, ty: EdgeType) -> Vec<NodeId> {
        let mut v: Vec<NodeId> = self
            .incoming
            .get(&tgt)
            .and_then(|by_type| by_type.get(&ty))
            .map(|sources| sources.iter().copied().collect())
            .unwrap_or_default();
        v.sort_by_key(|id| id.0);
        v
    }

    /// Whether `to` is reachable from `from` over `Hierarchical` edges
    /// (`from == to` counts), i.e. whether `from` is `to` or one of its
    /// ancestors. Walks *up* from `to`, so it costs `to`'s ancestors, not
    /// `from`'s descendants: a hierarchy is usually far shallower than it is
    /// wide. Iterative, so a deep one cannot overflow the stack; visits each
    /// node once.
    pub fn hierarchical_path(&self, from: NodeId, to: NodeId) -> bool {
        let mut seen: HashSet<NodeId> = HashSet::new();
        let mut stack = vec![to];
        while let Some(at) = stack.pop() {
            if at == from {
                return true;
            }
            if !seen.insert(at) {
                continue;
            }
            stack.extend(self.hierarchical_parents(at));
        }
        false
    }

    /// `node`'s `Hierarchical` parents, straight off the adjacency index: no
    /// allocation and no sort, in unspecified order (for walks that only ask
    /// whether something is reachable).
    pub(crate) fn hierarchical_parents(&self, node: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.incoming
            .get(&node)
            .and_then(|by_type| by_type.get(&EdgeType::Hierarchical))
            .into_iter()
            .flatten()
            .copied()
    }

    /// All edges incident to `node` (out or in), in id-ascending order.
    ///
    /// Routed through the out/in adjacency index — `O(degree log degree)` for
    /// the sort, never a scan of the edge set (adve-review CONC-1; `remove_node`
    /// already used the index for the same reason). The daemon calls this per
    /// concept in every detector and in `rescore`, so a full `edges.values()`
    /// filter made each pass `O(nodes × edges)` and held the graph lock for
    /// 186–272ms per cycle at 4k concepts. A self-loop appears in both maps, so
    /// edge ids are deduplicated.
    pub fn incident_edges(&self, node: NodeId) -> Vec<&Edge> {
        let mut ids: Vec<NodeId> = Vec::new();
        self.incident_edge_ids_into(node, &mut ids);
        ids.iter().filter_map(|id| self.edges.get(id)).collect()
    }

    /// The ids of [`Graph::incident_edges`], in the same id-ascending order,
    /// written into `ids` (cleared first) so a caller walking every concept
    /// reuses one buffer instead of allocating two vectors per concept (#171
    /// B4: `rescore` runs this for every concept on every graph change).
    /// Resolve each id with [`Graph::edge`].
    pub fn incident_edge_ids_into(&self, node: NodeId, ids: &mut Vec<NodeId>) {
        ids.clear();
        if let Some(by_type) = self.out.get(&node) {
            for (ty, targets) in by_type {
                for &tgt in targets {
                    if let Some(&eid) = self.edge_keys.get(&(node, tgt, *ty)) {
                        ids.push(eid);
                    }
                }
            }
        }
        if let Some(by_type) = self.incoming.get(&node) {
            for (ty, sources) in by_type {
                for &src in sources {
                    if let Some(&eid) = self.edge_keys.get(&(src, node, *ty)) {
                        ids.push(eid);
                    }
                }
            }
        }
        ids.sort_unstable_by_key(|id| id.0);
        ids.dedup();
    }

    // -----------------------------------------------------------------------
    // Internals
    // -----------------------------------------------------------------------

    fn append_mutation(&mut self, m: Mutation) {
        self.epoch += 1;
        self.debug_check_undoable(&m);
        // #60: at the epoch the drained batch will be stamped with, so the
        // flush can clear exactly what it committed.
        self.note_unflushed(&m);
        self.mutation_log.push(m);
    }

    /// Validate and store an edge: session match, endpoints exist, weight sanity,
    /// natural-key dedup with reinforcement. Returns the final stored edge.
    /// Pure state mutation — the caller decides log emission.
    fn record_edge(&mut self, edge: Edge) -> Result<Edge, LamboError> {
        if edge.session_id != self.session_id {
            return Err(invariant(format!(
                "edge {} session {} != graph {}",
                edge.id, edge.session_id, self.session_id
            )));
        }
        if !self.nodes.contains_key(&edge.source) {
            return Err(not_found(format!(
                "edge {} source {}",
                edge.id, edge.source
            )));
        }
        if !self.nodes.contains_key(&edge.target) {
            return Err(not_found(format!(
                "edge {} target {}",
                edge.id, edge.target
            )));
        }
        // Spec §5 edge-type endpoint matrix (adve-review GRAPH-2): the schema
        // deliberately carries no FK on edge endpoints (spec §4 "the writer
        // enforces it") — this is that write gate. A type-invalid edge (e.g.
        // `Semantic` from an interaction) would pollute recall BFS permanently,
        // so it is rejected here, not merely flagged by assert_invariants.
        let src_node = self.nodes.get(&edge.source).expect("source checked above");
        let tgt_node = self.nodes.get(&edge.target).expect("target checked above");
        if let Some(msg) = edge_endpoint_error(edge.edge_type, src_node, tgt_node) {
            return Err(invariant(format!("edge {} {msg}", edge.id)));
        }
        if let Some(other) = self.edges.get(&edge.id) {
            let key = (edge.source, edge.target, edge.edge_type);
            let other_key = (other.source, other.target, other.edge_type);
            if key != other_key {
                return Err(invariant(format!(
                    "edge id {} reused for a different natural key",
                    edge.id
                )));
            }
        }
        let weight = normalize_weight(edge.weight)?;
        let key = (edge.source, edge.target, edge.edge_type);
        if let Some(existing_id) = self.edge_keys.get(&key).copied() {
            // Reinforcement on duplicate natural key (v0.6.0 §5.4 semantics).
            self.undo_edge(existing_id);
            let existing = self
                .edges
                .get_mut(&existing_id)
                .expect("edge_keys consistent");
            existing.weight = (existing.weight + REINFORCE_BUMP).min(MAX_EDGE_WEIGHT);
            existing.reinforcements += 1;
            existing.last_reinforced = edge.last_reinforced;
            // Original id and created_at preserved.
            return Ok(existing.clone());
        }
        let mut edge = edge;
        edge.weight = weight;
        self.undo_edge(edge.id);
        self.edge_keys.insert(key, edge.id);
        self.edges.insert(edge.id, edge.clone());
        self.add_adjacency(edge.source, edge.target, edge.edge_type);
        Ok(edge)
    }

    fn add_adjacency(&mut self, src: NodeId, tgt: NodeId, ty: EdgeType) {
        self.out
            .entry(src)
            .or_default()
            .entry(ty)
            .or_default()
            .insert(tgt);
        self.incoming
            .entry(tgt)
            .or_default()
            .entry(ty)
            .or_default()
            .insert(src);
    }

    fn remove_adjacency(&mut self, src: NodeId, tgt: NodeId, ty: EdgeType) {
        if let Some(by_type) = self.out.get_mut(&src) {
            if let Some(targets) = by_type.get_mut(&ty) {
                targets.remove(&tgt);
                if targets.is_empty() {
                    by_type.remove(&ty);
                }
            }
            if by_type.is_empty() {
                self.out.remove(&src);
            }
        }
        if let Some(by_type) = self.incoming.get_mut(&tgt) {
            if let Some(sources) = by_type.get_mut(&ty) {
                sources.remove(&src);
                if sources.is_empty() {
                    by_type.remove(&ty);
                }
            }
            if by_type.is_empty() {
                self.incoming.remove(&tgt);
            }
        }
    }

    /// DFS over the out-edges of the `kinds` edge types; returns a node on a
    /// back edge. `assert_invariants` runs it twice, over
    /// [`CAUSAL_DEPENDENCY`] and over [`HIERARCHICAL`]: the two acyclicity
    /// conditions the write gates enforce (`closing_edge` and
    /// `reject_closing_edge`). Spec §5.7: "No cycles in `Causal` or
    /// `Dependency`"; `Hierarchical` is separately a DAG. Before #325 it
    /// walked the union of the three, which is stricter than the write gates:
    /// a child citing its own parent (`P -Hierarchical-> C`,
    /// `C -Dependency-> P`) passed both gates and then failed every load.
    /// Modelled in `formal/LamboProofs/Cite.lean` (`LoadOk`,
    /// `written_loadOk`).
    ///
    /// Iterative: an explicit stack replaces recursion, so a deep chain
    /// (~10k+ nodes, plausible for a long record_action-heavy session) cannot
    /// overflow the ~2 MiB worker-thread stack that `load_session`
    /// materializes on. The recursive version SIGABRT'd on load and left the
    /// session permanently unloadable. Three-color semantics (1 = on the
    /// current DFS path, 2 = fully explored).
    fn dfs_cycle(
        &self,
        start: NodeId,
        color: &mut HashMap<NodeId, u8>,
        kinds: &[EdgeType],
    ) -> Option<NodeId> {
        // Stack frames: (node, unexplored out-neighbors, next index to visit).
        let mut stack: Vec<(NodeId, Vec<NodeId>, usize)> = Vec::new();
        color.insert(start, 1); // gray
        stack.push((start, self.cycle_neighbors(start, kinds), 0));
        while let Some(top) = stack.last() {
            let node = top.0;
            let next = top.2;
            if next >= top.1.len() {
                color.insert(node, 2); // black
                stack.pop();
                continue;
            }
            let tgt = top.1[next];
            stack.last_mut().expect("stack non-empty in loop").2 = next + 1;
            match color.get(&tgt).copied().unwrap_or(0) {
                1 => return Some(tgt), // back edge
                2 => continue,
                _ => {
                    color.insert(tgt, 1);
                    stack.push((tgt, self.cycle_neighbors(tgt, kinds), 0));
                }
            }
        }
        None
    }

    /// `node`'s out-neighbors over the `kinds` edge types, in that order.
    fn cycle_neighbors(&self, node: NodeId, kinds: &[EdgeType]) -> Vec<NodeId> {
        kinds
            .iter()
            .flat_map(|ty| self.out_neighbors_typed(node, *ty))
            .collect()
    }
}

/// The edge types of the first acyclicity condition: `closing_edge`'s walk.
const CAUSAL_DEPENDENCY: &[EdgeType] = &[EdgeType::Causal, EdgeType::Dependency];

/// The edge type of the second: `reject_closing_edge`'s walk.
const HIERARCHICAL: &[EdgeType] = &[EdgeType::Hierarchical];

/// Weights must be ≥ 0 and finite (spec §5.7): NaN/±Inf clamp to 0.0, negatives
/// are rejected as invariant violations.
fn normalize_weight(w: f64) -> Result<f64, LamboError> {
    if w < 0.0 {
        return Err(invariant(format!("negative edge weight {w}")));
    }
    Ok(if w.is_finite() { w } else { 0.0 })
}

/// Spec §5 edge-type endpoint matrix (adve-review GRAPH-2): `Temporal` connects
/// interactions, `Derives` connects an interaction to a concept, and the
/// remaining types (`CoOccurrence`/`Causal`/`Dependency`/`Hierarchical`/
/// `Semantic`/`Contradicts`) connect concepts to concepts. Returns a violation message when
/// the endpoints violate the matrix, `None` when legal. The schema carries no FK
/// on endpoints (spec §4: "the writer enforces it") — `record_edge` is that
/// gate and `assert_invariants` the safety net.
fn edge_endpoint_error(edge_type: EdgeType, source: &Node, target: &Node) -> Option<String> {
    let (ok, want) = match edge_type {
        EdgeType::Temporal => (
            matches!(source, Node::Interaction(_)) && matches!(target, Node::Interaction(_)),
            "Interaction -> Interaction",
        ),
        EdgeType::Derives => (
            matches!(source, Node::Interaction(_)) && matches!(target, Node::Concept(_)),
            "Interaction -> Concept",
        ),
        _ => (
            matches!(source, Node::Concept(_)) && matches!(target, Node::Concept(_)),
            "Concept -> Concept",
        ),
    };
    if ok {
        None
    } else {
        Some(format!(
            "{edge_type:?} edge must connect {want} (spec §5) — got source {} / target {}",
            source.id(),
            target.id()
        ))
    }
}

fn invariant(msg: impl Into<String>) -> LamboError {
    LamboError::Store(StoreError::Invariant(msg.into()))
}

fn not_found(msg: String) -> LamboError {
    LamboError::Store(StoreError::NotFound(msg))
}

#[cfg(test)]
mod tests;

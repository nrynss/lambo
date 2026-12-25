//! [`Graph::assert_invariants`]: the single spec §5.7 checker every load,
//! test and debug path calls.
//!
//! The write paths enforce the invariants at write time (the module docs in
//! the root list how); this is the safety net that collects every violation
//! into one error. It reuses the root's private helpers (`edge_endpoint_error`,
//! the cycle DFS), so the write gate and the checker cannot drift apart.

use std::collections::{HashMap, HashSet};

use super::{edge_endpoint_error, invariant, Graph};
use crate::graph::canonical::ordered_stems;
use crate::types::{Concept, ConceptType, EdgeType, LamboError, Node, NodeId};

impl Graph {
    /// Verify every §5.7 invariant, collecting all violations into one error:
    /// session consistency, edge endpoints, natural-key uniqueness, one
    /// concept per canonical key and word order (#375), no concept on the
    /// re-key placeholder of another (#374), finite non-negative weights, the
    /// temporal chain, Derives coverage, and acyclicity of
    /// `Causal ∪ Dependency` and, separately, of `Hierarchical`. `Ok(())`
    /// when the graph is well-formed.
    pub fn assert_invariants(&self) -> Result<(), LamboError> {
        let mut v: Vec<String> = Vec::new();
        for (key, name) in &self.names {
            if name.session_id != self.session_id
                || key != &name.name_key
                || super::names::name_key(&name.name).as_ref().ok() != Some(key)
                || matches!(self.node(name.node_id), Some(Node::Interaction(_)))
                || self.retired_alias(name.node_id).is_some()
                || self
                    .concepts()
                    .any(|c| c.lookup_key() == *key && c.id != name.node_id)
            {
                v.push(format!("invalid durable name binding for {}", name.node_id));
            }
        }
        for retired in self.retired_aliases.values() {
            if retired.session_id != self.session_id
                || retired.concept.session_id != self.session_id
                || retired.concept.id == retired.target
                || self.node(retired.concept.id).is_some()
            {
                v.push(format!("invalid retired alias {}", retired.concept.id));
            }
        }

        for n in self.nodes.values() {
            if n.session_id() != &self.session_id {
                v.push(format!(
                    "node {} session {} != graph {}",
                    n.id(),
                    n.session_id(),
                    self.session_id
                ));
            }
            if let Node::Concept(c) = n
                && let Some(vector) = &c.embedding
            {
                match &self.embedding {
                    Some(contract)
                        if vector.len() == contract.dim && vector.iter().all(|x| x.is_finite()) => {
                    }
                    Some(contract) => v.push(format!(
                        "concept {} vector invalid for embedding contract width {}",
                        c.id, contract.dim
                    )),
                    None => v.push(format!(
                        "concept {} carries a vector without an embedding contract",
                        c.id
                    )),
                }
            }
        }

        for e in self.edges.values() {
            if e.session_id != self.session_id {
                v.push(format!(
                    "edge {} session {} != graph {}",
                    e.id, e.session_id, self.session_id
                ));
            }
            if !self.nodes.contains_key(&e.source) {
                v.push(format!("edge {} source {} missing", e.id, e.source));
            }
            if !self.nodes.contains_key(&e.target) {
                v.push(format!("edge {} target {} missing", e.id, e.target));
            }
            // GRAPH-2: endpoint-type matrix (spec §5) — assert_invariants is the
            // safety net; record_edge rejects the class at the write gate, this
            // arm catches any graph that got into that state another way.
            if let (Some(s), Some(t)) = (self.nodes.get(&e.source), self.nodes.get(&e.target))
                && let Some(msg) = edge_endpoint_error(e.edge_type, s, t)
            {
                v.push(format!("edge {} {msg}", e.id));
            }
            let w = e.weight;
            if !w.is_finite() || w < 0.0 {
                v.push(format!("edge {} weight {w} not finite and >= 0", e.id));
            }
        }

        if let Some(drift) = self.key_index_drift() {
            v.push(drift);
        }

        if self.edge_keys.len() != self.edges.len() {
            v.push(format!(
                "natural-key index has {} entries for {} edges",
                self.edge_keys.len(),
                self.edges.len()
            ));
        }
        for ((s, t, ty), id) in &self.edge_keys {
            match self.edges.get(id) {
                Some(e) if e.source == *s && e.target == *t && e.edge_type == *ty => {}
                _ => v.push(format!(
                    "natural-key index entry {s}->{t} {ty:?} inconsistent"
                )),
            }
        }

        // Temporal chain: set equality with interaction nodes, link consistency,
        // exactly one Temporal predecessor per non-first interaction.
        // Convention: Temporal edges point back in time (source = newer, target =
        // previous — matches `scripts/gen-fixtures.py`), so each non-first
        // interaction carries exactly one outbound Temporal edge to its predecessor.
        let chain_set: HashSet<NodeId> = self.temporal_chain.iter().copied().collect();
        let interaction_ids: HashSet<NodeId> = self
            .nodes
            .iter()
            .filter_map(|(id, n)| match n {
                Node::Interaction(_) => Some(*id),
                _ => None,
            })
            .collect();
        if chain_set != interaction_ids {
            v.push("temporal chain does not cover exactly the interaction nodes".into());
        }
        for (pos, &id) in self.temporal_chain.iter().enumerate() {
            let inter = match self.nodes.get(&id) {
                Some(Node::Interaction(i)) => i,
                _ => {
                    v.push(format!("chain entry {id} is not an interaction"));
                    continue;
                }
            };
            let expected_prev = if pos == 0 {
                None
            } else {
                Some(self.temporal_chain[pos - 1])
            };
            if inter.previous_id != expected_prev {
                v.push(format!(
                    "interaction {} previous {:?} != chain position {}",
                    id, inter.previous_id, pos
                ));
            }
            let temporal_out = self.out_neighbors_typed(id, EdgeType::Temporal);
            let want = if pos == 0 { 0 } else { 1 };
            if temporal_out.len() != want {
                v.push(format!(
                    "interaction {} has {} Temporal out-edges (want {want})",
                    id,
                    temporal_out.len()
                ));
            }
            if pos > 0 && !temporal_out.contains(&self.temporal_chain[pos - 1]) {
                v.push(format!(
                    "interaction {} Temporal out-edge does not target the chain predecessor",
                    id
                ));
            }
        }

        // Derives: every concept has >= 1 inbound Derives from an interaction.
        for c in self.concepts() {
            let derives = self.in_neighbors_typed(c.id, EdgeType::Derives);
            if derives.is_empty() {
                v.push(format!("concept {} has no Derives edge", c.id));
            }
            for src in derives {
                if !matches!(self.nodes.get(&src), Some(Node::Interaction(_))) {
                    v.push(format!(
                        "concept {} Derives source {src} is not an interaction",
                        c.id
                    ));
                }
            }
        }

        // An action key says what its row's content says (#385, Lean
        // `Statement.ActionRowsOk`): it is on a Resource, and its order half
        // is the word order of the content. The check below reads word order
        // from the content and the stores' unique index reads the key, so a
        // key that said otherwise could pass one and break the other.
        for c in self.concepts() {
            if let Some(wrong) = crate::graph::stored_key::action_key_error(c) {
                v.push(wrong);
            }
        }

        // The placeholder of another concept is no key a write gives. The
        // re-key leaves such a session as it was (`Blocked::PlaceholderTaken`),
        // so its other keys can be those of an older rule, which no other
        // check sees (#374).
        for c in self.concepts() {
            if let Some(owner) = crate::store::rekey::placeholder_owner(c.lookup_key())
                && self
                    .concepts()
                    .any(|other| other.id != c.id && other.id.to_string() == owner)
            {
                v.push(format!(
                    "concept {} is stored under the re-key placeholder of concept {owner}, and \
                     the re-key leaves such a session as it was. Stop every process on the \
                     store and run `lambo provision --rekey`; its report gives the statement \
                     that ends this",
                    c.id
                ));
            }
        }

        // One concept per canonical key and word order (#375, Lean
        // `Statement.LoadOk`): among the non-Observations under one lookup
        // key, no two are labels and no two have the same word order. An
        // action counts under the canonical key of its text and is not a
        // label (#385). Observations are exempt: demote creates
        // context-overflow duplicates by design (spec errata 2026-08-11 /
        // muse-spark M1-M2). A key held once, the usual case, costs no
        // tokenizing.
        let mut by_key: HashMap<&str, Vec<&Concept>> = HashMap::new();
        for c in self
            .concepts()
            .filter(|c| c.concept_type != ConceptType::Observation)
        {
            by_key.entry(c.lookup_key()).or_default().push(c);
        }
        let mut shared: Vec<(&str, Vec<&Concept>)> = by_key
            .into_iter()
            .filter(|(_, group)| group.len() > 1)
            .collect();
        shared.sort_by_key(|(key, _)| *key);
        for (key, mut group) in shared {
            group.sort_by_key(|c| c.id.0);
            let orders: Vec<Vec<String>> =
                group.iter().map(|c| ordered_stems(&c.content)).collect();
            for (a, first) in group.iter().enumerate() {
                for (b, second) in group.iter().enumerate().skip(a + 1) {
                    let both_labels = first.is_label() && second.is_label();
                    if both_labels || orders[a] == orders[b] {
                        v.push(format!(
                            "concepts {} and {} share canonical_key {key:?} and {} (one \
                             concept per key and word order, #375; Observations exempt){}",
                            first.id,
                            second.id,
                            if both_labels {
                                "are both labels"
                            } else {
                                "have the same word order"
                            },
                            // A build that does not read action keys misses
                            // the action and writes its text again (#385),
                            // and one that reads a final full stop finds
                            // another word order (#374). The re-key sets one
                            // of the two aside.
                            if first.is_action() != second.is_action() {
                                "; only one of them has an action key, so lambo 0.17.0 or \
                                 earlier wrote to this session after a newer version did. \
                                 Stop every process on the store and run `lambo provision \
                                 --rekey`, which sets one of the two aside"
                            } else {
                                ". Stop every process on the store and run `lambo provision \
                                 --rekey`, which sets one of the two aside"
                            }
                        ));
                    }
                }
            }
        }

        // Acyclicity, as two separate conditions (#325): `Causal ∪ Dependency`
        // (write-time rejection is `closing_edge`'s BFS) and `Hierarchical`
        // (`reject_closing_edge`). A cycle mixing the kinds is allowed, as the
        // write gates allow it.
        for (kinds, label) in [
            (super::CAUSAL_DEPENDENCY, "Causal/Dependency"),
            (super::HIERARCHICAL, "Hierarchical"),
        ] {
            let mut color: HashMap<NodeId, u8> = HashMap::new();
            for n in self.nodes.keys() {
                if color.get(n).copied().unwrap_or(0) == 0
                    && let Some(back) = self.dfs_cycle(*n, &mut color, kinds)
                {
                    v.push(format!("{label} cycle detected through {back}"));
                    break;
                }
            }
        }

        if v.is_empty() {
            Ok(())
        } else {
            Err(invariant(v.join("; ")))
        }
    }
}

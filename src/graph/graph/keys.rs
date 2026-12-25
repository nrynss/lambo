//! The canonical-key index (#102): every non-`Observation` concept, by the
//! key it is looked up under ([`Concept::lookup_key`]), smallest id first.
//! That is its `canonical_key`, except for an action (#385), which is filed
//! under the canonical key of its text and not under its stored key, so a
//! lookup by text finds it.
//!
//! Before it, [`crate::graph::canonical::canonicalize`] and
//! [`Graph::insert_concept`]'s canonical-key gate each scanned every node, so
//! a hybrid commit (which canonicalizes each item again under the write lock)
//! paid `O(session size)` per item while holding the lock. The index answers
//! both in `O(1)`.
//!
//! It holds exactly the concepts those two scans considered: `Observation`s
//! are left out because canonicalization never matches a stored one (GRAPH-1)
//! and the insert gate exempts them (spec errata 2026-08-11). The ids under
//! one key are kept sorted by their UUID.
//!
//! A key can hold several ids (#375). Two concepts are one concept only when
//! [`same_concept`] holds: equal keys and, unless both are labels (an
//! `Entity`, or a `Resource` that is not an action), equal word order. So one
//! key may carry several statements and actions in different word orders,
//! and beside them at most one label, whose word order is not that of any
//! of them. What it never carries is two
//! labels, or two concepts with one word order: `insert_concept`'s gate
//! refuses the second, and so does a load, since [`Graph::from_snapshot`]
//! runs `assert_invariants` (which checks the same rule) before it returns.
//! [`Graph::match_concept`] is the lookup that applies the rule, and it
//! refuses to choose between such a label and a statement in the text's own
//! order (#403);
//! `Graph::concept_by_key` reads the key alone and is right only where the
//! key can hold one concept (a repository-scoped Resource key); it is
//! crate-private.
//!
//! Maintained wherever a concept enters or leaves `nodes`: `insert_concept`,
//! `remove_node`, `from_snapshot` and a transaction rollback. Every other
//! write to a concept (status, counters, vectors) leaves its key and type
//! alone. RAM-only and derived, so it is never snapshotted; it is checked by
//! [`Graph::assert_invariants`].

use std::collections::HashSet;

use super::Graph;
use crate::graph::canonical::{is_label, ordered_stems, same_concept, TextKind};
use crate::types::{Concept, ConceptType, Node, NodeId};

/// What [`Graph::match_concept`] answers (#403).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConceptMatch<T = NodeId> {
    /// The text is a new concept.
    None,
    /// The text is this concept.
    One(T),
    /// A label text matches two concepts, and the write is refused.
    Ambiguous {
        /// The label with the text's key, in another word order.
        label: T,
        /// The statement in the text's word order.
        statement: T,
    },
}

impl<T: PartialEq> ConceptMatch<T> {
    /// The answer from the two legs: `exact`, the concept with the text's
    /// key and word order, and `label`, the label with its key (asked only
    /// for a label text). Two different concepts are ambiguous. `T` is a
    /// node id, or the dry run's `End` where a call's planned concepts
    /// count too.
    pub(crate) fn of(exact: Option<T>, label: Option<T>) -> Self {
        match (exact, label) {
            (Some(statement), Some(label)) if statement != label => {
                ConceptMatch::Ambiguous { label, statement }
            }
            (Some(one), _) | (None, Some(one)) => ConceptMatch::One(one),
            (None, None) => ConceptMatch::None,
        }
    }
}

impl Graph {
    /// The first non-`Observation` concept carrying `key`, by id, whatever
    /// its type or word order. Exact for a key only one concept can hold (a
    /// repository-scoped Resource key), which is all the crate asks it
    /// outside tests; for a text, [`Graph::match_concept`] applies the
    /// word-order rule (#375). Crate-private since #375 for that reason: a
    /// text key may hold several statements, and the first by id is not
    /// "the concept with this key".
    pub(crate) fn concept_by_key(&self, key: &str) -> Option<NodeId> {
        self.concept_keys
            .get(key)
            .and_then(|ids| ids.first())
            .copied()
    }

    /// Every non-`Observation` concept carrying `key`, lowest id first.
    /// Several statements in different word orders may share a key (#375),
    /// so a caller that needs one concept filters these with
    /// [`same_concept`].
    pub(crate) fn concepts_by_key(&self, key: &str) -> &[NodeId] {
        self.concept_keys.get(key).map_or(&[], Vec::as_slice)
    }

    /// Which concept a text of type `kind`, canonical key `key` and order
    /// sequence `order` ([`ordered_stems`]) is (#375, #403), among the
    /// non-`Observation` concepts and the concepts this call created
    /// (`created_this_call`). Three answers ([`ConceptMatch`]):
    ///
    /// * **One**: the concept with this key and this word order; or, for a
    ///   label, the label with this key when no concept has this word order.
    /// * **Ambiguous**, for a label only: a statement in the text's word
    ///   order **and** a label with its key in another order. Neither is
    ///   chosen, whatever their ids (#403). Before, the statement won, so a
    ///   label text that had been the stored label became the statement as
    ///   soon as one was written, and a write's edges moved with it.
    /// * **None**: the text is a new concept.
    ///
    /// A sentence never matches a concept in another order and is never
    /// ambiguous. `kind` decides only whether the label leg is asked: the
    /// first leg matches a concept of any type.
    ///
    /// Storing more concepts therefore turns `None` into `One` and `One`
    /// into `Ambiguous`, and never one concept into another, with the
    /// exceptions the reference docs list (an Observation of the text's own
    /// call, a legacy synonym row, an inferred path under a repository
    /// scope, and a concept's removal).
    ///
    /// `created_this_call` is how an `Observation` the call created is found:
    /// the index leaves Observations out, so they are looked up there. It
    /// must hold only nodes the call **created**, never ones it matched. A
    /// stored Observation reached through its durable name would otherwise
    /// become matchable by its own text, and the one-concept-per-key-and-order
    /// invariant over the call would no longer follow from the load check
    /// (Lean `Statement.call_holds_created_only`).
    ///
    /// On a graph that passes [`Graph::assert_invariants`] each leg has at
    /// most one candidate, so the answer does not depend on ids or on
    /// iteration order (Lean `Statement.matchText`, `Statement.matched_iff`,
    /// `Statement.label_ambiguous_iff`). The lowest id is taken only so a graph
    /// that broke the invariant still answers the same way twice.
    pub fn match_concept(
        &self,
        kind: impl Into<TextKind>,
        key: &str,
        order: &[String],
        created_this_call: &HashSet<NodeId>,
    ) -> ConceptMatch {
        let exact = self.match_exact(key, order, created_this_call);
        let label = is_label(kind).then(|| self.match_label(key)).flatten();
        ConceptMatch::of(exact, label)
    }

    /// The first leg of [`Graph::match_concept`]: the concept, of any type,
    /// with this key and this word order, among the non-`Observation`
    /// concepts and the Observations in `created_this_call`. On its own for
    /// the write path's dry run (`plan_ends`), which interleaves it with the
    /// concepts a call has only planned.
    pub(crate) fn match_exact(
        &self,
        key: &str,
        order: &[String],
        created_this_call: &HashSet<NodeId>,
    ) -> Option<NodeId> {
        let concept = |id: &NodeId| match self.nodes.get(id) {
            Some(Node::Concept(c)) => Some(c),
            _ => None,
        };
        let exact = |c: &&Concept| ordered_stems(&c.content).as_slice() == order;
        if let Some(c) = self
            .concepts_by_key(key)
            .iter()
            .filter_map(concept)
            .find(exact)
        {
            return Some(c.id);
        }
        // Observations the call created: not in the index, so read from the
        // set. A non-Observation it created is in the index already.
        created_this_call
            .iter()
            .filter_map(concept)
            .filter(|c| c.concept_type == ConceptType::Observation && c.lookup_key() == key)
            .filter(exact)
            .min_by_key(|c| c.id.0)
            .map(|c| c.id)
    }

    /// The fallback leg of [`Graph::match_concept`], for a label: the label
    /// (an `Entity`, or a `Resource` that is not an action) with this key,
    /// in any word order.
    pub(crate) fn match_label(&self, key: &str) -> Option<NodeId> {
        self.concepts_by_key(key)
            .iter()
            .filter_map(|id| match self.nodes.get(id) {
                Some(Node::Concept(c)) => Some(c),
                _ => None,
            })
            .find(|c| c.is_label())
            .map(|c| c.id)
    }

    /// A non-`Observation` concept other than `c` that is the same concept
    /// as `c` ([`same_concept`]): the insert gate's question (#375).
    pub(super) fn same_concept_other_than(&self, c: &Concept) -> Option<NodeId> {
        let others = self.concept_keys.get(c.lookup_key())?;
        if others.iter().all(|id| *id == c.id) {
            return None;
        }
        let order = ordered_stems(&c.content);
        others
            .iter()
            .filter(|id| **id != c.id)
            .filter_map(|id| match self.nodes.get(id) {
                Some(Node::Concept(other)) => Some(other),
                _ => None,
            })
            .find(|other| same_concept(c.text_kind(), c.lookup_key(), &order, other))
            .map(|other| other.id)
    }

    /// Add `c` to the index (a no-op for an `Observation`).
    pub(super) fn index_key(&mut self, c: &Concept) {
        if c.concept_type == ConceptType::Observation {
            return;
        }
        let ids = self
            .concept_keys
            .entry(c.lookup_key().to_string())
            .or_default();
        if let Err(at) = ids.binary_search_by(|probe| probe.0.cmp(&c.id.0)) {
            ids.insert(at, c.id);
        }
    }

    /// Remove `c` from the index (a no-op for an `Observation`).
    pub(super) fn unindex_key(&mut self, c: &Concept) {
        if c.concept_type == ConceptType::Observation {
            return;
        }
        if let Some(ids) = self.concept_keys.get_mut(c.lookup_key()) {
            ids.retain(|id| *id != c.id);
            if ids.is_empty() {
                self.concept_keys.remove(c.lookup_key());
            }
        }
    }

    /// The index rebuilt from `nodes`, for [`Graph::assert_invariants`].
    pub(super) fn key_index_drift(&self) -> Option<String> {
        let mut expected: std::collections::HashMap<&str, Vec<NodeId>> =
            std::collections::HashMap::new();
        for c in self.concepts() {
            if c.concept_type != ConceptType::Observation {
                expected.entry(c.lookup_key()).or_default().push(c.id);
            }
        }
        for ids in expected.values_mut() {
            ids.sort_by_key(|id| id.0);
        }
        let same = expected.len() == self.concept_keys.len()
            && expected
                .iter()
                .all(|(key, ids)| self.concept_keys.get(*key) == Some(ids));
        (!same).then(|| {
            format!(
                "canonical-key index holds {} keys but the concepts carry {}",
                self.concept_keys.len(),
                expected.len()
            )
        })
    }
}

//! The dry run of a derive's identities (#375): which concept each declared
//! concept and each `parent_of` end is, before anything is written.
//!
//! Two statements with the same words in another order are two concepts, so
//! a canonical key no longer names one concept, and the checks that run
//! before a write (reflexive pairs, the single `Hierarchical` parent, the
//! cycle walk, one name for one concept) cannot compare keys. They compare
//! [`End`]s from one shared dry run, [`plan_ends`], instead.
//!
//! The dry run walks the call in write order (declared concepts, then each
//! pair's parent and child) and asks what the commit will ask at that point
//! ([`canonicalize_in_call`]): the durable name first, with its word-order
//! rule, then the concept with the text's key and word order, then, for a
//! label, the label with its key. Where the commit looks at the graph with
//! the call's earlier concepts written into it, the dry run looks at the
//! graph plus the concepts it has planned so far. So it runs once per ack,
//! for every call and both strategies, and the commit reaches the same
//! answers on an unchanged graph (Lean `Statement.matchOrCreate`,
//! `Statement.created_match_iff`).
//!
//! The name leg reads the graph alone, never the planned concepts: a text
//! that reaches a name is the name's target or is refused, and is never a
//! planned concept (`Statement.named_answer_stable`).
//!
//! [`canonicalize_in_call`]: crate::graph::canonical::canonicalize_in_call

use std::collections::{HashMap, HashSet};

use super::ParentOf;
use crate::graph::canonical::{is_label, name_leg, ordered_stems, text_key, CanonicalizeResult};
use crate::graph::Graph;
use crate::types::{ConceptType, LamboError, NodeId};

/// What one text of a call is: a concept the graph holds, or one the call
/// will create, by its index in [`CallPlan::new`].
///
/// Not a canonical key. Two reversed statements share a key and are two
/// ends, and an `Entity` can be the same end as a `Logic` written in its
/// words while another `Entity` with that key is not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum End {
    Node(NodeId),
    New(usize),
}

impl End {
    /// The stored concept, when the end is one.
    pub(crate) fn node(self) -> Option<NodeId> {
        match self {
            End::Node(id) => Some(id),
            End::New(_) => None,
        }
    }
}

/// One text's planned identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PlannedEnd {
    pub(crate) end: End,
    /// The canonical key the write will carry or match: the text's own
    /// (through its synonym, or its scoped key), or, when a durable name
    /// answered, the name's target's.
    pub(crate) key: String,
    /// Whether a durable name answered (and took the text).
    pub(crate) named: bool,
}

/// A concept the call will create.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PlannedNew<'a> {
    /// The first spelling, which is the content the concept is created with.
    pub(crate) content: &'a str,
    pub(crate) kind: ConceptType,
    pub(crate) key: String,
    /// [`ordered_stems`] of `content`.
    order: Vec<String>,
    /// Whether a declared concept creates it (`false`: a `parent_of` end the
    /// call does not declare).
    pub(crate) declared: bool,
}

/// [`plan_ends`]' answer for one call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CallPlan<'a> {
    /// One per entry of the call's `concepts`, in order. A content listed
    /// twice takes its first entry's end, as the write skips the repeat.
    pub(crate) concepts: Vec<PlannedEnd>,
    /// One `[parent, child]` per `parent_of` pair, in order.
    pub(crate) pairs: Vec<[PlannedEnd; 2]>,
    /// The concepts the call will create, in creation order.
    pub(crate) new: Vec<PlannedNew<'a>>,
}

impl CallPlan<'_> {
    /// The planned end of the declared concept `content` (its first entry).
    pub(crate) fn concept(
        &self,
        concepts: &[(&str, ConceptType)],
        content: &str,
    ) -> Option<&PlannedEnd> {
        concepts
            .iter()
            .position(|(c, _)| *c == content)
            .and_then(|i| self.concepts.get(i))
    }
}

/// Plan a call against `graph`: see the module docs. Read-only.
///
/// Errors are the ones the commit's lookups would return: a sentence that
/// reaches a durable name in another word order
/// ([`crate::types::ReferenceRefusalKind::NameOrder`]), a name whose target
/// is gone, an ambiguous inferred `parent_of` end. Empty keys are not
/// refused here: each strategy's pre-pass words that refusal itself, from
/// [`PlannedEnd::key`].
pub(crate) fn plan_ends<'a>(
    graph: &Graph,
    concepts: &[(&'a str, ConceptType)],
    parent_of: &ParentOf<'a>,
) -> Result<CallPlan<'a>, LamboError> {
    let mut new: Vec<PlannedNew<'a>> = Vec::new();
    let mut first: HashMap<&str, usize> = HashMap::with_capacity(concepts.len());
    let mut planned: Vec<PlannedEnd> = Vec::with_capacity(concepts.len());
    for &(content, kind) in concepts {
        if let Some(&at) = first.get(content) {
            let repeat = planned[at].clone();
            planned.push(repeat);
            continue;
        }
        let scoped = parent_of.concept_identity(content, kind, concepts, graph)?;
        let end = plan_one(graph, &mut new, content, kind, scoped, true)?;
        first.insert(content, planned.len());
        planned.push(end);
    }
    let mut pairs: Vec<[PlannedEnd; 2]> = Vec::with_capacity(parent_of.pairs().len());
    for &(parent, child) in parent_of.pairs() {
        let (kind, scoped) = parent_of.identity(parent, None, concepts, graph)?;
        let p = plan_one(graph, &mut new, parent, kind, scoped, false)?;
        let (kind, scoped) = parent_of.identity(child, None, concepts, graph)?;
        let c = plan_one(graph, &mut new, child, kind, scoped, false)?;
        pairs.push([p, c]);
    }
    Ok(CallPlan {
        concepts: planned,
        pairs,
        new,
    })
}

/// One lookup of the dry run, the mirror of
/// [`crate::graph::resource::canonicalize_keyed`] over the graph plus the
/// concepts planned so far; a text that is none of them is planned.
fn plan_one<'a>(
    graph: &Graph,
    new: &mut Vec<PlannedNew<'a>>,
    content: &'a str,
    kind: ConceptType,
    scoped_key: Option<String>,
    declared: bool,
) -> Result<PlannedEnd, LamboError> {
    let unnamed = |end: End, key: String| PlannedEnd {
        end,
        key,
        named: false,
    };
    if let Some(key) = scoped_key {
        // A scoped key is exact: one path Resource, no name, no word order.
        if let Some(node) = graph.concept_by_key(&key) {
            return Ok(unnamed(End::Node(node), key));
        }
        if let Some(at) = new.iter().position(|p| p.key == key) {
            return Ok(unnamed(End::New(at), key));
        }
        new.push(PlannedNew {
            content,
            kind,
            key: key.clone(),
            order: Vec::new(),
            declared,
        });
        return Ok(unnamed(End::New(new.len() - 1), key));
    }
    if let Some(CanonicalizeResult::Matched { key, node }) = name_leg(content, kind, graph)? {
        return Ok(PlannedEnd {
            end: End::Node(node),
            key,
            named: true,
        });
    }
    let key = text_key(content, graph);
    let order = ordered_stems(content);
    // The legs of `Graph::match_concept`, each over the stored concepts and
    // then the planned ones, which the commit will have written by the time
    // it asks. A stored and a planned concept never answer the same leg: the
    // planned one would have matched the stored one. The exact leg comes
    // first across both, so a label prefers a statement the call plans in
    // its own words to a stored label in another order
    // (`Statement.label_fallback_not_stable`).
    let nothing_created = HashSet::new();
    let found = graph
        .match_exact(&key, &order, &nothing_created)
        .map(End::Node)
        .or_else(|| {
            new.iter()
                .position(|p| p.key == key && p.order == order)
                .map(End::New)
        })
        .or_else(|| {
            is_label(kind)
                .then(|| {
                    graph.match_label(&key).map(End::Node).or_else(|| {
                        new.iter()
                            .position(|p| p.key == key && is_label(p.kind))
                            .map(End::New)
                    })
                })
                .flatten()
        });
    if let Some(end) = found {
        return Ok(unnamed(end, key));
    }
    new.push(PlannedNew {
        content,
        kind,
        key: key.clone(),
        order,
        declared,
    });
    Ok(unnamed(End::New(new.len() - 1), key))
}

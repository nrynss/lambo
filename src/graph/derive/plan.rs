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
//! graph plus the concepts it has planned so far, for the lookup and for the
//! identity a path-like `parent_of` end takes under a repository scope
//! ([`infer_in_call`]). So it runs once per ack, for every call and both
//! strategies, and the commit reaches the same answers on an unchanged graph
//! (Lean `Statement.matchOrCreate`, `Statement.created_match_iff`; the
//! repository scope is not modelled).
//!
//! **Ambiguous label texts (#403).** A label text that matches both a
//! statement in its own word order and a label with its key in another
//! order is refused, here as in [`Graph::match_concept`], with the call's
//! planned concepts counted beside the stored ones. The walk asks each text
//! when it reaches it, so [`plan_ends`] ends by asking every label text
//! again, against the graph plus **everything** the call plans: a text that
//! is one concept when it is reached and ambiguous once a later entry has
//! been created is refused too, whatever the order of the entries. The
//! check compares keys and word orders, never the texts as written, so
//! `User schema` as an `Entity` and `user schema` as a `Logic` are judged
//! like one spelling under two types. One spelling under two types is
//! planned once per type, and refused unless both are one concept.
//!
//! The name leg reads the graph alone, never the planned concepts: a text
//! that reaches a name is the name's target or is refused, and is never a
//! planned concept (`Statement.named_answer_stable`).
//!
//! [`canonicalize_in_call`]: crate::graph::canonical::canonicalize_in_call

use std::collections::{HashMap, HashSet};

use super::ParentOf;
use crate::graph::canonical::{is_label, name_leg, ordered_stems, text_key, CanonicalizeResult};
use crate::graph::resource::{infer_from, is_scoped_key, Inferred};
use crate::graph::{ConceptMatch, Graph};
use crate::types::{ConceptType, LamboError, Node, NodeId, ReferenceRefusalKind, TextMatch};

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
    /// twice takes its first entry's end, as the write skips the repeat;
    /// [`plan_ends`] has refused the call if the repeat, under another
    /// type, would be another concept.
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
/// ([`ReferenceRefusalKind::NameOrder`]), a name whose target is gone, an
/// ambiguous inferred `parent_of` end, a label text that matches two
/// concepts ([`ReferenceRefusalKind::AmbiguousText`]) and one text listed
/// under two types that are not one concept
/// ([`ReferenceRefusalKind::TypedTwice`]). Empty keys are not refused here:
/// each strategy's pre-pass words that refusal itself, from
/// [`PlannedEnd::key`].
pub(crate) fn plan_ends<'a>(
    graph: &Graph,
    concepts: &[(&'a str, ConceptType)],
    parent_of: &ParentOf<'a>,
) -> Result<CallPlan<'a>, LamboError> {
    let mut new: Vec<PlannedNew<'a>> = Vec::new();
    let mut first: HashMap<&str, (usize, ConceptType)> = HashMap::with_capacity(concepts.len());
    let mut planned: Vec<PlannedEnd> = Vec::with_capacity(concepts.len());
    // Every label text the walk looked up by its text, for the last check.
    let mut labels: Vec<LabelText<'a>> = Vec::new();
    for &(content, kind) in concepts {
        if let Some(&(at, first_kind)) = first.get(content) {
            if kind != first_kind {
                // The same text under another type (#403): planned as that
                // type, and it must be the concept its first entry is. The
                // write skips the repeat, so anything else would lose it
                // (a `Logic` folded into a stored label in another order,
                // or dropped beside a repository path).
                let (_, scoped) = parent_of.identity(content, Some(kind), concepts, graph, &new)?;
                let end = plan_one(graph, &mut new, &mut labels, content, kind, scoped, true)?;
                if end.end != planned[at].end {
                    return Err(crate::surface::resolve::refusal(
                        crate::types::ReferenceField::ConceptText,
                        None,
                        content,
                        ReferenceRefusalKind::TypedTwice {
                            first: first_kind,
                            second: kind,
                        },
                    ));
                }
            }
            let repeat = planned[at].clone();
            planned.push(repeat);
            continue;
        }
        let (_, scoped) = parent_of.identity(content, Some(kind), concepts, graph, &new)?;
        let end = plan_one(graph, &mut new, &mut labels, content, kind, scoped, true)?;
        first.insert(content, (planned.len(), kind));
        planned.push(end);
    }
    let mut pairs: Vec<[PlannedEnd; 2]> = Vec::with_capacity(parent_of.pairs().len());
    for &(parent, child) in parent_of.pairs() {
        let (kind, scoped) = parent_of.identity(parent, None, concepts, graph, &new)?;
        let p = plan_one(graph, &mut new, &mut labels, parent, kind, scoped, false)?;
        let (kind, scoped) = parent_of.identity(child, None, concepts, graph, &new)?;
        let c = plan_one(graph, &mut new, &mut labels, child, kind, scoped, false)?;
        pairs.push([p, c]);
    }
    // Every label text again, against the graph plus everything the call
    // plans (#403; see the module docs).
    for label in &labels {
        let again = match_in_call(graph, &new, label.kind, &label.key, &label.order, |_| true);
        refuse_ambiguous(graph, &new, label.content, again)?;
    }
    Ok(CallPlan {
        concepts: planned,
        pairs,
        new,
    })
}

/// A label text the dry run looked up by its text (no scoped key, no durable
/// name), kept for [`plan_ends`]' last check.
struct LabelText<'a> {
    content: &'a str,
    kind: ConceptType,
    key: String,
    order: Vec<String>,
}

/// One lookup of the dry run, the mirror of
/// [`crate::graph::resource::canonicalize_keyed`] over the graph plus the
/// concepts planned so far; a text that is none of them is planned.
fn plan_one<'a>(
    graph: &Graph,
    new: &mut Vec<PlannedNew<'a>>,
    labels: &mut Vec<LabelText<'a>>,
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
    let found = match_in_call(graph, new, kind, &key, &order, |_| true);
    if is_label(kind) {
        labels.push(LabelText {
            content,
            kind,
            key: key.clone(),
            order: order.clone(),
        });
    }
    if let Some(end) = refuse_ambiguous(graph, new, content, found)? {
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

/// The two legs of [`Graph::match_concept`] over the graph plus the concepts
/// planned so far that `sees` admits: the concept with this key and word
/// order, and the label with this key.
///
/// Each leg looks at the stored concepts and then the planned ones, which
/// the commit will have written by the time it asks. A stored and a planned
/// concept never answer the same leg: the planned one would have matched the
/// stored one.
fn legs(
    graph: &Graph,
    new: &[PlannedNew<'_>],
    key: &str,
    order: &[String],
    sees: impl Fn(&PlannedNew<'_>) -> bool,
) -> (Option<End>, Option<End>) {
    // A scoped key is never a text's key, so no scoped path answers here.
    debug_assert!(!is_scoped_key(key));
    let planned = |is: &dyn Fn(&PlannedNew<'_>) -> bool| {
        new.iter()
            .position(|p| p.key == key && sees(p) && is(p))
            .map(End::New)
    };
    let exact = graph
        .match_exact(key, order, &HashSet::new())
        .map(End::Node)
        .or_else(|| planned(&|p| p.order == order));
    let label = graph
        .match_label(key)
        .map(End::Node)
        .or_else(|| planned(&|p| is_label(p.kind)));
    (exact, label)
}

/// [`Graph::match_concept`] over the graph plus the concepts planned so far
/// that `sees` admits (#375, #403): the concept in the text's word order;
/// for a label with none, the label with its key; and for a label with
/// both, ambiguous, where it used to take the statement
/// (`Statement.label_fallback_not_stable`).
fn match_in_call(
    graph: &Graph,
    new: &[PlannedNew<'_>],
    kind: ConceptType,
    key: &str,
    order: &[String],
    sees: impl Fn(&PlannedNew<'_>) -> bool,
) -> ConceptMatch<End> {
    let (exact, label) = legs(graph, new, key, order, sees);
    ConceptMatch::of(exact, label.filter(|_| is_label(kind)))
}

/// `found` as the end it names, if any, or the refusal of an ambiguous
/// label text ([`ReferenceRefusalKind::AmbiguousText`]). A side the call
/// plans is shown without an id.
fn refuse_ambiguous(
    graph: &Graph,
    new: &[PlannedNew<'_>],
    content: &str,
    found: ConceptMatch<End>,
) -> Result<Option<End>, LamboError> {
    let side = |end: End| match end {
        End::Node(id) => crate::surface::resolve::text_match(graph, id, false),
        End::New(at) => TextMatch {
            node: None,
            concept_type: new[at].kind,
            content: crate::types::shown(new[at].content),
        },
    };
    match found {
        ConceptMatch::None => Ok(None),
        ConceptMatch::One(end) => Ok(Some(end)),
        ConceptMatch::Ambiguous { label, statement } => Err(
            crate::surface::resolve::ambiguous_text(content, side(label), side(statement)),
        ),
    }
}

/// [`crate::graph::resource::infer_identity`] of an undeclared `parent_of`
/// end, over the graph plus the concepts `new` the call has planned so far,
/// which the commit asks of the live graph once they are in it. With an
/// empty `new` (the commit itself) it reads the graph alone.
pub(super) fn infer_in_call(
    content: &str,
    graph: &Graph,
    repo_scope: &str,
    new: &[PlannedNew<'_>],
) -> Result<Inferred<End>, LamboError> {
    // `legacy_non_resource`, asked as it asks: a label, the durable name
    // first, and Resources dropped before the two legs are judged (#403).
    // The planned Observations are left out, because that lookup passes no
    // created set and so never finds one.
    let is_resource = |end: &End| match *end {
        End::Node(id) => !matches!(graph.node(id), Some(Node::Concept(c))
            if c.concept_type != ConceptType::Resource),
        End::New(at) => new[at].kind == ConceptType::Resource,
    };
    let legacy = match name_leg(content, ConceptType::Entity, graph)? {
        Some(CanonicalizeResult::Matched { node, .. }) => {
            Some(End::Node(node)).filter(|end| !is_resource(end))
        }
        _ => {
            let (exact, label) = legs(
                graph,
                new,
                &text_key(content, graph),
                &ordered_stems(content),
                |p| p.kind != ConceptType::Observation,
            );
            let found = ConceptMatch::of(
                exact.filter(|end| !is_resource(end)),
                label.filter(|end| !is_resource(end)),
            );
            refuse_ambiguous(graph, new, content, found)?
        }
    };
    Ok(infer_from(
        content,
        repo_scope,
        |key| {
            graph
                .concept_by_key(key)
                .map(End::Node)
                .or_else(|| new.iter().position(|p| p.key == key).map(End::New))
        },
        legacy,
    ))
}

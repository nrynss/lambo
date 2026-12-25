//! The shared, typed resolve-or-refuse resolver (#36 PR 4): what an existing
//! concept a **write** names, in the session the write targets.
//!
//! A derive's `depends_on`, a `record_action` `depends_on` entry that names
//! a concept by id, and #19(b)'s `against` on either all call
//! [`resolve_reference`] against the graph of the session they write. It is
//! deliberately not `inspect`'s resolver ([`super::focus`]): a focus may
//! resolve by **substring** and tells the caller which concept it picked,
//! which is fine for a read and never acceptable for a write. Here a
//! reference resolves only by
//!
//! 1. a **full node id** in the hyphenated form recall, inspect and receipts
//!    print ([`is_hyphenated_id`]); this leg is exclusive, since content
//!    never has that shape;
//! 2. the **short id** recall renders: exactly [`SHORT_ID_CHARS`] (8) hex
//!    characters, a unique prefix of a concept's id (the prefix match
//!    `inspect` uses, [`short_id_matches`]). No other hex string is an id to
//!    a write (orchestrator decision, #36 PR 4 review): 9 to 32 hex
//!    characters, the unhyphenated simple form, braced and `urn:uuid:`
//!    spellings are text, so the surface that changed from 0.5.0 stays as
//!    small as possible, and agents only ever see 8-character ids.
//!    `inspect`'s read-only focus keeps its wider prefix leg (8 to 32, its
//!    own check in `surface::focus`);
//! 3. its **canonical key**: the reference's key as derive computes it, so
//!    composed and decomposed spellings, case and word endings reach the
//!    same concept. Normalization is `crate::graph::canonical`'s (NFC,
//!    invisible-character stripping, lowercasing, stemming); this module adds
//!    none of its own. Word order counts for a statement (#375): a reference
//!    has no type, so it is asked as a label is, and of the concepts holding
//!    its key it reaches an `Entity` or `Resource` in any word order and a
//!    `Logic` or `Constraint` only in the statement's own order
//!    ([`same_concept`]; Lean `Statement.resolveRef_iff`). Durable names use
//!    the same normalization, bind to immutable node ids, and answer first
//!    in any word order. Legacy RAM-local synonyms are never consulted.
//!
//! Legs 2 and 3 are both asked, and the distinct concepts they find decide:
//! none is [`Resolved::Missing`], one is [`Resolved::Concept`], more is
//! [`Resolved::Ambiguous`]. One key leg can itself find two: a label
//! written in another word order beside a statement in the reference's order
//! (Lean `Statement.ref_two_candidates`; the graph's invariants allow no
//! other pair). Nothing here creates a concept, and nothing is fuzzy.
//!
//! The resolver reads one graph: the **target** session's. A reference that
//! resolves only in another session the server reads (a layer such as
//! `general`, #33) is refused as foreign by [`attribute_foreign`], given a
//! [`ForeignScopes`] that can look there. #33 PR 4's scoped writes pass the
//! layer's graph as the target and the addressed session plus the other
//! layers as the foreign scopes; nothing else changes.

use super::limits::MAX_INSPECT_CANDIDATES;
use crate::graph::canonical::{canonical_key, ordered_stems, same_concept};
use crate::graph::Graph;
use crate::types::{
    shown, tie_break_by_key, Concept, ConceptType, LamboError, Node, NodeId, ReferenceCandidate,
    ReferenceField, ReferenceRefusal, ReferenceRefusalKind,
};

pub(crate) use crate::recall::format::SHORT_ID_CHARS;

/// Which leg resolved a reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Leg {
    /// A full node id.
    NodeId,
    /// A unique short-id prefix.
    ShortId,
    /// The canonical key.
    Key,
    /// An explicitly declared durable name.
    Name,
}

/// What a reference names in one graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Resolved {
    /// Exactly one concept.
    Concept { node: NodeId, leg: Leg },
    /// Nothing.
    Missing,
    /// Several concepts, in the stable tie order (canonical key, then id).
    Ambiguous(Vec<NodeId>),
    /// A full node id naming an interaction.
    NotAConcept(NodeId),
    /// An identity explicitly retired during a reviewed alias repair.
    Retired {
        node: NodeId,
        target: Option<NodeId>,
    },
}

/// `reference` as a full node id, when it parses as one.
pub(crate) fn parse_full_id(reference: &str) -> Option<NodeId> {
    uuid::Uuid::parse_str(reference.trim()).ok().map(NodeId)
}

/// Whether `reference` is a short id to a **write**: exactly
/// [`SHORT_ID_CHARS`] ASCII hex characters, what recall prints. Inspect's
/// read-only focus accepts longer prefixes with its own check.
pub(crate) fn is_short_id_shaped(reference: &str) -> bool {
    let b = reference.trim().as_bytes();
    b.len() == SHORT_ID_CHARS && b.iter().all(u8::is_ascii_hexdigit)
}

/// Whether `reference` is a node id in its canonical hyphenated form
/// (`8-4-4-4-12` hex digits, either case), the form recall, inspect and
/// receipts print. `record_action` treats only this form as a full id
/// (#36 PR 4 review M1): `urn:uuid:`, braced and 32-hex spellings are text
/// there, as in 0.5.0.
pub(crate) fn is_hyphenated_id(reference: &str) -> bool {
    let b = reference.trim().as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// Whether `reference` reads as an id to `record_action`: the hyphenated
/// form, or a short id's shape. Used to decide whether a request carries
/// pins at all.
pub(crate) fn is_id_shaped(reference: &str) -> bool {
    is_hyphenated_id(reference) || is_short_id_shaped(reference)
}

/// Whether `id`'s simple hex form starts with `prefix` (ASCII hex, either
/// case, at most 32 characters). Allocation-free, so a scan over every
/// concept stays O(concepts) nibble compares.
pub(crate) fn id_has_hex_prefix(id: uuid::Uuid, prefix: &str) -> bool {
    let bytes = id.as_bytes();
    for (i, ch) in prefix.bytes().enumerate() {
        if i >= 32 {
            return false;
        }
        let nibble = (ch as char).to_digit(16).unwrap_or(0) as u8;
        let byte = bytes[i / 2];
        let target = if i % 2 == 0 { byte >> 4 } else { byte & 0x0f };
        if nibble != target {
            return false;
        }
    }
    true
}

/// The concepts whose id starts with `prefix` (already short-id shaped), in
/// the stable tie order. Shared with `inspect`'s short-id leg, so a rendered
/// id resolves the same way for a read and for a write.
pub(crate) fn short_id_matches(g: &Graph, prefix: &str) -> Vec<NodeId> {
    let prefix = prefix.trim();
    let mut found: Vec<&crate::types::Concept> = g
        .concepts()
        .filter(|c| id_has_hex_prefix(c.id.0, prefix))
        .collect();
    found.sort_by(|a, b| {
        tie_break_by_key(Some(&a.canonical_key), &a.id, Some(&b.canonical_key), &b.id)
    });
    found.into_iter().map(|c| c.id).collect()
}

/// The key leg of a reference (leg 3 of the module docs): the concepts of
/// `g` that `reference` is by its text. The key is read without the synonym
/// lookup. #375: a reference has no type, so it is asked as a label is. A
/// stored label answers on the key; a stored statement only when the
/// reference has its word order. A text without a key reaches nothing.
fn concepts_by_text<'g>(g: &'g Graph, reference: &str) -> Vec<&'g Concept> {
    let key = canonical_key(reference, |_| None);
    if key.is_empty() {
        return Vec::new();
    }
    let order = ordered_stems(reference);
    g.concepts_by_key(&key)
        .iter()
        .filter_map(|&node| match g.node(node) {
            Some(Node::Concept(c)) if same_concept(ConceptType::Entity, &key, &order, c) => Some(c),
            _ => None,
        })
        .collect()
}

/// The concepts a content reference with this text reaches in `g`, read
/// without a repository scope: the target of the durable name it spells, in
/// any word order, and the concepts the key leg finds
/// (`concepts_by_text`). A text is never read as an id here. A name whose
/// target is gone or retired reaches nothing, as a reference to it is
/// refused.
///
/// For a reader that wants every concept a text names, such as the session's
/// root goal ([`Graph::root_goal_concepts`], #374), and not for a write: where
/// [`resolve_reference`] refuses a text that reaches two concepts, this
/// returns both.
pub(crate) fn concepts_named_by_text(g: &Graph, text: &str) -> Vec<NodeId> {
    let named = g.name_target(text);
    if let Some(node) = named
        && (g.retired_alias(node).is_some() || !matches!(g.node(node), Some(Node::Concept(_))))
    {
        return Vec::new();
    }
    let mut found: Vec<NodeId> = named.into_iter().collect();
    for c in concepts_by_text(g, text) {
        if !found.contains(&c.id) {
            found.push(c.id);
        }
    }
    found
}

/// Resolve `reference` against `g`, the target session's graph. See the
/// module docs for the legs. Read-only; the caller holds the graph's lock
/// (read for a pre-pass, write at a commit) and no other. Unscoped: a path
/// takes its legacy canonical key (see [`resolve_reference_scoped`]).
pub(crate) fn resolve_reference(g: &Graph, reference: &str) -> Resolved {
    resolve_reference_scoped(g, reference, None)
}

pub(crate) fn resolve_reference_scoped(
    g: &Graph,
    reference: &str,
    repo_scope: Option<&str>,
) -> Resolved {
    let reference = reference.trim();
    if let Some(id) = is_hyphenated_id(reference)
        .then(|| parse_full_id(reference))
        .flatten()
    {
        if let Some(alias) = g.retired_alias(id) {
            return Resolved::Retired {
                node: id,
                target: Some(alias.target),
            };
        }
        return match g.node(id) {
            Some(Node::Concept(_)) => Resolved::Concept {
                node: id,
                leg: Leg::NodeId,
            },
            Some(Node::Interaction(_)) => Resolved::NotAConcept(id),
            None => Resolved::Missing,
        };
    }
    // A declared name reserves its normalized identity even if GC removed
    // the target. Never fall through and bind that spelling to a new concept.
    let named = g.name_target(reference);
    if let Some(node) = named {
        if let Some(alias) = g.retired_alias(node) {
            return Resolved::Retired {
                node,
                target: Some(alias.target),
            };
        }
        if !matches!(g.node(node), Some(Node::Concept(_))) {
            return Resolved::Retired { node, target: None };
        }
    }
    if is_short_id_shaped(reference) {
        let mut retired = g.retired_aliases().filter(|a| {
            a.concept
                .id
                .0
                .simple()
                .to_string()
                .starts_with(&reference.to_ascii_lowercase())
        });
        if let Some(first) = retired.next() {
            // A short id once printed for a retired identity must never
            // silently start naming a new active prefix collision.
            let target = retired.next().is_none().then_some(first.target);
            return Resolved::Retired {
                node: first.concept.id,
                target,
            };
        }
    }
    // (node, leg) per distinct concept, in leg order.
    let mut found: Vec<(NodeId, Leg)> = Vec::new();
    let mut push = |node: NodeId, leg: Leg| {
        if !found.iter().any(|(n, _)| *n == node) {
            found.push((node, leg));
        }
    };
    if let Some(node) = named {
        push(node, Leg::Name);
    }
    if is_short_id_shaped(reference) {
        for node in short_id_matches(g, reference) {
            push(node, Leg::ShortId);
        }
    }
    let by_text = concepts_by_text(g, reference);
    match crate::graph::resource::scoped_resource_key(reference, repo_scope) {
        // #129 (review M1): under a repo scope, path text names the scoped
        // path, and also an existing non-Resource concept under its legacy
        // key (a Logic `config.toml`, an Entity `TCP/IP`), never an unscoped
        // path Resource (a hub several repositories may have joined). Both
        // at once is ambiguous, below.
        Some(scoped) => {
            for &node in g.concepts_by_key(&scoped) {
                push(node, Leg::Key);
            }
            for c in by_text {
                if !crate::graph::resource::is_path_hub(c) {
                    push(c.id, Leg::Key);
                }
            }
        }
        None => {
            for c in by_text {
                push(c.id, Leg::Key);
            }
        }
    }
    match found.len() {
        0 => Resolved::Missing,
        1 => Resolved::Concept {
            node: found[0].0,
            leg: found[0].1,
        },
        _ => {
            let mut ids: Vec<NodeId> = found.into_iter().map(|(n, _)| n).collect();
            let key_of = |id: NodeId| match g.node(id) {
                Some(Node::Concept(c)) => Some(c.canonical_key.clone()),
                _ => None,
            };
            ids.sort_by(|a, b| {
                tie_break_by_key(key_of(*a).as_deref(), a, key_of(*b).as_deref(), b)
            });
            Resolved::Ambiguous(ids)
        }
    }
}

/// `ids` as refusal candidates (id and content snippet), at most
/// [`MAX_INSPECT_CANDIDATES`] of them, in the order given.
pub(crate) fn candidates(g: &Graph, ids: &[NodeId]) -> Vec<ReferenceCandidate> {
    ids.iter()
        .take(MAX_INSPECT_CANDIDATES)
        .map(|&node| candidate(g, node))
        .collect()
}

/// One concept as a refusal candidate.
pub(crate) fn candidate(g: &Graph, node: NodeId) -> ReferenceCandidate {
    let content = match g.node(node) {
        // #129: a repository-scoped path names its repository, so two
        // repositories' `README.md` candidates can be told apart.
        // A raw-key read: only a scoped key names a repository.
        Some(Node::Concept(c)) => match crate::graph::resource::repo_scope_of_key(&c.canonical_key)
        {
            Some(repo) => format!("{} (repo {repo:?})", shown(&c.content)),
            None => shown(&c.content),
        },
        _ => String::new(),
    };
    ReferenceCandidate { node, content }
}

/// One stored concept as a side of an ambiguous label text (#403). `created`
/// says the refused call itself created it, so it is shown without an id: a
/// refusal undoes the call, and the id would name nothing.
pub(crate) fn text_match(g: &Graph, node: NodeId, created: bool) -> crate::types::TextMatch {
    let (concept_type, content, action) = match g.node(node) {
        Some(Node::Concept(c)) => (c.concept_type, c.content.as_str(), c.is_action()),
        _ => (ConceptType::Entity, "", false),
    };
    crate::types::TextMatch::new((!created).then_some(node), concept_type, content)
        .reached(written_as(g, content) == Some(node))
        .action(action)
}

/// The one concept a label write of `content` is, without a repo scope, if
/// it is one: the durable name's target, else the match. `canonicalize`
/// answers the same, but builds this refusal when there are two.
fn written_as(g: &Graph, content: &str) -> Option<NodeId> {
    if let Some(name) = g.name_for_text(content) {
        return Some(name.node_id);
    }
    let key = crate::graph::canonical::text_key(content, g);
    let order = crate::graph::canonical::ordered_stems(content);
    match g.match_concept(ConceptType::Entity, &key, &order, &Default::default()) {
        crate::graph::ConceptMatch::One(node) => Some(node),
        _ => None,
    }
}

/// The refusal of a label text that matches both `label` and `statement`
/// (#403): [`ReferenceField::ConceptText`] with
/// [`ReferenceRefusalKind::AmbiguousText`]. A typed reference refusal, so a
/// queued write that meets it at apply settles `failed`.
pub(crate) fn ambiguous_text(
    content: &str,
    label: crate::types::TextMatch,
    statement: crate::types::TextMatch,
) -> LamboError {
    refusal(
        ReferenceField::ConceptText,
        None,
        content,
        ReferenceRefusalKind::AmbiguousText { label, statement },
    )
}

/// Resolve `reference` to exactly one existing concept of `g`, or refuse it
/// as `field` of `concept` with the typed reason.
#[cfg(test)]
pub(crate) fn resolve_existing(
    g: &Graph,
    field: ReferenceField,
    concept: Option<&str>,
    reference: &str,
) -> Result<(NodeId, Leg), LamboError> {
    resolve_existing_scoped(g, field, concept, reference, None)
}

pub(crate) fn resolve_existing_scoped(
    g: &Graph,
    field: ReferenceField,
    concept: Option<&str>,
    reference: &str,
    repo_scope: Option<&str>,
) -> Result<(NodeId, Leg), LamboError> {
    let kind = match resolve_reference_scoped(g, reference, repo_scope) {
        Resolved::Concept { node, leg } => return Ok((node, leg)),
        Resolved::Missing => ReferenceRefusalKind::Missing,
        Resolved::Ambiguous(ids) => ReferenceRefusalKind::Ambiguous {
            candidates: candidates(g, &ids),
        },
        Resolved::NotAConcept(_) => ReferenceRefusalKind::NotAConcept,
        Resolved::Retired { target, .. } => ReferenceRefusalKind::Retired { target },
    };
    Err(refusal(field, concept, reference, kind))
}

/// A [`LamboError::Reference`] for `reference`.
pub(crate) fn refusal(
    field: ReferenceField,
    concept: Option<&str>,
    reference: &str,
    kind: ReferenceRefusalKind,
) -> LamboError {
    LamboError::Reference(Box::new(ReferenceRefusal::new(
        field, concept, reference, kind,
    )))
}

/// The other sessions a server reads beside the target, so a reference that
/// names nothing in the target but something there can be refused by name
/// ("is in scope 'general'") instead of as missing.
///
/// An implementation reads each scope's graph under that graph's own read
/// lock, one at a time, holding no other session's lock and never across an
/// `.await`. It answers only "which scope holds it"; nothing it finds is
/// ever cited.
pub(crate) trait ForeignScopes: Sync {
    /// The first scope, in tier order, in which `reference` resolves to
    /// exactly one concept.
    fn holder_of(&self, reference: &str) -> Option<String>;

    /// The scope holding `reference` among those a `record_action`
    /// `depends_on` text entry must not be minted past (#33 PR 4 review
    /// L1): for a write scoped to a layer, the caller's own session. A text
    /// entry naming nothing in the target but a concept there is refused
    /// as cross-session rather than created in the target. `None` by
    /// default: an unscoped write keeps 0.5.0's text rule.
    fn text_holder_of(&self, _reference: &str) -> Option<String> {
        None
    }
}

/// No other scope: the unlayered default.
pub(crate) struct NoForeignScopes;

impl ForeignScopes for NoForeignScopes {
    fn holder_of(&self, _reference: &str) -> Option<String> {
        None
    }
}

/// `err` with a missing reference that `foreign` finds in another scope
/// re-labelled as foreign; any other error unchanged.
pub(crate) fn attribute_foreign(err: LamboError, foreign: &dyn ForeignScopes) -> LamboError {
    match err {
        LamboError::Reference(mut r) if r.kind == ReferenceRefusalKind::Missing => {
            if let Some(raw) = r.raw.as_deref()
                && let Some(scope) = foreign.holder_of(raw)
            {
                r.kind = ReferenceRefusalKind::ForeignScope { scope };
            }
            LamboError::Reference(r)
        }
        other => other,
    }
}

#[cfg(test)]
mod tests;

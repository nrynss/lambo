//! The typed refusal of a reference to an existing concept (#36 PR 4).
//!
//! A derive's `depends_on`, a `record_action` `depends_on` entry that
//! names a concept by id, and an `against` entry on either (#19(b)) must
//! resolve to exactly one existing concept in the session the write
//! targets. When one does not, the write is
//! refused whole with a [`ReferenceRefusal`]: what was sent, where, and why,
//! worded so the caller can fix it. The resolver that produces these lives in
//! `crate::surface::resolve`.
//!
//! The message is the caller's own reference (shortened and escaped) plus
//! session-local ids and content snippets the caller can already read through
//! recall and inspect, so every surface shows it intact
//! (`crate::surface::error`), and a replayed intent that meets one settles
//! `failed`: it is a fact about this input against this graph.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::{ConceptType, NodeId};

/// Which request field a [`ReferenceRefusal`] is about.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReferenceField {
    /// A durable concept-name declaration.
    Name,
    /// A derive concept's `depends_on` entry.
    DependsOn,
    /// A `record_action` `depends_on` entry.
    ActionDependsOn,
    /// A derive concept's `against` entry (#19(b)): a concept it contradicts.
    Against,
    /// A `record_action` `against` entry (#19(b)).
    ActionAgainst,
    /// The concept [`crate::memory::Memory::retract`] names (#129): text
    /// that matches a repository-scoped path and another concept is refused
    /// as ambiguous rather than resolved to one of them.
    RetractTarget,
    /// A `parent_of` end the call does not declare (#129): under a repo
    /// scope, text that names both a scoped path and a non-Resource concept
    /// is refused as ambiguous.
    ParentOf,
    /// The text of a concept the write itself declares or creates (#403): a
    /// derive concept, a `parent_of` end the call does not declare, or a
    /// `record_action`'s `produces` or `modifies` entry. The lookup that
    /// refuses it does not know which, so the message opens with the text
    /// and not with a field.
    ConceptText,
    /// The `action` text of a `record_action` (#385), for the one refusal
    /// that knows it has the action's text: a
    /// [`ReferenceRefusalKind::NameOrder`].
    ActionText,
    /// One sentence of a chunk given to
    /// [`crate::memory::Memory::demote`] (#386), whose key a durable name
    /// holds and which is not the name's target: a
    /// [`ReferenceRefusalKind::NameOrder`], or a
    /// [`ReferenceRefusalKind::Retired`] when the name's target is gone.
    /// The reference is the sentence, and nothing of the chunk is stored.
    DemotedSentence,
}

impl ReferenceField {
    /// The field as the wire spells it.
    pub fn wire_name(self) -> &'static str {
        match self {
            ReferenceField::Name => "name",
            ReferenceField::DependsOn => "depends_on",
            ReferenceField::ActionDependsOn => "depends_on",
            ReferenceField::Against | ReferenceField::ActionAgainst => "against",
            ReferenceField::RetractTarget => "target",
            ReferenceField::ParentOf => "parent_of",
            ReferenceField::ConceptText => "content",
            ReferenceField::ActionText => "action",
            ReferenceField::DemotedSentence => "sentence",
        }
    }

    /// Whether this field records a contradiction rather than a citation.
    fn is_against(self) -> bool {
        matches!(
            self,
            ReferenceField::Against | ReferenceField::ActionAgainst
        )
    }

    /// What one reference of this field records, in the plural.
    fn records(self) -> &'static str {
        if self.is_against() {
            "contradictions"
        } else {
            "citations"
        }
    }
}

/// One concept a reference could have meant: its id and a content snippet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReferenceCandidate {
    /// The concept.
    pub node: NodeId,
    /// Its content, shortened for display.
    pub content: String,
}

/// One of the two concepts a label text matches
/// ([`ReferenceRefusalKind::AmbiguousText`]).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextMatch {
    /// The concept, or `None` for one the refused call itself creates: it
    /// has no id yet, and the call writes nothing.
    pub node: Option<NodeId>,
    /// Its type.
    pub concept_type: ConceptType,
    /// Its content, shortened for display.
    pub content: String,
    /// Whether `content`, without its quotes, is the text itself. It is not
    /// when it had to be cut or escaped for display, and sending it would
    /// then name another concept.
    pub verbatim: bool,
    /// Whether the text is a path once a call has a `repo_scope`, and so
    /// names that repository's path and not this concept.
    path_like: bool,
    /// Whether a write of the text itself is this concept. A legacy synonym
    /// row on the text gives it another text's key, and MCP and the CLI refuse
    /// an old text that holds an invisible character.
    reached: bool,
    /// Whether the concept is an action (#385): a `Resource` that is a
    /// sentence, which no text declared `resource` reaches.
    action: bool,
}

impl TextMatch {
    /// The concept `node` (`None`: the refused call creates it) whose text
    /// is `content`, and which a write of that text is.
    pub(crate) fn new(node: Option<NodeId>, concept_type: ConceptType, content: &str) -> Self {
        let display = shown(content);
        Self {
            node,
            concept_type,
            verbatim: display == format!("\"{content}\""),
            content: display,
            path_like: crate::graph::resource::is_path_like(content),
            reached: crate::surface::validate::check_size("", content).is_ok(),
            action: false,
        }
    }

    /// The same, for a concept that is an action (#385).
    pub(crate) fn action(self, action: bool) -> Self {
        Self { action, ..self }
    }

    /// Whether the concept is an action (#385).
    pub fn is_action(&self) -> bool {
        self.action
    }

    /// The same, where `reached` says whether the text, as a write looks it
    /// up, is this concept.
    pub(crate) fn reached(self, reached: bool) -> Self {
        let reached = self.reached && reached;
        Self { reached, ..self }
    }
}

/// Whether the text of a durable name's target, sent the way the refused
/// text was, would be that target ([`ReferenceRefusalKind::NameOrder`]):
/// with the refused text's type, or as an action's text, or demoted as a
/// chunk of its own.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnWords {
    /// It would not: the refusal does not offer it. Nor does it when a
    /// derive declares the refused text `Observation`, which the `Canonical`
    /// strategy can refuse as a repeat, or when MCP and the CLI refuse the
    /// target's text as content (an image concept's, or an old one that holds
    /// an invisible character). `demote` refuses neither, so for a demoted
    /// sentence ([`ReferenceField::DemotedSentence`]) it is `No` only when
    /// `demote` takes the target's text for something else or cuts it into
    /// more than one sentence.
    No,
    /// It would, and the target's content as the refusal shows it, without
    /// its quotes, is that text.
    Shown,
    /// It would, but the content shown was cut or escaped for display, so
    /// the text has to be read from the concept.
    Inspect,
}

/// Why a reference was refused.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReferenceRefusalKind {
    /// A name failed its input or target validation.
    InvalidName { reason: String },
    /// Another identity already owns this normalized name or concept key.
    NameTaken { target: NodeId },
    /// A concept text declared as a sentence (`Logic`, `Constraint` or
    /// `Observation`), the `action` text of a `record_action` (#385), or a
    /// sentence of a chunk given to `demote` (#386),
    /// reaches a durable name and is not written in the word order of the
    /// name's target (#375, #402). The name's own spelling and a legacy
    /// synonym row of the text do not vouch for it. It is not folded into
    /// the target, and it cannot be created while the name holds its key.
    /// The refusal's `reference` is the refused text, not a name
    /// declaration. The field is [`ReferenceField::Name`] for a concept
    /// text, [`ReferenceField::ActionText`] for an action's text and
    /// [`ReferenceField::DemotedSentence`] for a sentence of a chunk.
    NameOrder {
        /// The name as first registered, shortened and escaped for display.
        name: String,
        /// The concept the name is bound to.
        target: ReferenceCandidate,
        /// A concept other than `target` that already is this text: it has
        /// the text's canonical key and word order. `Some` only when a
        /// legacy synonym row keys the text apart from the name.
        stored_as: Option<NodeId>,
        /// Whether the caller can restate `target` by sending its text.
        own_words: OwnWords,
    },
    /// No concept in this session answers to it.
    Missing,
    /// This identity was explicitly retired during an alias repair, or it is
    /// reserved by a durable name whose concept is gone. In the second case
    /// `target` is `None`, and the refusal does not give the name: the
    /// refused text can be another text with the name's key.
    Retired {
        /// The replacement concept, when known.
        target: Option<NodeId>,
    },
    /// It answers to several concepts.
    Ambiguous {
        /// The concepts it matched, in a stable order.
        candidates: Vec<ReferenceCandidate>,
    },
    /// It answers to several concepts, and at least one of them is a concept
    /// this call itself creates, so there is no id to choose it by: an undeclared
    /// `parent_of` end, or an action's `depends_on` entry, that names both a
    /// path and a non-Resource concept under a repo scope.
    AmbiguousInCall,
    /// A label text (`Entity`, `Resource`, or text whose type is inferred)
    /// that the write itself declares or creates matches two concepts
    /// (#403): a label with its words in another order, and a statement
    /// (`Logic`, `Constraint`, an `Observation` of the same call, or an
    /// action, #385) in its own word order. Neither is chosen. Either may be a concept the
    /// refused call creates. The refusal's `reference` is the refused text.
    /// The field is [`ReferenceField::ConceptText`], or
    /// [`ReferenceField::ActionDependsOn`] for an action's `depends_on`
    /// entry when the action itself creates the label; with both stored,
    /// such an entry is [`Self::Ambiguous`].
    AmbiguousText {
        /// The label that holds the text's canonical key.
        label: TextMatch,
        /// The statement written in the text's word order.
        statement: TextMatch,
    },
    /// One call lists the same text under two types, and the two entries
    /// are not one concept (#403): a repository path declared `resource`
    /// and again as another type, or a label that is a stored label beside
    /// a statement that would be new. The refusal's `reference` is the
    /// text.
    TypedTwice {
        /// The type of the first entry.
        first: ConceptType,
        /// The type of the later entry.
        second: ConceptType,
    },
    /// A full node id that names an interaction, not a concept.
    NotAConcept,
    /// It names nothing in this session but resolves in another session this
    /// server reads (a layer such as `general`). Dependence and contradiction
    /// are per session, so the reference is not recorded.
    ForeignScope {
        /// The session that holds it.
        scope: String,
    },
    /// The citing concept would cite (or contradict) itself.
    SelfReference,
    /// The `Dependency` edge would close a cycle: the cited concept already
    /// depends, directly or through others, on the citing one.
    Cycle,
    /// It resolved to `accepted` when the write was acknowledged and resolves
    /// to `now` (or to nothing) when the write is applied: the cited concept
    /// was removed or shadowed in between.
    Changed {
        /// What it named at the ack (`None`: it named nothing and was to be
        /// created, for a `record_action` entry).
        accepted: Option<NodeId>,
        /// What it names now.
        now: Option<NodeId>,
    },
    /// Too many references, or one too long.
    Limit {
        /// What was over, in words.
        what: &'static str,
        /// The limit.
        limit: usize,
    },
    /// The citation names a concept the call does not derive (a library
    /// caller's mistake; the MCP and CLI surfaces build them per concept).
    UnknownConcept,
    /// An `against` reference names a concept the same call also cites in
    /// `depends_on` for the same citing concept (#19(b)): one
    /// write cannot both rest on a concept and contradict it. Separate
    /// writes may still record both edges.
    DependsOnAndAgainst,
}

/// A refused reference: the field, the citing concept, the reference as sent
/// and why. Built by `crate::surface::resolve` and the citation write path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReferenceRefusal {
    /// The field the reference came from.
    pub field: ReferenceField,
    /// The citing concept's content (derive) or the action (record_action),
    /// shortened for display; `None` when it does not apply.
    pub concept: Option<String>,
    /// The refused text as the message shows it, on every field: in double
    /// quotes, escaped, and cut after 80 characters with an ellipsis. It is
    /// not the text to compare with what was sent.
    pub reference: String,
    /// Why it was refused.
    pub kind: ReferenceRefusalKind,
    /// The reference exactly as sent, for the foreign-scope lookup
    /// (`crate::surface::resolve::attribute_foreign`). Never displayed.
    pub(crate) raw: Option<String>,
}

/// The longest reference or content snippet a refusal repeats, in chars.
const SHOWN_CHARS: usize = 80;

/// `text` shortened to [`SHOWN_CHARS`] chars, as a debug-escaped quoted string
/// so a control character can never reach the reader raw.
pub(crate) fn shown(text: &str) -> String {
    let mut cut: String = text.chars().take(SHOWN_CHARS).collect();
    if cut.len() < text.len() {
        cut.push('…');
    }
    format!("{cut:?}")
}

/// The 8-hex short form recall renders (`recall::format::short_id`).
fn short(node: NodeId) -> String {
    node.0.simple().to_string()[..8].to_string()
}

fn candidate(c: &ReferenceCandidate) -> String {
    format!("{} {}", short(c.node), c.content)
}

/// A concept type as the wire spells it in a request.
fn type_name(t: ConceptType) -> &'static str {
    match t {
        ConceptType::Entity => "entity",
        ConceptType::Logic => "logic",
        ConceptType::Constraint => "constraint",
        ConceptType::Resource => "resource",
        ConceptType::Observation => "observation",
    }
}

/// One side of an [`ReferenceRefusalKind::AmbiguousText`]: type, id (or
/// that the call creates it) and content.
fn text_match(m: &TextMatch) -> String {
    // An action is stored as a Resource, and `resource` would read as the
    // label it is not.
    let kind = if m.action {
        "action"
    } else {
        type_name(m.concept_type)
    };
    match m.node {
        Some(node) => format!("{kind} {} {}", short(node), m.content),
        None => format!("{kind} {} (which this call creates)", m.content),
    }
}

impl ReferenceRefusal {
    /// A refusal of `reference` in `field`.
    pub(crate) fn new(
        field: ReferenceField,
        concept: Option<&str>,
        reference: &str,
        kind: ReferenceRefusalKind,
    ) -> Self {
        Self {
            field,
            concept: concept.map(shown),
            reference: shown(reference),
            kind,
            raw: Some(reference.to_string()),
        }
    }
}

impl fmt::Display for ReferenceRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let field = self.field.wire_name();
        let on = match &self.concept {
            Some(c) => format!(" on {c}"),
            None => String::new(),
        };
        let r = &self.reference;
        // What the caller does with a reference of this field, for the fix
        // each refusal suggests (#19(b)).
        let verb = if self.field.is_against()
            || matches!(
                self.field,
                ReferenceField::Name | ReferenceField::RetractTarget | ReferenceField::ParentOf
            ) {
            "name"
        } else {
            "cite"
        };
        match &self.kind {
            ReferenceRefusalKind::InvalidName { reason } => write!(f, "{field} {r}{on} is invalid: {reason}"),
            ReferenceRefusalKind::NameTaken { target } => write!(f, "{field} {r}{on} already belongs to concept {target}; names cannot be retargeted or shadow existing concepts; use a reviewed repair for historical aliases"),
            // A sentence of a demoted chunk (#386). A demote has no
            // depends_on to offer. The target's words are offered on a line
            // of their own: a lowercase word after a full stop starts no
            // sentence, so inside a line they could be cut together with the
            // sentence before them.
            ReferenceRefusalKind::NameOrder { name, target, own_words, .. }
                if self.field == ReferenceField::DemotedSentence =>
            {
                let restate = match own_words {
                    OwnWords::No => String::new(),
                    OwnWords::Shown => format!(
                        "to restate that concept, write it as {} on a line of its own; ",
                        target.content
                    ),
                    OwnWords::Inspect => "to restate that concept, write it exactly as that \
                                          concept is written (inspect that id for the full \
                                          text) on a line of its own; "
                        .to_string(),
                };
                write!(
                    f,
                    "demoted sentence {r} reaches the durable name {name}, which belongs to \
                     concept {}, and is not written in that concept's word order, so it is \
                     not taken as the same statement, and it cannot be stored as a separate \
                     concept while the name holds its key; {restate}to say something else, \
                     reword the sentence; or leave it out of the chunk and cite that concept \
                     by its id or name in the write that rests on it",
                    candidate(target)
                )
            }
            ReferenceRefusalKind::Retired { .. }
                if self.field == ReferenceField::DemotedSentence =>
            {
                write!(
                    f,
                    "demoted sentence {r} reaches a reserved durable name whose concept is no \
                     longer available, and it cannot be stored while the name holds its key; \
                     reword the sentence or leave it out of the chunk"
                )
            }
            // The text is a concept's content, not a name declaration, so
            // this one does not open with the field.
            ReferenceRefusalKind::NameOrder { name, target, stored_as, own_words } => {
                // The text is a derive concept's content or an action's
                // text, so an id in its place would be taken as text: the id
                // is for `depends_on` and `against`. A citation does not
                // change the text, so the same text with one is refused
                // again: it is offered for a reworded text. The target's
                // words are offered only when they are the target and are
                // shown whole.
                let action = self.field == ReferenceField::ActionText;
                let (what, restated, other, reworded) = if action {
                    (
                        "action text",
                        "to record that concept as the action",
                        "to record something else, reword the action",
                        "action's",
                    )
                } else {
                    (
                        "concept text",
                        "to restate that concept",
                        "to say something else, reword this text",
                        "concept's",
                    )
                };
                let restate = match own_words {
                    OwnWords::No => String::new(),
                    OwnWords::Shown => {
                        format!("{restated}, write it as {}; ", target.content)
                    }
                    OwnWords::Inspect => format!(
                        "{restated}, write it exactly as that concept is written (inspect \
                         that id for the full text); "
                    ),
                };
                write!(
                    f,
                    "{what} {r}{on} reaches the durable name {name}, which belongs to \
                     concept {}, and is not written in that concept's word order, so it is \
                     not taken as the same statement; {restate}{other}; to rest on that \
                     concept or contradict it, cite that id in the reworded {reworded} \
                     depends_on or against",
                    candidate(target)
                )?;
                match stored_as {
                    Some(id) => write!(
                        f,
                        "; this text is already stored as concept {}: cite it by that id",
                        short(*id)
                    ),
                    None => write!(
                        f,
                        "; this text cannot be stored as a separate concept while the name holds its \
                         key"
                    ),
                }
            }
            ReferenceRefusalKind::Missing => write!(
                f,
                "{field} {r}{on} names no concept in this session; {verb} a concept that already \
                 exists, by the id recall shows (8 hex characters), its full node id or its exact \
                 content"
            ),
            ReferenceRefusalKind::Ambiguous { candidates } => write!(
                f,
                "{field} {r}{on} matches {} concepts: {}; {verb} one by its full node id",
                candidates.len(),
                candidates
                    .iter()
                    .map(candidate)
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
            ReferenceRefusalKind::AmbiguousInCall => write!(
                f,
                "{field} {r}{on} matches both a path in this repository and a concept that is \
                 not a Resource, and this call creates at least one of them; {}, or reword it",
                // An action has no typed concepts, but its entry can be an
                // id, and only the path can be the one it creates.
                if self.field == ReferenceField::ActionDependsOn {
                    "to mean the concept already stored, cite it by its id"
                } else {
                    "add it to concepts with the type you mean"
                }
            ),
            ReferenceRefusalKind::AmbiguousText { label, statement } => {
                // Only an action's `depends_on` entry cites. Any other text
                // is a concept's own content, so it does not open with the
                // field, and an id in its place would be taken as text.
                let cites = self.field == ReferenceField::ActionDependsOn;
                let text = if cites { field } else { "concept text" };
                let as_label = match label.node {
                    _ if !label.reached => "use its durable name if it has one".to_string(),
                    _ if label.verbatim => format!("write it as {}", label.content),
                    Some(id) => format!(
                        "write it exactly as concept {} is written (inspect that id for the \
                         full text)",
                        short(id)
                    ),
                    None => "write it exactly as this call's entry for that label".to_string(),
                };
                // The label has no scoped key (no statement can hold one), so
                // a scoped call would take a path to be the repository's.
                let unscoped = if label.reached && label.path_like {
                    " in a call without repo_scope, under which that text is a path of the \
                     repository"
                } else {
                    ""
                };
                // An action is a Resource, and a text declared `resource`
                // is a label, which is this refusal again: a sentence type
                // reaches it. `logic` is the one that never refuses a text
                // as a repeat.
                let declared = if statement.action {
                    "logic"
                } else {
                    type_name(statement.concept_type)
                };
                let as_statement = match statement.node {
                    Some(id) if cites => format!("cite it by its full node id, {}", id.0),
                    // The call's own action: it has no id, and it cannot be
                    // its own produces, modifies or depends_on entry.
                    None if statement.action => "leave this entry out, since an action cannot \
                                                 produce, modify or depend on itself"
                        .to_string(),
                    _ => format!(
                        "use its durable name if it has one or, in a derive, declare the text \
                         as {declared}"
                    ),
                };
                let sentence = if statement.action { "action" } else { "statement" };
                write!(
                    f,
                    "{text} {r}{on} matches two concepts and is taken as neither: the {}, a \
                     label with the same words in another order, and the {}, {} {sentence} in \
                     this word order; to mean the label, {as_label}{unscoped}; to mean the \
                     {sentence}, {as_statement}; or reword it",
                    text_match(label),
                    text_match(statement),
                    if statement.action { "an" } else { "a" },
                )
            }
            // The text is a concept's own content here too.
            ReferenceRefusalKind::TypedTwice { first, second } => write!(
                f,
                "concept text {r}{on} is listed as {} and as {} in this call, and the two \
                 entries are not one concept; send it once, with the type you mean",
                type_name(*first),
                type_name(*second)
            ),
            ReferenceRefusalKind::NotAConcept => write!(
                f,
                "{field} {r}{on} is the id of an interaction, not a concept; {verb} a concept"
            ),
            ReferenceRefusalKind::ForeignScope { scope } if self.field.is_against() => write!(
                f,
                "{field} {r}{on} is in scope {scope:?}; cross-session {} are not recorded. \
                 Contradict a concept in this session; to challenge that one, write the \
                 assertion in scope {scope:?} itself",
                self.field.records()
            ),
            ReferenceRefusalKind::ForeignScope { scope } => write!(
                f,
                "{field} {r}{on} is in scope {scope:?}; cross-session {} are not recorded. \
                 Cite a concept in this session",
                self.field.records()
            ),
            ReferenceRefusalKind::SelfReference if self.field.is_against() => {
                write!(f, "{field} {r}{on} names the contradicting concept itself")
            }
            ReferenceRefusalKind::Retired { target } => {
                if target.is_some() {
                    write!(f, "{field} {r}{on} names a retired alias")?;
                } else {
                    write!(f, "{field} {r}{on} names a reserved name whose concept is no longer available")?;
                }
                if let Some(target) = target {
                    write!(f, "; use replacement concept {}", target.0)?;
                }
                Ok(())
            }
            ReferenceRefusalKind::SelfReference => {
                write!(f, "{field} {r}{on} names the citing concept itself")
            }
            ReferenceRefusalKind::Cycle => write!(
                f,
                "{field} {r}{on} would close a Dependency cycle: the cited concept already \
                 depends on the citing one"
            ),
            ReferenceRefusalKind::Changed { accepted, now } => {
                let then = accepted.map_or("nothing".to_string(), short);
                let now = now.map_or("nothing".to_string(), short);
                write!(
                    f,
                    "{field} {r}{on} named {then} when the write was accepted and names {now} \
                     now (the concept was removed or shadowed in between); check the \
                     reference and resend"
                )
            }
            ReferenceRefusalKind::Limit { what, limit } => {
                write!(f, "{field} {r}{on}: {what} (the limit is {limit})")
            }
            ReferenceRefusalKind::DependsOnAndAgainst => write!(
                f,
                "{field} {r}{on} names a concept this call also cites in depends_on; one write \
                 cannot both rest on a concept and contradict it. Send one of the two"
            ),
            ReferenceRefusalKind::UnknownConcept => write!(
                f,
                "{field} {r}{on}: the citing concept is not one of this call's concepts"
            ),
        }?;
        // A chunk's other sentences are not in the message, so it says that
        // they were not stored either.
        f.write_str(if self.field == ReferenceField::DemotedSentence {
            "; nothing of the chunk was stored"
        } else {
            "; nothing was written"
        })
    }
}

impl std::error::Error for ReferenceRefusal {}

// ---------------------------------------------------------------------------
// Citations on a derive (#36 PR 4): the request and what the ack accepted.
// The write path is `crate::graph::cite`.
// ---------------------------------------------------------------------------

/// One derived concept's references, as the caller sent them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConceptCitations {
    /// The citing concept's content: one of the call's `concepts`.
    pub content: String,
    /// Optional durable, normalized name to bind to the concept actually written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Existing concepts it rests on, each by full node id, recall's short
    /// id or its content.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<String>,
    /// Existing concepts it contradicts (#19(b)), by the same forms: each is
    /// written as `this -Contradicts-> that`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub against: Vec<String>,
}

/// A durable name declared by a derive. Its target is selected by the same
/// canonical or hybrid write that produces the named concept.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConceptNaming {
    /// One of this call's concept contents.
    pub content: String,
    /// The name as submitted; the graph owns normalization.
    pub name: String,
}

/// A citation as accepted at the ack: the reference and what it resolved to.
///
/// `deny_unknown_fields`, here and on [`PinnedCitations`]: a durable intent
/// written by a later build with a field this one does not know is refused
/// at decode rather than applied with that field silently dropped.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinnedReference {
    /// The citing concept's content.
    pub content: String,
    /// The reference as sent.
    pub reference: String,
    /// The concept it named at the ack.
    pub target: NodeId,
}

/// A derive's citations and contradictions as accepted at the ack
/// (`crate::graph::cite::validate_planned`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinnedCitations {
    /// Durable names to bind in the graph write transaction.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<ConceptNaming>,
    /// One per distinct `(content, target)`: `depends_on`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<PinnedReference>,
    /// One per distinct `(content, target)`: `against` (#19(b)). Skipped
    /// when empty, so a derive that only cites serializes as before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub against: Vec<PinnedReference>,
}

impl PinnedCitations {
    /// Whether there is nothing to cite or contradict.
    pub fn is_empty(&self) -> bool {
        self.names.is_empty() && self.references.is_empty() && self.against.is_empty()
    }

    /// Retained bytes, for the write queue's byte admission.
    pub(crate) fn bytes(&self) -> usize {
        pinned_bytes(&self.references)
            + pinned_bytes(&self.against)
            + self
                .names
                .iter()
                .map(|n| n.content.len() + n.name.len())
                .sum::<usize>()
    }
}

/// Retained bytes of pinned references, for the write queue's byte
/// admission.
pub(crate) fn pinned_bytes(pinned: &[PinnedReference]) -> usize {
    pinned
        .iter()
        .map(|r| r.content.len() + r.reference.len() + 16)
        .sum::<usize>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn shown_escapes_and_shortens() {
        assert_eq!(shown("a\u{1}b"), "\"a\\u{1}b\"");
        let long = "x".repeat(200);
        let s = shown(&long);
        assert!(s.chars().count() < 90, "{s}");
        assert!(s.contains('…'));
    }

    #[test]
    fn every_kind_says_nothing_was_written_and_names_the_reference() {
        let node = NodeId(Uuid::from_u128(0x8baad4e0_0000_0000_0000_000000000001));
        let cand = ReferenceCandidate {
            node,
            content: "\"lease stays\"".into(),
        };
        let named = cand.clone();
        let kinds = [
            ReferenceRefusalKind::Missing,
            ReferenceRefusalKind::Ambiguous {
                candidates: vec![cand.clone(), cand],
            },
            ReferenceRefusalKind::AmbiguousInCall,
            ReferenceRefusalKind::NotAConcept,
            ReferenceRefusalKind::ForeignScope {
                scope: "general".into(),
            },
            ReferenceRefusalKind::SelfReference,
            ReferenceRefusalKind::Cycle,
            ReferenceRefusalKind::Changed {
                accepted: Some(node),
                now: None,
            },
            ReferenceRefusalKind::Limit {
                what: "too many",
                limit: 8,
            },
            ReferenceRefusalKind::UnknownConcept,
            ReferenceRefusalKind::DependsOnAndAgainst,
            ReferenceRefusalKind::NameOrder {
                name: "\"writer-lease\"".into(),
                target: named.clone(),
                stored_as: None,
                own_words: OwnWords::Shown,
            },
            ReferenceRefusalKind::NameOrder {
                name: "\"writer-lease\"".into(),
                target: named.clone(),
                stored_as: None,
                own_words: OwnWords::Inspect,
            },
            ReferenceRefusalKind::NameOrder {
                name: "\"writer-lease\"".into(),
                target: named,
                stored_as: Some(node),
                own_words: OwnWords::No,
            },
        ];
        for kind in kinds {
            let r = ReferenceRefusal::new(
                ReferenceField::DependsOn,
                Some("a decision"),
                "lease stays",
                kind,
            );
            let msg = r.to_string();
            assert!(msg.ends_with("; nothing was written"), "{msg}");
            assert!(msg.contains("\"lease stays\""), "{msg}");
        }
        // #19(b): no `against` refusal tells the caller to cite.
        for kind in [
            ReferenceRefusalKind::Missing,
            ReferenceRefusalKind::Ambiguous {
                candidates: vec![ReferenceCandidate {
                    node: NodeId(Uuid::from_u128(1)),
                    content: "\"one\"".into(),
                }],
            },
            ReferenceRefusalKind::NotAConcept,
            ReferenceRefusalKind::SelfReference,
        ] {
            let msg =
                ReferenceRefusal::new(ReferenceField::Against, Some("c"), "r", kind).to_string();
            assert!(!msg.contains("cite"), "{msg}");
        }
        // #19(b): an `against` refusal names its field and its noun.
        let against = ReferenceRefusal::new(
            ReferenceField::Against,
            Some("a newer claim"),
            "an old belief",
            ReferenceRefusalKind::Missing,
        );
        assert!(against.to_string().starts_with(
            "against \"an old belief\" on \"a newer claim\" names no concept in this session; \
             name a concept"
        ));
        let against = ReferenceRefusal::new(
            ReferenceField::ActionAgainst,
            Some("ran it"),
            "8baad4e0",
            ReferenceRefusalKind::ForeignScope {
                scope: "general".into(),
            },
        );
        assert!(against.to_string().contains(
            "is in scope \"general\"; cross-session contradictions are not recorded. \
             Contradict a concept in this session; to challenge that one, write the assertion \
             in scope \"general\" itself"
        ));
        let foreign = ReferenceRefusal::new(
            ReferenceField::DependsOn,
            None,
            "8baad4e0",
            ReferenceRefusalKind::ForeignScope {
                scope: "general".into(),
            },
        );
        assert!(foreign
            .to_string()
            .contains("is in scope \"general\"; cross-session citations are not recorded"));
    }
}

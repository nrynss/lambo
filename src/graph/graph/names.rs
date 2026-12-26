//! Durable, normalized names and the existing-memory upgrade (#146).
//!
//! Names reserve a spelling for an immutable id even after its target is
//! collected. Legacy raw synonyms are an import format, never write references.
use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use super::{invariant, Graph};
use crate::graph::canonical::{
    canonical_key, is_label, ordered_stems, same_concept, text_key, TextKind,
};
use crate::types::{
    Concept, ConceptName, ConceptType, EdgeType, LamboError, Mutation, Node, NodeId, OwnWords,
    ReferenceField, ReferenceRefusalKind, RetiredAlias,
};

/// A declaration refusal is a fact about input, so a replay settles it
/// failed rather than pausing the session's backlog as a store outage.
pub(crate) fn invalid_name(name: &str, reason: impl Into<String>) -> LamboError {
    crate::surface::resolve::refusal(
        ReferenceField::Name,
        None,
        name,
        ReferenceRefusalKind::InvalidName {
            reason: reason.into(),
        },
    )
}

/// Validate and normalize one name using the same algorithm as concept keys.
///
/// A name is refused when it is id-shaped (a UUID, or exactly 8 hex digits)
/// as typed or once its outside marks are trimmed
/// ([`outer`](crate::graph::canonical::outer), #374): `deadbeef.` has the
/// key of `deadbeef`, so it is refused as `deadbeef` is. Lean:
/// `Statement.nameKeyO`.
pub fn name_key(name: &str) -> Result<String, LamboError> {
    crate::surface::validate::check_size("name", name).map_err(|why| invalid_name(name, why))?;
    let key = canonical_key(name, |_| None);
    let id_shaped = |s: &str| {
        uuid::Uuid::parse_str(s).is_ok()
            || (s.len() == 8 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    if key.is_empty() || id_shaped(name.trim()) || id_shaped(&crate::graph::canonical::outer(name))
    {
        return Err(invalid_name(
            name,
            "a concept name must have a nonempty normalized key and cannot be an id",
        ));
    }
    Ok(key)
}

/// Whether a concept key is under a legacy synonym row: it is the canonical
/// key of the row's target text (`row_key`) or the target text itself
/// (`row_target`). Some historical rows hold a canonical key and others raw
/// target text, and stemming is not idempotent, so both forms count. Only
/// the import [`upgrade`] asks: since #402 no write follows a row to a
/// name's target.
fn under_row(concept_key: &str, row_key: &str, row_target: &str) -> bool {
    concept_key == row_key || concept_key == row_target
}

impl Graph {
    /// Resolve a reserved name, including a binding whose target was deleted.
    ///
    /// Asked with the text's synonym-free key only: references, recall and
    /// inspect use this and do not follow synonyms. The write path asks
    /// through [`Graph::name_for_text`], which also follows the text's
    /// synonym, and then applies the word-order rule
    /// ([`Graph::name_accepts`], #375, #402).
    pub fn name_target(&self, name: &str) -> Option<NodeId> {
        self.names
            .get(&canonical_key(name, |_| None))
            .map(|n| n.node_id)
    }

    /// The durable name a concept text reaches, for the write path (#375):
    /// the names entry under the text's synonym-free key, as
    /// [`Graph::name_target`] finds it; and if there is none and the text
    /// has a legacy synonym, the entry under the key the synonym gives.
    ///
    /// The second question is what gives a synonym of a named statement a
    /// typed answer. Asked with the synonym-free key alone, such a text
    /// finds neither the name nor a concept in its word order, is created,
    /// and [`Graph::insert_concept`] refuses it with a plain invariant
    /// error, because the name holds its key: an error that stops a replay.
    /// Asked with both, a label is the name's target and a sentence gets the
    /// typed refusal ([`Graph::name_accepts`]). The binding may outlive its
    /// target. Lean: `Statement.nameOf`, `Statement.synonym_onto_name`.
    pub fn name_for_text(&self, content: &str) -> Option<&ConceptName> {
        if let Some(entry) = self.names.get(&canonical_key(content, |_| None)) {
            return Some(entry);
        }
        let mapped = self.synonym(content.trim())?;
        self.names.get(&canonical_key(mapped, |_| None))
    }

    /// The durable name that holds `key`, a concept's lookup key
    /// ([`crate::types::Concept::lookup_key`]): the question the name gate of
    /// [`Graph::insert_concept`] asks. `demote` plans with it (#386), so a
    /// sentence is refused or taken as a name's target exactly when the
    /// insert would be refused. Unlike [`Graph::name_for_text`] it does not
    /// ask the text's synonym-free key first. The binding may outlive its
    /// target.
    pub(crate) fn name_holding(&self, key: &str) -> Option<&ConceptName> {
        self.names.get(key)
    }

    /// Whether a text that reaches the durable name `entry`
    /// ([`Graph::name_for_text`]) is the name's target (#375; #402, owner's
    /// decision of 2026-12-24). `order` is [`ordered_stems`] of the text.
    ///
    /// A label (`Entity`, `Resource`) always is, in any word order, as
    /// before; an undeclared `parent_of` end, a content reference and a
    /// retract target are asked as labels. A sentence (`Logic`,
    /// `Constraint`, `Observation`) is only when its order sequence is that
    /// of the target's own content: a restatement of the target in the
    /// target's word order. Neither the name's spelling nor a legacy synonym
    /// row of the text vouches for it, as each did before #402: a name or a
    /// row spelled in the reverse order folded the opposite statement into
    /// the target.
    ///
    /// Any other sentence is refused by the caller with
    /// [`ReferenceRefusalKind::NameOrder`] ([`Graph::name_order_refusal`]):
    /// it is not folded into a concept in another word order, and it cannot
    /// be created while the name holds its key. The answer depends on the
    /// name's target and on nothing else the graph holds or a call creates,
    /// so an ack and its commit agree. Lean: `Statement.accepts`,
    /// `Statement.named_match`, `Statement.refused_iff`,
    /// `Statement.sentence_match_order`, `Statement.named_answer_stable`.
    pub fn name_accepts(
        &self,
        kind: impl Into<TextKind>,
        order: &[String],
        entry: &ConceptName,
    ) -> bool {
        is_label(kind)
            || matches!(
                self.node(entry.node_id),
                Some(Node::Concept(target)) if order == ordered_stems(&target.content).as_slice()
            )
    }

    /// The refusal of a sentence `content`, declared as `kind`, that reaches
    /// the durable name `entry` and that [`Graph::name_accepts`] does not
    /// accept (#375, #402): [`ReferenceField::Name`], or
    /// [`ReferenceField::ActionText`] for an action's text (#385), with
    /// [`ReferenceRefusalKind::NameOrder`], whose reference is the refused
    /// text. A typed reference refusal, so a replayed intent that meets it
    /// settles `failed`.
    ///
    /// `stored_as` is a concept other than the name's target that already is
    /// this text ([`same_concept`] with the text's kind, canonical key and
    /// order), Observations included. There is one only when a legacy
    /// synonym row keys the text apart from the name; the message then says
    /// where the text is stored and does not claim it cannot be. A scan,
    /// which is fine on the refusal path.
    ///
    /// `own_words` says whether the target's own text, sent with this type,
    /// would be the target ([`OwnWords`]).
    ///
    /// A sentence of a demoted chunk is refused with the same kind on
    /// [`ReferenceField::DemotedSentence`] (#386), by `graph::demote`.
    pub fn name_order_refusal(
        &self,
        kind: impl Into<TextKind>,
        content: &str,
        entry: &ConceptName,
    ) -> LamboError {
        let kind = kind.into();
        // An action's text is refused as the action's, so the message can
        // say what a record_action can do about it.
        let field = match kind {
            TextKind::Action => ReferenceField::ActionText,
            TextKind::Concept(_) => ReferenceField::Name,
        };
        self.name_order_refusal_in(field, kind, content, entry, |target| {
            self.restates(kind, target)
        })
    }

    /// Whether the text of `target`, sent as `kind` by a derive or a
    /// `record_action`, would be `target`. The lookup's two legs are asked,
    /// without its refusals: the name that text reaches is bound to the
    /// target, or it reaches none and the target is the concept with its key
    /// and word order. It would not be when the name's key is not the
    /// target's and the target is an `Observation`, which no text matches,
    /// or when that text has a synonym row of its own. A text declared
    /// `Observation` never counts: the `Canonical` strategy refuses one as a
    /// repeat whenever an Observation holds the target's key. Nor does a
    /// text that MCP and the CLI refuse as content, such as an image
    /// concept's.
    fn restates(&self, kind: TextKind, target: &Concept) -> bool {
        // An action's text that is a path under a repo_scope is not asked
        // through the name, so a path is not offered to one.
        if kind == TextKind::Concept(ConceptType::Observation)
            || (kind == TextKind::Action && crate::graph::resource::is_path_like(&target.content))
            || !crate::surface::validate::is_writable_content(&target.content)
        {
            return false;
        }
        match self.name_for_text(&target.content) {
            Some(own) => own.node_id == target.id,
            None => {
                let key = text_key(&target.content, self);
                let order = ordered_stems(&target.content);
                self.match_exact(&key, &order, &HashSet::new()) == Some(target.id)
            }
        }
    }

    /// [`Graph::name_order_refusal`] for a caller that takes texts by a rule
    /// of its own (`demote`, #386): the refusal's field, and `restates`,
    /// whether the name's target is what its own text, sent the same way,
    /// is taken as.
    pub(crate) fn name_order_refusal_in(
        &self,
        field: ReferenceField,
        kind: TextKind,
        content: &str,
        entry: &ConceptName,
        restates: impl FnOnce(&Concept) -> bool,
    ) -> LamboError {
        // The key as the write path reads it, through the text's synonym.
        let raw = content.trim();
        let key = canonical_key(self.synonym(raw).unwrap_or(raw), |_| None);
        let order = ordered_stems(content);
        let stored_as = self
            .concepts()
            .filter(|c| c.id != entry.node_id && same_concept(kind, &key, &order, c))
            .map(|c| c.id)
            .min_by_key(|id| id.0);
        let target = crate::surface::resolve::candidate(self, entry.node_id);
        let own_words = match self.node(entry.node_id) {
            Some(Node::Concept(t)) if restates(t) => {
                if target.content == format!("\"{}\"", t.content) {
                    OwnWords::Shown
                } else {
                    OwnWords::Inspect
                }
            }
            _ => OwnWords::No,
        };
        crate::surface::resolve::refusal(
            field,
            None,
            content,
            ReferenceRefusalKind::NameOrder {
                name: crate::types::shown(&entry.name),
                target,
                stored_as,
                own_words,
            },
        )
    }

    pub fn names(&self) -> impl Iterator<Item = &ConceptName> {
        self.names.values()
    }

    /// A bounded, stable set of display names for recall and inspection.
    pub fn display_names(&self, target: NodeId) -> Vec<String> {
        self.names
            .values()
            .filter(|n| n.node_id == target)
            .take(3)
            .map(|n| n.name.clone())
            .collect()
    }

    pub fn retired_alias(&self, id: NodeId) -> Option<&RetiredAlias> {
        self.retired_aliases.get(&id.to_string())
    }

    pub fn retired_aliases(&self) -> impl Iterator<Item = &RetiredAlias> {
        self.retired_aliases.values()
    }

    /// Check a declaration without changing state. `None` is a not-yet-written target.
    pub(crate) fn validate_name(
        &self,
        name: &str,
        target: Option<NodeId>,
    ) -> Result<String, LamboError> {
        let key = name_key(name)?;
        if let Some(bound) = self.names.get(&key)
            && Some(bound.node_id) != target
        {
            return Err(crate::surface::resolve::refusal(
                ReferenceField::Name,
                None,
                name,
                ReferenceRefusalKind::NameTaken {
                    target: bound.node_id,
                },
            ));
        }
        // Observations also occupy the naming namespace, even though their
        // concept keys are deliberately excluded from the canonical-match index.
        if let Some(c) = self
            .concepts()
            .find(|c| c.lookup_key() == key && Some(c.id) != target)
        {
            return Err(crate::surface::resolve::refusal(
                ReferenceField::Name,
                None,
                name,
                ReferenceRefusalKind::NameTaken { target: c.id },
            ));
        }
        Ok(key)
    }

    /// Bind a name to a live concept; an identical repeated binding is a no-op.
    pub fn declare_name(&mut self, name: &str, target: NodeId) -> Result<bool, LamboError> {
        if !matches!(self.node(target), Some(Node::Concept(_)))
            || self.retired_alias(target).is_some()
        {
            return Err(invalid_name(
                name,
                format!("target {target} is not an active concept in this session"),
            ));
        }
        let key = self.validate_name(name, Some(target))?;
        if self.names.contains_key(&key) {
            return Ok(false);
        }
        let record = ConceptName {
            session_id: self.session_id.clone(),
            name: name.trim().into(),
            name_key: key.clone(),
            node_id: target,
        };
        if let Some(undo) = self.undo.as_deref_mut() {
            undo.names
                .entry(key.clone())
                .or_insert_with(|| self.names.get(&key).cloned());
        }
        self.names.insert(key, record.clone());
        self.append_mutation(Mutation::SetConceptName { name: record });
        Ok(true)
    }

    fn archive_alias(&mut self, retired: RetiredAlias) -> Result<(), LamboError> {
        let key = retired.concept.id.to_string();
        if self.retired_aliases.contains_key(&key) {
            return Err(invariant("alias already retired"));
        }
        if let Some(undo) = self.undo.as_deref_mut() {
            undo.retired_aliases.entry(key.clone()).or_insert(None);
        }
        self.retired_aliases.insert(key, retired.clone());
        self.append_mutation(Mutation::RetireAlias { retired });
        Ok(())
    }
}

/// A deterministic summary; original records are retained in retired-alias history.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NameUpgradeReport {
    pub names_migrated: usize,
    pub aliases_retired: usize,
    pub citations_moved: usize,
    pub already_applied: usize,
    pub mutation_epoch: u64,
}

/// Upgrade surviving synonyms and a reviewed alias-id/target-id map atomically.
/// A refused mapping rolls back the entire operation, including bindings and history.
pub fn upgrade(g: &mut Graph, pairs: &[(NodeId, NodeId)]) -> Result<NameUpgradeReport, LamboError> {
    g.transaction(|g| {
        let mut report = NameUpgradeReport::default();
        // A prior explicit names-assign decision outranks an unsafe legacy
        // spelling. Only pre-existing bindings count: conflicting legacy rows
        // in this same import must still refuse instead of choosing a winner.
        let prior_names: HashSet<_> = g.names().map(|n| n.name_key.clone()).collect();
        let mut active = Vec::new();
        let mut unique = BTreeMap::new();
        for &(alias, target) in pairs {
            if let Some(prior) = unique.insert(alias.to_string(), target)
                && prior != target { return Err(invariant("one reviewed alias has two targets")); }
        }
        let aliases: HashSet<NodeId> = pairs.iter().map(|p| p.0).collect();
        for (alias, target) in unique {
            let alias = NodeId(uuid::Uuid::parse_str(&alias).expect("an id was stringified"));
            if alias == target || aliases.contains(&target) { return Err(invariant("alias repair cannot contain self references, chains or cycles")); }
            if let Some(prior) = g.retired_alias(alias) {
                if prior.target != target { return Err(invariant("a retired alias cannot be retargeted")); }
                report.already_applied += 1;
                continue;
            }
            let Some(Node::Concept(c)) = g.node(alias) else { return Err(invariant(format!("alias {alias} is not an active concept"))); };
            if c.concept_type != ConceptType::Entity { return Err(invariant(format!("alias {alias} is not an Entity; retire only reviewed name artifacts"))); }
            if !matches!(g.node(target), Some(Node::Concept(_))) { return Err(invariant(format!("target {target} is not an active concept"))); }
            if g.names().any(|n| n.node_id == alias) { return Err(invariant("alias already has immutable names; repair cannot change their identities")); }
            let edges: Vec<_> = g.incident_edges(alias).into_iter().cloned().collect();
            if edges.iter().any(|e| !matches!(e.edge_type, EdgeType::Derives | EdgeType::Semantic | EdgeType::CoOccurrence)
                && !(e.edge_type == EdgeType::Dependency && e.target == alias))
            { return Err(invariant(format!("alias {alias} has substantive relationships; resolve them explicitly before retirement"))); }
            active.push(crate::canon::alias::AliasPair { alias, ruling: target, source: crate::canon::alias::PairSource::Reviewed, line: None });
        }
        let plan = crate::canon::alias::plan(g, &active, Vec::new());
        if !plan.refusals.is_empty() || plan.redirects.iter().any(|p| p.cycle_refused > 0) {
            return Err(invariant("alias repair would create a cycle or contains a refused mapping; nothing was applied"));
        }
        // Capture history before changing any edge, including repeated citations
        // which will be deduplicated rather than counted as fresh support.
        let history: Vec<_> = active.iter().map(|p| {
            let Some(Node::Concept(c)) = g.node(p.alias) else { unreachable!() };
            RetiredAlias { session_id: g.session_id.clone(), concept: c.clone(), target: p.ruling,
                edges: g.incident_edges(p.alias).into_iter().cloned().collect(), retired_at: crate::time::Timestamp::now() }
        }).collect();
        for id in &plan.retire { g.remove_edge(*id)?; }
        for e in &plan.add {
            g.upsert_edge(e.clone())?;
            crate::graph::suspected::settle(g, e.source, e.target)?;
        }
        for retired in history {
            let alias = retired.concept.id;
            let name = retired.concept.content.clone();
            let target = retired.target;
            g.archive_alias(retired)?;
            g.remove_node(alias)?;
            if g.declare_name(&name, target)? { report.names_migrated += 1; }
            report.aliases_retired += 1;
        }
        report.citations_moved = plan.redirects.iter().map(|p| p.redirected).sum();
        // Legacy direct synonyms are imported using canonical keys without
        // following other synonyms. Chains and missing/ambiguous targets refuse.
        let legacy: Vec<_> = g.synonyms().map(|(a,b)| (a.to_string(), b.to_string())).collect();
        for (name, target_key) in legacy {
            if prior_names.contains(&name_key(&name)?) { continue; }
            if g.synonym(&target_key).is_some() { return Err(invariant(format!("legacy synonym {name:?} chains through {target_key:?}; replace it with a direct target before migration"))); }
            let key = canonical_key(&target_key, |_| None);
            // Some historical rows contain a canonical key and others raw
            // target text. Stemming is not idempotent: consider both forms,
            // deduplicate their identities, and never choose between two.
            let mut found: Vec<_> = g.concepts().filter(|c| under_row(c.lookup_key(), &key, &target_key)).collect();
            // An action (#385) beside another concept is not what the row
            // was written for: rows are older than action keys. An
            // Observation does not settle it, as beside any other concept.
            if found.iter().any(|c| !c.is_action() && c.concept_type != crate::types::ConceptType::Observation) {
                found.retain(|c| !c.is_action());
            }
            let mut targets: Vec<_> = found.iter().map(|c| c.id).collect();
            targets.extend(g.retired_aliases().filter(|a| under_row(a.concept.lookup_key(), &key, &target_key)).map(|a| a.target));
            targets.sort_by_key(|id| id.0);
            targets.dedup();
            let target = match targets.as_slice() {
                [one] => *one,
                [] => return Err(invariant(format!("legacy synonym {name:?} has a missing target {target_key:?}"))),
                _ => return Err(invariant(format!("legacy synonym {name:?} target {target_key:?} is ambiguous"))),
            };
            if g.declare_name(&name, target)? { report.names_migrated += 1; }
        }
        g.assert_invariants()?;
        report.mutation_epoch = g.epoch();
        Ok(report)
    })
}

#[cfg(test)]
mod tests;

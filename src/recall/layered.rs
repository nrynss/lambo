//! Layered recall (#33 PR 2): merge the ranked lists of N sessions (the
//! caller's own session first, then its layers, nearest tier first) into
//! one answer under one token budget. `merge` is crate-internal; the
//! library entry point is [`Memory::recall_layered`](crate::Memory::recall_layered).
//!
//! Design of record: the #33 layered-recall design, sections 1.1 and 2.
//! Every shape here is N-shaped: `merge` takes a slice of tier lists with
//! a weight and a floor each, and dedupe precedence is the slice order. v1
//! serves one layer (enforced by serve config, not here).
//!
//! ## The rule
//!
//! 1. **Admission.** Every hit of a list without a floor is a candidate (the
//!    caller's own session). A hit of a list with a floor is a candidate
//!    only with evidence: a vector leg score at
//!    cosine `>=` the floor (from the session's phase-1 leg
//!    provenance, `DetailedRecall::legs`), or an **anchored** answer: the
//!    session answered a dependency question by traversal from an anchor
//!    the query names (its `traversal` response annotation), so every
//!    dependent it returned is admitted. A hit that arrived only through
//!    phase-2 expansion of a blended recall has no leg score and is not
//!    admitted from a layer. **Nothing else passes a floor**, warnings
//!    included: a busy shared session's hot or reserved concepts must not
//!    crowd the caller's answer on that alone.
//! 2. **Rank key.** Each list is already in its session's own final order.
//!    A hit at 1-based position `r` of a list with weight `w` gets the key
//!    `w / r`. `r` is the position in the session's own list, before any
//!    floor: a layer whose top hits fail its floor has shown weak relevance,
//!    and its later hits do not move up for it.
//! 3. **Order, cut and dedupe.** Candidates are walked by key descending,
//!    then tier ascending (ties go to the nearer tier), then position
//!    ascending: a total order, so the merge is deterministic. A candidate
//!    that is the same memory as an already emitted hit joins that hit's
//!    group instead of being emitted: same memory means the same concept
//!    by canonical key, or holder vectors at cosine `>=` the dedupe
//!    threshold, compared against **every** member of the group (so dedupe
//!    is transitive), and a group takes at most one copy per tier. By key,
//!    two labels (`Entity`, `Resource`) are the same concept, and any other
//!    pair only in one word order (#375, `same_concept`): a statement and
//!    the same words in another order are two claims. A group never takes a
//!    candidate while a member holds its key as another concept, by key or
//!    by vector, so a reordered statement stays its own hit at any cosine. The
//!    group is shown as its nearest tier's copy, at the position of its
//!    best-ranked copy, so a memory is never lost because its nearer copy
//!    ranked low; the other copies are named in its meta
//!    (`also <id> in <session>`), leave the hits and the context, and keep
//!    their warning lines in `warnings`.
//!    This is the only redundancy check across tiers: #181's
//!    `[selection] skip_redundant` runs inside each session's own
//!    assembly, where node ids and edges belong, and a hit's meta keeps
//!    the `also <id>` items of what its session skipped for it. A copy
//!    merged into a nearer tier's hit brings what its own session skipped
//!    for it along ([`LayerCopy::skipped_redundant`], named `also <id> in
//!    <session>` after the copy), so a dedupe never drops those.
//!    A copy cut by `top_k` before its group was emitted still joins it
//!    when it is the same concept by key (by key only: vectors are compared
//!    against emitted groups alone, which bounds the work).
//!    Otherwise the candidate is emitted while fewer than `top_k`
//!    non-forced hits are, or when it is **forced** (a Conflict, Hot or
//!    Reservation annotation, design 2.2, #19(c)'s Contradiction annotation
//!    on a Canonical or Venerable hit, or a Contradicts annotation naming
//!    one). An ordinary contradicted hit (#179) must earn its slot; its
//!    companion is settled after the walk: shown, beyond `top_k`, when a
//!    hit of its session that it contradicts was, and deduplicated against
//!    the shown groups like any candidate (a copy already shown takes it
//!    in; cut copies join it). Forcing only
//!    lifts the `top_k`
//!    cut, never a floor. The set is design 2.2's and is wider than
//!    assembly's own: assembly forces hot-list payloads (Conflict and the
//!    Hot kinds), and reservations only in cold mode.
//! 4. **One budget.** Every emitted hit's block is re-rendered (a layer
//!    hit's meta gains `from <session>`, and its truncation marker gets
//!    `(scope <session>)`), `format::fit_blocks` runs once over the merged
//!    list, and `DetailedRecall::mark_context` resets every per-session
//!    context flag from that one cut. Each session's own `context` is
//!    ignored. A session that answered by traversal gets its headline
//!    recomputed from the dependents of its own that the merged context
//!    renders.
//! 5. **Degradation.** A list whose recall is unavailable contributes no
//!    hits; the answer gets one `layer_unavailable` response annotation and
//!    one warning per such list, naming it and the sessions the results
//!    came from. A layer never fails the merge.
//!
//! Warnings from a layer, and its response annotations, carry the prefix
//! `[<session>] `. The caller's own session's warnings are unchanged, so a
//! merge whose layers all degrade answers exactly the caller's own recall
//! plus the degradation lines.
//!
//! ## Cost
//!
//! Keys are matched through a hash map. Holder-vector comparisons are
//! bounded by `MAX_VECTOR_DEDUPE_PAIRS` per merge (a `top_k` near the
//! 2048 limit would otherwise mean millions of 1024-wide dot products);
//! past it, only canonical keys dedupe.
//!
//! ## Calibration
//!
//! [`DEFAULT_LAYER_WEIGHT`] and [`DEFAULT_LAYER_MIN_SIMILARITY`] are
//! measured on BGE-M3 in #157 (see `evidence/157-layer-tuning/`).
//! Keywords do not bypass the absolute cosine floor: shared vocabulary
//! alone admitted unrelated general rules. The weight stays 0.5 so admitted
//! rules still fit the merged context. An unset floor is calibrated per
//! embedding contract (#87, [`crate::embed::calibration`]): a measured
//! contract (EmbeddingGemma 2 at 768 dims: 0.72) replaces 0.50 at recall
//! time. Both knobs remain configurable per layer, and a set floor wins.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::graph::canonical::{is_label, ordered_stems};
use crate::recall::candidates::LegScores;
use crate::recall::detail::{Annotation, AnnotationKind, DetailedHit, DetailedRecall};
use crate::recall::format::{self, ContextBlock};
use crate::types::{
    CanonizationStatus, ConceptType, NodeId, ProvisionalConfidence, RecallHit, SessionId, TopLegs,
};

/// The default merge weight of a layer: its hit at position `r` ranks as
/// `0.5 / r`, against `1 / r` for the caller's own session.
/// Retained by the BGE-M3 sweep in #157 to preserve rule visibility.
pub const DEFAULT_LAYER_WEIGHT: f64 = 0.5;

/// The default absolute vector-cosine floor of a layer, measured on BGE-M3
/// in #157. Keywords and warnings do not bypass it; anchored traversal does.
/// A contract with a calibration row uses its own floor instead (#87).
pub const DEFAULT_LAYER_MIN_SIMILARITY: f64 = 0.50;

/// The merge weight of the caller's own session.
pub(crate) const PRIMARY_WEIGHT: f64 = 1.0;

/// What dedupe compares for one hit, read from its session's graph after
/// the recall. `None` fields mean "unknown" and never match.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct HitIdentity {
    /// The key the concept is looked up under
    /// ([`crate::types::Concept::lookup_key`]): for an action (#385) the
    /// canonical key of its text.
    pub(crate) canonical_key: Option<String>,
    pub(crate) embedding: Option<Vec<f32>>,
    /// #375: the concept's type. Two labels with one key are one memory;
    /// any other pair also needs one word order.
    pub(crate) concept_type: Option<ConceptType>,
    /// #385: the concept is an action, a `Resource` that is not a label.
    pub(crate) action: bool,
    /// #375: the content's [`ordered_stems`], computed when the identity is
    /// read (it is not stored on the concept).
    pub(crate) order: Option<Vec<String>>,
}

impl HitIdentity {
    /// The identity of a concept as its session's graph holds it.
    pub(crate) fn of(c: &crate::types::Concept) -> Self {
        Self {
            canonical_key: Some(c.lookup_key().to_string()),
            embedding: c.embedding.clone(),
            concept_type: Some(c.concept_type),
            action: c.is_action(),
            order: Some(ordered_stems(&c.content)),
        }
    }

    /// Whether two hits with one canonical key are the same concept, as
    /// [`same_concept`](crate::graph::canonical::same_concept) decides
    /// within a session (#375; Lean `Statement.same`): the keys are equal,
    /// and both are labels or both have one word order. An unknown key,
    /// type or order never matches.
    fn same(&self, other: &Self) -> bool {
        let (Some(a), Some(b)) = (&self.canonical_key, &other.canonical_key) else {
            return false;
        };
        if a != b {
            return false;
        }
        let label = |i: &Self| !i.action && i.concept_type.is_some_and(is_label);
        (label(self) && label(other))
            || matches!((&self.order, &other.order), (Some(x), Some(y)) if x == y)
    }

    /// Whether `other` holds this hit's canonical key and is another
    /// concept: a statement in another word order, or a statement beside a
    /// label written in another order. Such a pair is never one memory,
    /// whatever their vectors say.
    fn opposes(&self, other: &Self) -> bool {
        self.canonical_key.is_some()
            && self.canonical_key == other.canonical_key
            && !self.same(other)
    }
}

/// One session's recall, ready to merge.
#[derive(Clone, Debug)]
pub(crate) struct TierRecall {
    pub(crate) recall: DetailedRecall,
    /// Parallel to `recall.hits`.
    pub(crate) identities: Vec<HitIdentity>,
}

/// One ranked list in tier order: the caller's own session first, then its
/// layers, nearest tier first.
#[derive(Clone, Debug)]
pub(crate) struct TierList {
    pub(crate) session: SessionId,
    /// `w` in the `w / rank` key. Finite and positive (the library
    /// boundary refuses anything else). A list of weight 0 would rank all
    /// its hits last and still fill free `top_k` slots.
    pub(crate) weight: f64,
    /// The per-layer floor (rule 1); `None` for the caller's own session.
    pub(crate) floor: Option<f64>,
    /// `None` when the session's recall was unavailable (rule 6).
    pub(crate) recall: Option<TierRecall>,
}

/// The merge's knobs that are not per list.
#[derive(Clone, Copy, Debug)]
pub(crate) struct MergeParams {
    /// Bound on merged non-forced hits.
    pub(crate) top_k: usize,
    /// The one token budget for the merged context.
    pub(crate) max_tokens: usize,
    /// Cosine at or above which two holder vectors are the same memory (the
    /// caller's `semantic_match_threshold`).
    pub(crate) dedupe_threshold: f64,
    /// The most holder-vector comparisons dedupe makes
    /// ([`MAX_VECTOR_DEDUPE_PAIRS`] outside tests).
    pub(crate) vector_pairs: usize,
}

/// Another tier's copy of a hit, dropped by dedupe in favour of the nearer
/// tier's copy.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayerCopy {
    /// The session the dropped copy is in.
    pub session: SessionId,
    /// The dropped copy's node id in that session.
    pub node_id: NodeId,
    /// #181: the members of that session skipped as redundant with the
    /// dropped copy (`[selection] skip_redundant`), in skip order; empty
    /// otherwise. Copies of the same memory in that session, so the hit's
    /// block names them like the copy (`also <id> in <session>`).
    pub skipped_redundant: Vec<crate::recall::redundancy::RedundantSkip>,
}

/// One hit of a layered recall.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct LayeredHit {
    /// The session this hit belongs to: the caller's own, or a layer. Its
    /// `node_id` (and short id) resolve in that session only.
    pub session: SessionId,
    /// The hit as its own session ranked it. `score` is that session's
    /// score: scores are not comparable across sessions, and the merged
    /// order is not monotone in `score`.
    pub hit: RecallHit,
    /// Copies of the same memory in farther tiers, dropped by dedupe.
    pub also: Vec<LayerCopy>,
    /// Whether the hit's whole block is in [`LayeredRecall::context`].
    pub included_in_context: bool,
    /// Whether the hit's block is in the context truncated, with a marker
    /// (#130). Only ever the first hit.
    pub truncated_in_context: bool,
    /// When the hit is in the result only as a contradiction companion
    /// (#19(c), #179), the ids of the hits of the same session it
    /// contradicts; empty otherwise. Such a hit holds no `top_k` slot.
    pub companion_of: Vec<NodeId>,
    /// #198: the newer concept of the same session this hit is suspected to
    /// be superseded by, when both are shown; `None` otherwise. Set whatever
    /// the `suspected_supersession_line` gate says: it is the structured
    /// form of the `Possibly superseded` line.
    pub possibly_superseded_by: Option<NodeId>,
    /// #181: the members of the hit's own session skipped as redundant with
    /// it (`[selection] skip_redundant`), in skip order; empty otherwise.
    /// Its block names them (`also <id>`).
    pub skipped_redundant: Vec<crate::recall::redundancy::RedundantSkip>,
    /// #146: up to three durable display names bound to this hit's concept
    /// in its session, in normalized-key order; empty when unnamed.
    pub names: Vec<String>,
}

/// The answer of [`Memory::recall_layered`](crate::Memory::recall_layered):
/// the merged hits of the caller's session and its layers, in merged order,
/// each naming its session, with one context under one budget.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct LayeredRecall {
    /// Merged hits, in merged order.
    pub hits: Vec<LayeredHit>,
    /// The rendered context block for the merged hits, within `max_tokens`.
    pub context: String,
    /// Warning lines: the caller's session's, then each layer's prefixed
    /// with `[<session>] `, then one line per unavailable layer.
    pub warnings: Vec<String>,
    /// The layers whose recall was unavailable, in tier order.
    pub unavailable_layers: Vec<SessionId>,
    /// The merged presentation model (hits, annotations, context flags),
    /// for the serve wire and the call ledger (#33 PR 3). Its `hits` and
    /// `detailed` are parallel to [`Self::hits`]. Its `legs` map holds the
    /// caller's own session's hits only: node ids are unique within a
    /// session, not across sessions (the #33 split replicates identity
    /// nodes), so per-hit legs for every session are in [`Self::hit_legs`].
    #[allow(dead_code)] // read by the serve wire and ledger in #33 PR 3
    pub(crate) detail: DetailedRecall,
    /// Phase-1 leg scores per merged hit, parallel to [`Self::hits`]; `None`
    /// for a hit with no leg score (expansion or traversal).
    #[allow(dead_code)] // read by the call ledger in #33 PR 3
    pub(crate) hit_legs: Vec<Option<LegScores>>,
    /// #380: whether a warning line of the hit, or of a copy of it that was
    /// merged into it, is in [`Self::warnings`]; parallel to [`Self::hits`].
    /// Set where the lines are put there, by the session each comes from: two
    /// sessions can have lines of one text, so the text alone does not say
    /// whose line was sent.
    pub(crate) line_sent: Vec<bool>,
    /// #256: the caller's own session's best per-leg scores. Never blended
    /// with a layer's: a layer is another store, of another size.
    pub top_legs: TopLegs,
    /// #256: the provisional combined value of [`Self::top_legs`], when it
    /// can be computed (see [`ProvisionalConfidence`]). The caller's own
    /// session's only.
    pub confidence: Option<ProvisionalConfidence>,
    /// #256: each available layer's own best per-leg scores, in tier order
    /// (an unavailable layer has no entry). Each layer's recall scored them
    /// against its own concepts with the caller's query, so they cost
    /// nothing extra; they are over every candidate the layer's legs
    /// scored, admitted past its floor or not (#254). Empty for an
    /// unlayered recall.
    pub layer_top_legs: Vec<LayerTopLegs>,
    /// #257: the graph count for each layer considered for the merge.
    /// Ledger only. Unavailable layers have no count.
    pub(crate) layer_concept_counts: BTreeMap<String, Option<usize>>,
}

/// One layer's best per-leg scores in a layered recall (#256).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct LayerTopLegs {
    /// The layer.
    pub session: SessionId,
    /// Its legs' best scores, as [`TopLegs`] defines them. A layer runs no
    /// recent leg.
    #[serde(flatten)]
    pub top_legs: TopLegs,
}

impl LayeredRecall {
    /// An unlayered recall's answer, unchanged: every hit is `session`'s,
    /// and `context` and `warnings` are the recall's own.
    pub(crate) fn single(session: &SessionId, detail: DetailedRecall) -> Self {
        let hit_legs = detail
            .hits
            .iter()
            .map(|h| detail.legs.get(&h.node_id).copied())
            .collect();
        let sent = detail.warnings.iter().map(String::as_str).collect();
        let line_sent = detail
            .detailed
            .iter()
            .map(|d| any_sent(&d.annotations, &sent))
            .collect();
        let hits = detail
            .hits
            .iter()
            .zip(&detail.detailed)
            .map(|(hit, d)| LayeredHit {
                session: session.clone(),
                hit: hit.clone(),
                also: Vec::new(),
                included_in_context: d.included_in_context,
                truncated_in_context: d.truncated_in_context,
                companion_of: d.companion_of.clone(),
                possibly_superseded_by: d.possibly_superseded_by,
                skipped_redundant: d.skipped_redundant.clone(),
                names: d.names.clone(),
            })
            .collect();
        Self {
            hits,
            context: detail.context.clone(),
            warnings: detail.warnings.clone(),
            unavailable_layers: Vec::new(),
            top_legs: detail.top_legs,
            confidence: detail.confidence.clone(),
            layer_top_legs: Vec::new(),
            layer_concept_counts: BTreeMap::new(),
            detail,
            hit_legs,
            line_sent,
        }
    }
}

impl LayeredHit {
    /// The ids this hit's label prints as `also <id>`, in the order the
    /// label prints them, each with the session it resolves in: the members
    /// the hit's own session skipped as redundant with it, then each merged
    /// copy and what its session skipped for it. Only the printed ones: the
    /// members behind `+N more` are left out, by the same
    /// [`printed`](crate::recall::redundancy::printed) the label is built
    /// with. Recall feedback (#380) takes these as shown.
    pub(crate) fn printed_also(&self) -> Vec<crate::feedback::Also> {
        use crate::recall::redundancy::printed;
        let id = |session: &SessionId, node: NodeId| crate::feedback::Also {
            session: session.as_str().to_owned(),
            node,
        };
        let own = printed(&self.skipped_redundant)
            .iter()
            .map(|s| id(&self.session, s.node_id));
        let copies = self.also.iter().flat_map(|copy| {
            std::iter::once(id(&copy.session, copy.node_id)).chain(
                printed(&copy.skipped_redundant)
                    .iter()
                    .map(|s| id(&copy.session, s.node_id)),
            )
        });
        own.chain(copies).collect()
    }
}

impl LayeredRecall {
    /// The hits this answer shows the agent, for recall feedback (#380),
    /// read from what the answer is sent from and nothing else:
    ///
    /// * a hit whose whole block is in [`Self::context`], with the ids its
    ///   label prints beside it ([`LayeredHit::printed_also`]);
    /// * the first hit when its block is in the context truncated; its
    ///   `also` ids only when the cut kept the label line;
    /// * a hit whose block was cut, when a warning line about it was sent
    ///   ([`Self::line_sent`]): its own, or that of a copy merged into it,
    ///   which is the same memory. Its label was not printed, so no `also`
    ///   id. A structural recall keeps a hit's line in its block only, so its
    ///   cut hits are not shown.
    ///
    /// A hit cut by the budget without such a line is left out.
    pub(crate) fn shown(&self) -> Vec<crate::feedback::Shown> {
        use crate::feedback::{How, Shown};
        let label_printed = self.detail.truncation.is_some_and(|t| t.keeps_label());
        self.hits
            .iter()
            .zip(&self.line_sent)
            .enumerate()
            .filter_map(|(pos, (hit, &line_sent))| {
                let (how, also) = if hit.included_in_context {
                    (How::Whole, hit.printed_also())
                } else if hit.truncated_in_context {
                    let also = if label_printed {
                        hit.printed_also()
                    } else {
                        Vec::new()
                    };
                    (How::Truncated, also)
                } else if line_sent {
                    (How::Warned, Vec::new())
                } else {
                    return None;
                };
                Some(Shown {
                    pos,
                    session: hit.session.as_str().to_owned(),
                    node: hit.hit.node_id,
                    also,
                    how,
                })
            })
            .collect()
    }
}

/// Most holder-vector comparisons one merge makes before dedupe falls back
/// to canonical keys alone (see the module docs' Cost section). 65,536
/// comparisons of 1024-wide vectors is about 67 M multiply-adds.
pub(crate) const MAX_VECTOR_DEDUPE_PAIRS: usize = 65_536;

fn promoted(d: &DetailedHit) -> bool {
    matches!(
        d.status,
        Some(CanonizationStatus::Canonical | CanonizationStatus::Venerable)
    )
}

/// A hit is forced (kept beyond `top_k`, never past a floor) when it
/// carries a Conflict, Hot or Reservation annotation (design 2.2), a
/// contradiction annotation on a Canonical or Venerable hit (#19(c)), or a
/// contradicts annotation naming such a hit (its companion).
///
/// #179: an ordinary contradicted hit is not forced; it is shown when it
/// earns a merged slot. The companion of ordinary hits only is
/// [`is_pending`] instead.
fn is_forced(d: &DetailedHit, of: &[DetailedHit]) -> bool {
    d.annotations.iter().any(|a| match a.kind {
        AnnotationKind::Conflict | AnnotationKind::Hot | AnnotationKind::Reservation => true,
        AnnotationKind::Contradiction => promoted(d),
        AnnotationKind::Contradicts => d
            .contradicts
            .iter()
            .any(|t| of.iter().any(|o| o.node_id == *t && promoted(o))),
        _ => false,
    })
}

/// A companion of ordinary contradicted hits only (#179): shown after the
/// walk if one of them is.
fn is_pending(d: &DetailedHit, of: &[DetailedHit]) -> bool {
    !is_forced(d, of)
        && d.annotations
            .iter()
            .any(|a| a.kind == AnnotationKind::Contradicts)
}

/// Whether a session's recall answered a dependency question by traversal
/// (its anchor resolved in that session's graph).
fn is_anchored(recall: &DetailedRecall) -> bool {
    recall
        .response_annotations
        .iter()
        .any(|a| a.kind == AnnotationKind::Traversal)
}

/// Rule 1's leg-evidence test for a layer hit.
fn has_evidence(legs: Option<&LegScores>, floor: f64) -> bool {
    legs.is_some_and(|l| l.vector.is_some_and(|v| v >= floor))
}

/// Holder-vector sameness.
fn same_vector(a: &[f32], b: &[f32], threshold: f64) -> bool {
    a.len() == b.len() && !a.is_empty() && f64::from(crate::embed::cosine(a, b)) >= threshold
}

/// The `[<session>] ` prefix on a layer's warning lines.
fn prefixed(session: &SessionId, line: &str) -> String {
    format!("[{session}] {line}")
}

/// Whether one of `annotations` is among `lines`, the warning lines that one
/// session sends (#380). Both sides are of that one session: there a line's
/// text settles it, since a session sends the lines of all its hits, or, when
/// it answered by traversal, of none.
fn any_sent(annotations: &[Annotation], lines: &HashSet<&str>) -> bool {
    annotations.iter().any(|a| lines.contains(a.text.as_str()))
}

/// A candidate of the merge.
#[derive(Clone, Copy)]
struct Candidate {
    tier: usize,
    /// 0-based position in its session's own list.
    pos: usize,
    key: f64,
    forced: bool,
    /// #179: a contradicting companion of ordinary hits only. Not forced in
    /// the walk; added after it when one of the hits it contradicts was
    /// shown, so a shown contradicted hit is never without it and a
    /// companion is never shown for a hit the merge cut.
    pending: bool,
}

/// An emitted hit and the copies of the same memory merged into it.
struct Group {
    /// Walk position of the candidate that opened it: groups render in this
    /// order.
    order: usize,
    /// Opened past `top_k`: by a forced candidate, or as a pending
    /// companion after the walk. Then `Some` with the hits of its session
    /// it is a companion of (empty when forced for another reason).
    companion: Option<Vec<NodeId>>,
    /// The shown copy: the nearest tier's, except that a contradiction
    /// companion stays shown (its `companion_of` names hits of its own
    /// session).
    shown: (usize, usize),
    /// The other copies, in the order they joined.
    also: Vec<(usize, usize)>,
}

impl Group {
    fn members(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        std::iter::once(self.shown).chain(self.also.iter().copied())
    }

    fn has_tier(&self, tier: usize) -> bool {
        self.members().any(|(t, _)| t == tier)
    }

    /// Add a copy of the group's memory: shown when it is nearer, unless the
    /// shown copy is a contradiction companion.
    fn join(&mut self, m: (usize, usize)) {
        let pinned = self.companion.as_ref().is_some_and(|of| !of.is_empty());
        if m.0 < self.shown.0 && !pinned {
            let previous = std::mem::replace(&mut self.shown, m);
            self.also.push(previous);
        } else {
            self.also.push(m);
        }
    }
}

/// Merge `lists` (tier order, the caller's own session first) into one
/// layered recall. See the module docs for the rule.
pub(crate) fn merge<F>(lists: &[TierList], params: MergeParams, token_fn: F) -> LayeredRecall
where
    F: Fn(&str) -> usize,
{
    let recall_of = |tier: usize| lists[tier].recall.as_ref();
    let identity = |(tier, pos): (usize, usize)| -> Option<&HitIdentity> {
        recall_of(tier).and_then(|t| t.identities.get(pos))
    };

    // Rules 1 and 2: admission and keys.
    let mut candidates: Vec<Candidate> = Vec::new();
    for (tier, list) in lists.iter().enumerate() {
        let Some(t) = &list.recall else { continue };
        debug_assert_eq!(t.recall.hits.len(), t.recall.detailed.len());
        debug_assert_eq!(t.recall.hits.len(), t.identities.len());
        let anchored = is_anchored(&t.recall)
            && (tier == 0
                || recall_of(0)
                    .and_then(|p| p.recall.anchor.as_ref())
                    .is_none_or(|a| t.recall.anchor.as_ref() == Some(a)));
        let n = t.recall.hits.len().min(t.recall.detailed.len());
        for pos in 0..n {
            let hit = &t.recall.hits[pos];
            let admit = match list.floor {
                None => true,
                Some(floor) => anchored || has_evidence(t.recall.legs.get(&hit.node_id), floor),
            };
            if admit {
                candidates.push(Candidate {
                    tier,
                    pos,
                    key: list.weight / (pos as f64 + 1.0),
                    forced: is_forced(&t.recall.detailed[pos], &t.recall.detailed),
                    pending: is_pending(&t.recall.detailed[pos], &t.recall.detailed),
                });
            }
        }
    }

    // Rule 3: walk in merged order; dedupe against emitted groups; cut.
    candidates.sort_by(|a, b| {
        b.key
            .total_cmp(&a.key)
            .then(a.tier.cmp(&b.tier))
            .then(a.pos.cmp(&b.pos))
    });
    let mut groups: Vec<Group> = Vec::new();
    let mut by_key: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut cut_by_key: HashMap<&str, Vec<(usize, usize)>> = HashMap::new();
    let mut vector_budget = params.vector_pairs;
    let mut slots = 0usize;
    let mut pending: Vec<(usize, (usize, usize))> = Vec::new();
    // #129 review: a repository-scoped path is its exact key. Two
    // repositories' `README.md` embed alike, so a scoped copy joins a
    // group only by an equal key, never by vector, and no copy joins a
    // scoped one by vector.
    let scoped = |i: Option<&HitIdentity>| {
        i.and_then(|i| i.canonical_key.as_deref())
            .is_some_and(crate::graph::resource::is_scoped_key)
    };
    // #375: a group takes a candidate only when no member holds the
    // candidate's key as another concept (Lean `Statement.dedupe_same`,
    // `dedupe_joins`). This guards the key leg, the vector leg and the cut
    // copies alike: a statement and the same words in another order embed
    // alike, so cosine alone would fold one into the other.
    let opposed = |m: (usize, usize), group: &Group| {
        identity(m).is_some_and(|mi| {
            group
                .members()
                .any(|x| identity(x).is_some_and(|xi| mi.opposes(xi)))
        })
    };
    for (order, c) in candidates.into_iter().enumerate() {
        let member = (c.tier, c.pos);
        let ci = identity(member);
        let mut found = ci
            .and_then(|ci| ci.canonical_key.as_deref())
            .and_then(|k| by_key.get(k))
            .and_then(|gs| {
                gs.iter()
                    .copied()
                    .find(|&g| !groups[g].has_tier(c.tier) && !opposed(member, &groups[g]))
            });
        if found.is_none()
            && !scoped(ci)
            && let Some(cv) = ci.and_then(|ci| ci.embedding.as_deref())
        {
            'groups: for (g, group) in groups.iter().enumerate() {
                if group.has_tier(c.tier) || opposed(member, group) {
                    continue;
                }
                for m in group.members() {
                    if scoped(identity(m)) {
                        continue;
                    }
                    let Some(mv) = identity(m).and_then(|i| i.embedding.as_deref()) else {
                        continue;
                    };
                    if vector_budget == 0 {
                        break 'groups;
                    }
                    vector_budget -= 1;
                    if same_vector(cv, mv, params.dedupe_threshold) {
                        found = Some(g);
                        break 'groups;
                    }
                }
            }
        }
        let g = match found {
            Some(g) => {
                groups[g].join(member);
                g
            }
            None => {
                if !c.forced {
                    if slots >= params.top_k {
                        if c.pending {
                            // Settled after the walk, by its targets.
                            // Remembered by key too, so a copy of the same
                            // memory emitted later absorbs it like any cut
                            // nearer copy.
                            pending.push((order, member));
                            if let Some(k) = ci.and_then(|ci| ci.canonical_key.as_deref()) {
                                cut_by_key.entry(k).or_default().push(member);
                            }
                            continue;
                        }
                        // Cut, but remembered by key: a forced farther copy
                        // emitted later is still shown as this nearer one.
                        if let Some(k) = ci.and_then(|ci| ci.canonical_key.as_deref()) {
                            cut_by_key.entry(k).or_default().push(member);
                        }
                        continue;
                    }
                    slots += 1;
                }
                let companion = c.forced.then(|| {
                    recall_of(c.tier)
                        .map(|t| t.recall.detailed[c.pos].companion_of.clone())
                        .unwrap_or_default()
                });
                groups.push(Group {
                    order,
                    companion,
                    shown: member,
                    also: Vec::new(),
                });
                groups.len() - 1
            }
        };
        if let Some(k) = ci.and_then(|ci| ci.canonical_key.as_deref()) {
            let entry = by_key.entry(k).or_default();
            if !entry.contains(&g) {
                entry.push(g);
            }
            if let Some(cut) = cut_by_key.get_mut(k) {
                let group = &mut groups[g];
                cut.retain(|&m| {
                    if group.has_tier(m.0) || opposed(m, group) {
                        return true;
                    }
                    group.join(m);
                    false
                });
            }
        }
    }

    // #179: a pending companion is shown, beyond `top_k`, when a hit of its
    // own session that it contradicts reached the answer; otherwise it stays
    // cut. One level only: adding one never adds another.
    if !pending.is_empty() {
        let reached: HashSet<(usize, NodeId)> = groups
            .iter()
            .flat_map(Group::members)
            .filter_map(|(t, p)| Some((t, recall_of(t)?.recall.hits.get(p)?.node_id)))
            .collect();
        for (order, member) in pending {
            let (tier, pos) = member;
            let Some(t) = recall_of(tier) else { continue };
            if groups.iter().any(|g| g.members().any(|m| m == member)) {
                continue; // absorbed by a later copy of the same memory
            }
            let of: Vec<NodeId> = t.recall.detailed[pos]
                .contradicts
                .iter()
                .copied()
                .filter(|target| reached.contains(&(tier, *target)))
                .collect();
            if of.is_empty() {
                continue;
            }
            // A copy of the same memory already shown from another layer
            // (equal key, or near vector within the walk's budget) takes it
            // as a copy: the memory is in the answer already.
            let ci = identity(member);
            let mut found = ci
                .and_then(|ci| ci.canonical_key.as_deref())
                .and_then(|k| by_key.get(k))
                .and_then(|gs| {
                    gs.iter()
                        .copied()
                        .find(|&g| !groups[g].has_tier(tier) && !opposed(member, &groups[g]))
                });
            if found.is_none()
                && !scoped(ci)
                && let Some(cv) = ci.and_then(|ci| ci.embedding.as_deref())
            {
                'near: for (g, group) in groups.iter().enumerate() {
                    if group.has_tier(tier) || opposed(member, group) {
                        continue;
                    }
                    for m in group.members() {
                        if scoped(identity(m)) {
                            continue;
                        }
                        let Some(mv) = identity(m).and_then(|i| i.embedding.as_deref()) else {
                            continue;
                        };
                        if vector_budget == 0 {
                            break 'near;
                        }
                        vector_budget -= 1;
                        if same_vector(cv, mv, params.dedupe_threshold) {
                            found = Some(g);
                            break 'near;
                        }
                    }
                }
            }
            if let Some(g) = found {
                groups[g].join(member);
                continue;
            }
            let mut group = Group {
                order,
                companion: Some(of),
                shown: member,
                also: Vec::new(),
            };
            // Cut copies of the same memory in other layers join it as
            // copies. The companion stays the shown copy, even against a
            // nearer one: its `companion_of` names hits of its own session.
            if let Some(cut) = ci
                .and_then(|ci| ci.canonical_key.as_deref())
                .and_then(|k| cut_by_key.get_mut(k))
            {
                cut.retain(|&m| {
                    if m == member || group.has_tier(m.0) || opposed(m, &group) {
                        return true;
                    }
                    group.join(m);
                    false
                });
            }
            groups.push(group);
        }
        groups.sort_by_key(|g| g.order);
    }

    // Every (tier, pos) whose copy reached the answer, shown or as `also`.
    let mut contributed: Vec<Vec<bool>> = lists
        .iter()
        .map(|l| vec![false; l.recall.as_ref().map_or(0, |t| t.recall.hits.len())])
        .collect();
    for g in &groups {
        for (t, p) in g.members() {
            contributed[t][p] = true;
        }
    }

    // #198: the hits the merged answer shows, by tier. A suspected pair is
    // named only when both of its concepts are shown (the newer one in its
    // own session's copy); a pair the merge split keeps neither the line
    // nor the field, and its line leaves `warnings` too.
    let shown_by_tier: HashSet<(usize, NodeId)> = groups
        .iter()
        .filter_map(|g| {
            let (t, p) = g.shown;
            Some((t, recall_of(t)?.recall.hits.get(p)?.node_id))
        })
        .collect();
    let mut split_pairs: Vec<(usize, String)> = Vec::new();

    // Rule 4: re-render and cut once.
    let mut hits = Vec::with_capacity(groups.len());
    let mut detailed = Vec::with_capacity(groups.len());
    let mut blocks = Vec::with_capacity(groups.len());
    let mut sessions = Vec::with_capacity(groups.len());
    let mut tiers = Vec::with_capacity(groups.len());
    let mut alsos = Vec::with_capacity(groups.len());
    let mut hit_legs = Vec::with_capacity(groups.len());
    let mut own_legs = HashMap::new();
    for g in &groups {
        let (tier, pos) = g.shown;
        let list = &lists[tier];
        let t = recall_of(tier).expect("shown from an available tier");
        let hit = &t.recall.hits[pos];
        let mut d = t.recall.detailed[pos].clone();
        d.included_in_context = false;
        d.truncated_in_context = false;
        // #179: `companion_of` says the hit holds no merged `top_k` slot.
        d.companion_of = g.companion.clone().unwrap_or_default();
        if let Some(by) = d.possibly_superseded_by
            && !shown_by_tier.contains(&(tier, by))
        {
            d.possibly_superseded_by = None;
            d.annotations.retain(|a| {
                let keep = a.kind != AnnotationKind::PossiblySuperseded;
                if !keep {
                    split_pairs.push((tier, a.text.clone()));
                }
                keep
            });
        }
        let also: Vec<LayerCopy> = g
            .also
            .iter()
            .map(|&(at, ap)| {
                let copy = &recall_of(at).expect("merged from an available tier").recall;
                LayerCopy {
                    session: lists[at].session.clone(),
                    node_id: copy.hits[ap].node_id,
                    // #181: what the copy's session skipped for it merges
                    // with it, not lost with the copy.
                    skipped_redundant: copy.detailed[ap].skipped_redundant.clone(),
                }
            })
            .collect();
        let mut meta = Vec::new();
        if tier > 0 {
            meta.push(format!("from {}", list.session));
        }
        // #181: what the hit's own session skipped as redundant with it;
        // those ids belong to the hit's session, like its own.
        meta.extend(crate::recall::redundancy::also_meta(&d.skipped_redundant));
        // #146: durable names belong to the hit's session, like its id.
        meta.extend(format::names_meta(&d.names));
        for a in &also {
            meta.push(format!(
                "also {} in {}",
                format::short_id(a.node_id),
                a.session
            ));
            meta.extend(crate::recall::redundancy::also_in_meta(
                &a.skipped_redundant,
                a.session.as_str(),
            ));
        }
        let lines: Vec<String> = d.annotations.iter().map(|a| a.text.clone()).collect();
        let scope = (tier > 0).then(|| list.session.to_string());
        blocks.push(block_with_meta(hit, &lines, &meta, scope));
        let legs = t.recall.legs.get(&hit.node_id).copied();
        if tier == 0
            && let Some(l) = legs
        {
            own_legs.insert(hit.node_id, l);
        }
        hit_legs.push(legs);
        hits.push(hit.clone());
        detailed.push(d);
        sessions.push(list.session.clone());
        tiers.push(tier);
        alsos.push(also);
    }
    let fitted = format::fit_blocks(&blocks, params.max_tokens, token_fn);
    let truncation = DetailedRecall::mark_context(&mut detailed, &fitted);
    let rendered = fitted.rendered();

    // Warnings and response annotations, tier by tier (rule 5, the prefix
    // rule and the traversal headline). A hit's lines leave `warnings` only
    // when no copy of it reached the answer.
    let mut warnings = Vec::new();
    let mut response_annotations = Vec::new();
    let mut unavailable = Vec::new();
    let mut line_sent = vec![false; groups.len()];
    for (tier, list) in lists.iter().enumerate() {
        let Some(t) = &list.recall else {
            unavailable.push(list.session.clone());
            continue;
        };
        let mut lines = t.recall.warnings.clone();
        for (_, text) in split_pairs.iter().filter(|(t, _)| *t == tier) {
            if let Some(i) = lines.iter().position(|l| l == text) {
                lines.remove(i);
            }
        }
        for (pos, d) in t.recall.detailed.iter().enumerate() {
            if contributed[tier].get(pos).copied().unwrap_or(false) {
                continue;
            }
            for a in &d.annotations {
                if let Some(i) = lines.iter().position(|l| *l == a.text) {
                    lines.remove(i);
                }
            }
        }
        let mut annotations = t.recall.response_annotations.clone();
        if tier > 0
            && recall_of(0)
                .and_then(|p| p.recall.anchor.as_ref())
                .is_some_and(|a| t.recall.anchor.as_ref() != Some(a))
        {
            for a in &annotations {
                if a.kind == AnnotationKind::Traversal {
                    lines.retain(|line| *line != a.text);
                }
            }
            annotations.retain(|a| a.kind != AnnotationKind::Traversal);
        }
        for a in annotations
            .iter_mut()
            .filter(|a| a.kind == AnnotationKind::Traversal)
        {
            let count = tiers[..rendered].iter().filter(|&&x| x == tier).count();
            let headline = crate::recall::dispatch::traversal_headline(count);
            if let Some(line) = lines.iter_mut().find(|l| **l == a.text) {
                *line = headline.clone();
            }
            a.text = headline;
        }
        // #380: `lines` is now what this session sends. A copy counts for
        // the hit it was merged into. The shown copy's lines are the merged
        // hit's, without the ones a split pair took (above).
        let sent = lines.iter().map(String::as_str).collect();
        for ((said, g), d) in line_sent.iter_mut().zip(&groups).zip(&detailed) {
            *said |= g.members().filter(|(t, _)| *t == tier).any(|member| {
                let own = member == g.shown;
                let d = if own { d } else { &t.recall.detailed[member.1] };
                any_sent(&d.annotations, &sent)
            });
        }
        if tier == 0 {
            warnings.extend(lines);
            response_annotations.extend(annotations);
        } else {
            warnings.extend(lines.iter().map(|l| prefixed(&list.session, l)));
            response_annotations.extend(
                annotations
                    .iter()
                    .map(|a| Annotation::new(a.kind, prefixed(&list.session, &a.text))),
            );
        }
    }
    if !unavailable.is_empty() {
        let available: Vec<String> = lists
            .iter()
            .filter(|l| l.recall.is_some())
            .map(|l| l.session.to_string())
            .collect();
        let from = match available.len() {
            0 => "no session".to_string(),
            1 => format!("{} only", available[0]),
            _ => available.join(", "),
        };
        for session in &unavailable {
            let text = format!("recall: layer {session} is unavailable; results are from {from}");
            response_annotations.push(Annotation::new(
                AnnotationKind::LayerUnavailable,
                text.clone(),
            ));
            warnings.push(text);
        }
    }

    let detail = DetailedRecall {
        concept_count: recall_of(0).and_then(|t| t.recall.concept_count),
        anchor: recall_of(0).and_then(|t| t.recall.anchor.clone()),
        hits,
        context: fitted.context,
        truncation,
        warnings,
        legs: own_legs,
        cold_start: lists
            .first()
            .and_then(|l| l.recall.as_ref())
            .is_some_and(|t| t.recall.cold_start),
        // #256: the caller's own session's, never a blend with a layer's.
        top_legs: recall_of(0).map(|t| t.recall.top_legs).unwrap_or_default(),
        confidence: recall_of(0).and_then(|t| t.recall.confidence.clone()),
        detailed,
        response_annotations,
    };
    let hits = detail
        .hits
        .iter()
        .zip(&detail.detailed)
        .zip(sessions)
        .zip(alsos)
        .map(|(((hit, d), session), also)| LayeredHit {
            session,
            hit: hit.clone(),
            also,
            included_in_context: d.included_in_context,
            truncated_in_context: d.truncated_in_context,
            companion_of: d.companion_of.clone(),
            possibly_superseded_by: d.possibly_superseded_by,
            skipped_redundant: d.skipped_redundant.clone(),
            names: d.names.clone(),
        })
        .collect();
    LayeredRecall {
        hits,
        context: detail.context.clone(),
        warnings: detail.warnings.clone(),
        unavailable_layers: unavailable,
        top_legs: detail.top_legs,
        confidence: detail.confidence.clone(),
        layer_top_legs: lists
            .iter()
            .skip(1)
            .filter_map(|l| {
                Some(LayerTopLegs {
                    session: l.session.clone(),
                    top_legs: l.recall.as_ref()?.recall.top_legs,
                })
            })
            .collect(),
        layer_concept_counts: lists
            .iter()
            .skip(1)
            .map(|layer| {
                (
                    layer.session.as_str().to_owned(),
                    layer.recall.as_ref().and_then(|t| t.recall.concept_count),
                )
            })
            .collect(),
        detail,
        hit_legs,
        line_sent,
    }
}

/// [`ContextBlock::for_hit`], with `meta` items appended inside the label's
/// closing parenthesis (`(score 0.42, id 1a2b3c4d, from general)`) and the
/// block's `scope` set. With no `meta` and no `scope` it is exactly
/// `for_hit`'s block, so the caller's own hits render as an unlayered
/// recall renders them.
pub(crate) fn block_with_meta(
    hit: &RecallHit,
    warnings: &[String],
    meta: &[String],
    scope: Option<String>,
) -> ContextBlock {
    let mut block = ContextBlock::for_hit(hit, warnings).with_meta(meta);
    block.scope = scope;
    block
}

#[cfg(test)]
mod tests;

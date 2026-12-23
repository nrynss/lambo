//! Phase-3 scoring, hot-list force-inclusion, and assembly to `max_tokens`
//! (spec §8) — the final read-path stage.
//!
//! `assemble` turns the phase-2 [`ExpandedSet`] into a `RecallResult`:
//! every member (required AND `chunk_group_id` siblings, "scored
//! independently") gets a final score, hot-listed members are force-included
//! after condition re-validation (except an ordinary concept whose only hot
//! payload is a contradiction, #179), and the rendered context is truncated
//! to the query's token budget.
//!
//! ## Scoring rule
//!
//! ```text
//! final_score = daemon_score × w_daemon + query_relevance × w_query
//! ```
//!
//! While a query-backed phase-1 concept is absent from the daemon score table
//! **and would be emitted** under query-only order (within `top_k`, or
//! force-included), all expanded members use `query_relevance × w_query` for
//! this recall. A fresh concept that cannot make the result in either mode
//! (its blended score is never above its query-only one, since its `d` is 0)
//! leaves the blend alone: removing the daemon share from every returned hit
//! for a candidate that is not shown would only cost ranking quality. Ranking
//! only the new member by its query score would promote fresh noise above an
//! established relevant concept with a low structural score. The temporary
//! query-only mode gives both the same ordering rule until the daemon scores
//! the new concept. An explicit daemon score of zero is present, not missing.
//! A daemon-only configuration (`w_query == 0`) continues to use daemon scores.
//! Once the daemon catches up, normal blended scoring resumes and ranks may
//! change. Canonical-first and hot-list force-inclusion still apply.
//!
//! Two consequences of cold order, by design:
//!
//! * **Traversal and sibling members score exactly 0** (their `q` is 0 and
//!   the daemon share is withheld), so they rank after every phase-1 hit.
//!   Phase 1 normally fills `top_k`, so a `traversal_depth > 0` recall made
//!   in the window usually returns no structural expansions; in the blend
//!   they compete at `w_daemon × d`.
//! * **Reservation holders the blend would show stay** (#79 review). A
//!   member with an active reservation that the blended order would emit is
//!   force-included in cold mode, so its Reservation warning is not lost to
//!   the window. A holder the blend would not show is not promoted, and the
//!   blend itself forces no holder.
//!
//! The scoring rule's terms:
//!
//! * **query_relevance** — the member's phase-1 candidate score: under the
//!   default [`FusionKind::Max`](crate::recall::fusion::FusionKind::Max) its
//!   highest raw leg score (BM25 for keyword hits), under `Rrf` its
//!   reciprocal-rank-fusion value in `[0, 1]` (#173). Members that were never
//!   phase-1 candidates — BFS-reached concepts and force-included
//!   `chunk_group_id` siblings — score **0.0**: they were not keyword hits,
//!   so phase 1 has no relevance evidence for them; their only signal is the
//!   daemon score. Siblings are deliberately scored this way (spec §8
//!   "force-included, scored independently"), not silently dropped.
//! * **daemon_score** — the [`ScoreTable`] lookup by node id. A node missing
//!   from the table scores **0.0** in normal blended mode. If a query-backed phase-1
//!   candidate that query-only order would emit lacks an entry, the temporary
//!   query-only rule above applies to every expanded member until the next
//!   daemon score table arrives.
//! * **weights** — [`RecallWeights`], sanitized like `ScoringWeights`: a
//!   non-finite or negative weight becomes `0.0`, so the final score is
//!   finite for every input.
//!
//! Hits are sorted by `final_score` descending, ties broken by canonical key
//! ascending then node id ascending (the same total order phase 1 uses),
//! **after** the canonical partition below.
//!
//! ## Canonical-first ordering (spec §10)
//!
//! Spec §10: "**Canonical nodes are:** eviction-immune; **always promoted
//! first** with `is_canonical=True`; marked `[canonical]` in recall output
//! with a blast-radius warning". The marker, the flag and the ⚑ warning
//! landed earlier; "always promoted first" had no owner in any phase plan, so
//! a Canonical concept that fell below the `top_k` cut was silently absent
//! from the read the whole tier exists to produce. Canonization decides what
//! is load-bearing; recall is where that decision is supposed to show up.
//!
//! So the sort key is `(is_canonical desc, final_score desc, canonical key
//! asc, node id asc)`: every Canonical member of the expanded set is ranked
//! ahead of every non-Canonical one, and score order applies within each
//! group. The key tie-break keeps equal-score members in one order across
//! runs (issue #2); the id stays as the final fallback because two
//! statements with the same words in another order share a key (#375), as
//! do Observations with one text and non-canonical synonym duplicates, and
//! interaction-adjacent members may lack the concept context entirely. For
//! members that share a key the order is fixed within one store and may
//! differ between runs (see [`tie_break_by_key`]).
//!
//! **Why ordering rather than a rank boost.** A boost is a magic constant
//! added to a formula spec §8 states exactly (`daemon_score × w_daemon +
//! query_relevance × w_query`) — it would make the reported `score` no longer
//! mean what the spec says it means, and it would not implement the rule
//! anyway: any *finite* boost can still be out-ranked by a high enough
//! non-canonical score, so "always" would hold only up to a tuning accident.
//! Partitioning is exact, keeps `score` honest, and needs no constant.
//!
//! **Why ordering rather than unbounded force-inclusion.** Hot-listed members
//! are force-included past `top_k` because a live conflict warning is
//! time-critical and rare. Canonical membership is neither: a session at its
//! `max_canonical_nodes=1000` ceiling would blow past every `top_k` and turn
//! the budget into the real output bound. Ranking first already guarantees
//! presence for the first `top_k` Canonicals, which is what "promoted first"
//! asks for; beyond that the token budget is the binding constraint and
//! honouring it is the point of phase 3.
//!
//! ## Hot-list force-include
//!
//! Before assembly the caller re-validates every expanded member that is on
//! the daemon's hot list **at the same `now` it passes here** (the `now` used
//! for everything else in the call: reservations, rendering), through
//! `HotList::revalidate_members` in `Daemon::recall_detailed`. The predicate
//! re-derives its recency window from that instant, so an entry whose window
//! elapsed between detection and this read is dropped there, and a surviving
//! entry's payload has just been rebuilt against `now`. Assemble takes the
//! resulting payload map and renders it directly, never a cached copy; it
//! does not touch the hot list itself, so recall does not depend on the
//! daemon. A member in the map is **force-included** when one of its
//! payloads forces (`forces`): every hot-list condition does, except a
//! contradiction of an ordinary concept (#179), which annotates the hit but
//! leaves its rank to decide whether it is shown. A forced member stays in
//! the hit list even beyond `top_k`, so a live conflict warning is never
//! truncated away by rank. A contradicted Canonical or Venerable member
//! also pulls in its contradicting concept, force-included too, even when
//! that concept is outside the expanded set (#19(c)). The per-entry
//! re-validation is a single neighborhood walk, so a handful of hot nodes
//! under the graph lock is cheap.
//!
//! ## Assembly to `max_tokens`
//!
//! The hit list holds the first `top_k` scored members plus every
//! force-included hot member, in final-score order. Each hit renders as a
//! whole block ([`crate::recall::format`]); the context is truncated to
//! `max_tokens` by keeping the **longest score-ordered prefix** of blocks
//! whose cumulative `token_fn` count fits — equivalently, whole
//! lowest-scoring blocks are dropped from the tail. A block is never split,
//! with one exception (#130): when the first block alone exceeds the budget,
//! its content is cut and marked `…`, its label is kept, and a
//! `[truncated: …; lambo_inspect <id> …]` line follows instead of an empty
//! context; nothing follows it. The cut is
//! the shared `format::fit_blocks`, which `dispatch` uses too. A dropped
//! block still appears in `RecallResult::hits` and contributes its warnings
//! (a warning is actionable regardless of the token budget; the caller
//! renders `context` and `warnings` separately).
//!
//! The default estimator is [`default_token_count`] (`ceil(bytes / 3.5)`);
//! callers pass their own `Fn(&str) -> usize` to override.

use std::collections::{HashMap, HashSet};

use crate::time::Timestamp;

use crate::config::RecallWeights;
use crate::graph::reserve::active_reservation;
use crate::graph::Graph;
use crate::recall::candidates::LegScores;
use crate::recall::detail::{Annotation, AnnotationKind, DetailedHit, DetailedRecall};
use crate::recall::expand::ExpandedSet;
use crate::recall::format;
use crate::recall::redundancy::{self, Redundancy, RedundantSkip};
use crate::types::{
    tie_break_by_key, CanonizationStatus, HotListPayload, Node, NodeId, RecallHit, RecallQuery,
    ScoreTable, Scored,
};

/// The built-in token estimator (see [`crate::recall::format`]).
pub use crate::recall::format::default_token_count;

/// Score + assemble the expanded set into the final recall result.
///
/// `phase1` is the phase-1 candidate list (query relevance source), `scores`
/// the daemon's [`ScoreTable`], `hot_payloads` the hot-list payloads of the
/// expanded members that survived re-validation (already rebuilt at `now`;
/// every member in it is force-included), `query` carries `top_k` /
/// `max_tokens`, and `now` is the caller's clock — pass the same instant the
/// hot list was re-validated at, and that every other time-sensitive read in
/// the recall uses (reservations).
#[cfg(test)]
#[allow(clippy::too_many_arguments)] // test and direct callers supply query-backed phase-1 hits
pub(crate) fn assemble<F>(
    graph: &Graph,
    expanded: &ExpandedSet,
    phase1: &[Scored<NodeId>],
    scores: &ScoreTable,
    hot_payloads: &HashMap<NodeId, Vec<HotListPayload>>,
    query: &RecallQuery,
    weights: RecallWeights,
    now: Timestamp,
    token_fn: F,
) -> DetailedRecall
where
    F: Fn(&str) -> usize,
{
    assemble_with_legs(
        graph,
        expanded,
        phase1,
        None,
        scores,
        hot_payloads,
        query,
        weights,
        crate::Config::default().canonization_edge_min_age,
        true,
        None,
        now,
        token_fn,
    )
}

/// Production assembly also receives phase-1 leg provenance. A recent-only
/// unscored hit is not evidence of a fresh match and cannot switch the whole
/// result to query-only ordering. `None` is for direct callers that already
/// supplied query-backed phase-1 hits.
///
/// `contradiction_min_age` is the session's evidence age floor
/// (`CycleParams::contradiction_evidence_min_age`), which the stale-citation
/// check (#207) passes to the contradiction detector at `now`.
///
/// `suspected_line` is whether a suspected-supersession pair (#198) is
/// shown as a `possibly_superseded` line, or as the structured
/// [`DetailedHit::possibly_superseded_by`] field only
/// ([`crate::recall::suspected::shows_line`]).
///
/// `redundancy` is `Some` when the session skips redundant members (#181,
/// [`crate::recall::redundancy`]); `None` assembles exactly as before.
#[allow(clippy::too_many_arguments)]
pub(crate) fn assemble_with_legs<F>(
    graph: &Graph,
    expanded: &ExpandedSet,
    phase1: &[Scored<NodeId>],
    legs: Option<&HashMap<NodeId, LegScores>>,
    scores: &ScoreTable,
    hot_payloads: &HashMap<NodeId, Vec<HotListPayload>>,
    query: &RecallQuery,
    weights: RecallWeights,
    contradiction_min_age: std::time::Duration,
    suspected_line: bool,
    redundancy: Option<Redundancy>,
    now: Timestamp,
    token_fn: F,
) -> DetailedRecall
where
    F: Fn(&str) -> usize,
{
    assemble_with_graph_relevance(
        graph,
        expanded,
        phase1,
        legs,
        None,
        scores,
        hot_payloads,
        query,
        weights,
        contradiction_min_age,
        suspected_line,
        redundancy,
        now,
        token_fn,
    )
}

/// Research seam for #175: direct candidates retain their own relevance and
/// provenance; only BFS-required graph-only concepts may receive `graph_relevance`.
/// Siblings and forced companions outside the BFS set do not acquire relevance.
/// Normal recall calls this through `assemble_with_legs` with no graph evidence.
#[allow(clippy::too_many_arguments)]
pub(crate) fn assemble_with_graph_relevance<F>(
    graph: &Graph,
    expanded: &ExpandedSet,
    phase1: &[Scored<NodeId>],
    legs: Option<&HashMap<NodeId, LegScores>>,
    graph_relevance: Option<&HashMap<NodeId, f64>>,
    scores: &ScoreTable,
    hot_payloads: &HashMap<NodeId, Vec<HotListPayload>>,
    query: &RecallQuery,
    weights: RecallWeights,
    contradiction_min_age: std::time::Duration,
    suspected_line: bool,
    redundancy: Option<Redundancy>,
    now: Timestamp,
    token_fn: F,
) -> DetailedRecall
where
    F: Fn(&str) -> usize,
{
    let (w_daemon, w_query) = (sane_weight(weights.w_daemon), sane_weight(weights.w_query));
    let relevance: HashMap<NodeId, f64> = phase1.iter().map(|s| (s.item, s.score)).collect();
    let graph_relevance: HashMap<NodeId, f64> = graph_relevance
        .map(|values| {
            expanded
                .required
                .iter()
                .filter_map(|member| {
                    (!relevance.contains_key(&member.item)
                        && matches!(graph.node(member.item), Some(Node::Concept(_))))
                    .then(|| values.get(&member.item).map(|v| (member.item, *v)))
                    .flatten()
                })
                .collect()
        })
        .unwrap_or_default();
    let daemon: HashMap<NodeId, f64> = scores.ranked.iter().map(|s| (s.item, s.score)).collect();
    // Only a real query-backed phase-1 concept can put recall in cold mode.
    // The recent-only leg is a flat floor, not evidence of a new match. BFS
    // members, siblings and stale vector ids do not trigger it either.
    // Presence matters: an explicit daemon zero has already been scored.
    let fresh_unscored = |id: NodeId| {
        relevance.contains_key(&id)
            && legs.is_none_or(|legs| {
                legs.get(&id)
                    .is_some_and(|leg| leg.keyword.is_some() || leg.vector.is_some())
            })
            && matches!(graph.node(id), Some(Node::Concept(_)))
            && !daemon.contains_key(&id)
    };
    let score_of = |id: NodeId, cold: bool| {
        // d and r are multiplied unguarded, so sanitize them like the weights
        // (module doc: final score is finite for every input - a non-finite
        // store-provided relevance must not poison the total order).
        let d = sane_weight(daemon.get(&id).copied().unwrap_or(0.0));
        let r = sane_weight(
            relevance
                .get(&id)
                .or_else(|| graph_relevance.get(&id))
                .copied()
                .unwrap_or(0.0),
        );
        let daemon_part = if cold { 0.0 } else { d * w_daemon };
        (d, r, daemon_part, daemon_part + r * w_query)
    };
    // #19(c): a contradicted Canonical or Venerable hit is force-included
    // and pulls its contradicting concept in beside it, force-included too
    // (it lifts `top_k`, never a layer floor; the token budget still applies
    // to its block). An ordinary contradicted hit (#179) is not forced: its
    // companion is added below, once the hit has earned its own slot.
    let forced_companions = contradiction_companions(graph, hot_payloads);
    let expanded_ids: HashSet<NodeId> = expanded
        .required
        .iter()
        .chain(expanded.siblings.iter())
        .map(|s| s.item)
        .collect();
    let mut extra: Vec<NodeId> = forced_companions
        .keys()
        .copied()
        .filter(|id| !expanded_ids.contains(id))
        .collect();
    extra.sort_by_key(|id| id.0);
    let scored = |cold: bool| -> Vec<Scored<NodeId>> {
        let mut members: Vec<Scored<NodeId>> = expanded
            .required
            .iter()
            .chain(expanded.siblings.iter())
            .map(|s| s.item)
            .chain(extra.iter().copied())
            .map(|id| Scored::new(id, score_of(id, cold).3))
            .collect();
        rank_members(graph, &mut members);
        members
    };
    let hot = |id: NodeId| forces(graph, id, hot_payloads) || forced_companions.contains_key(&id);
    let superseded = superseded_by(graph);
    // #207: one writer timeline for every stale-citation check below, built
    // only if some shown hit cites a concept with an inbound contradiction,
    // and one verdict per cited concept, however many shown hits cite it.
    let timeline = crate::daemon::conflict::SharedTimeline::new();
    let mut stale_memo: HashMap<NodeId, Option<crate::daemon::contradiction::ContradictionHit>> =
        HashMap::new();
    // #181: a member that would carry a warning line of its own is never
    // skipped as redundant; the copy kept may not carry the same warning.
    // #308: the ⚑ load-bearing line counts, read from the predicate the
    // hit loop below renders it from (`format::load_bearing`): the line
    // states the member's own blast radius, which a kept copy's line does
    // not. Asked only of a member some signal found redundant. A suspected
    // replacement (#198) counts whether or not it ends up shown, since
    // membership is not final here.
    let mut warns = |id: NodeId| {
        matches!(graph.node(id), Some(Node::Concept(c)) if format::load_bearing(c))
            || hot_payloads.get(&id).is_some_and(|p| !p.is_empty())
            || active_reservation(graph, id, now).is_some()
            || in_suspected_pair(graph, id)
            || (superseded.contains_key(&id)
                && !matches!(
                    graph.node(id),
                    Some(Node::Concept(c)) if c.canonization_status == CanonizationStatus::Canonical
                ))
            || !crate::daemon::contradiction::stale_citations_memo(
                graph,
                id,
                contradiction_min_age,
                now,
                &timeline,
                &mut stale_memo,
            )
            .is_empty()
    };
    let mut selection = redundancy.as_ref().map(|r| Selection {
        redundancy: r,
        warns: &mut warns,
        verdicts: HashMap::new(),
    });
    let any_fresh = w_query > 0.0
        && expanded
            .required
            .iter()
            .chain(expanded.siblings.iter())
            .any(|s| fresh_unscored(s.item));
    // A member with an active reservation (soft lock) that the blend
    // would show keeps its slot, and so its Reservation warning, in cold
    // mode: the warning is about the concept, not its rank, and cold order
    // must not drop it for the length of the window. A holder the blend
    // would not show either is not promoted.
    let reserved_keep: HashSet<NodeId> = if any_fresh {
        emitted(graph, &scored(false), hot, query.top_k, selection.as_mut())
            .hits
            .into_iter()
            .map(|s| s.item)
            .filter(|id| active_reservation(graph, *id, now).is_some())
            .collect()
    } else {
        HashSet::new()
    };
    let cold_forced = |id: NodeId| hot(id) || reserved_keep.contains(&id);
    // Cold mode is worth its cost only when an unscored fresh concept
    // could be SHOWN. Under the blend its d is 0, so it ranks no higher than
    // under query-only order; if query-only order would not emit it within
    // top_k, neither mode can, and every returned hit keeps its daemon share.
    let cold = any_fresh
        && emitted(
            graph,
            &scored(true),
            cold_forced,
            query.top_k,
            selection.as_mut(),
        )
        .hits
        .iter()
        .any(|s| fresh_unscored(s.item));
    // Forcing the kept holders only in cold mode: in the blend they already
    // hold their slots, and a forced member would free one for another hit.
    let forced = |id: NodeId| if cold { cold_forced(id) } else { hot(id) };

    // Score every member independently; `scored` ranks them with
    // `rank_members`: Canonical first, then final score desc, then canonical
    // key asc, then node id asc.
    let members = scored(cold);
    for s in &members {
        let (d, r, daemon_part, _) = score_of(s.item, cold);
        // Instrumentation (default-invisible trace): attribute the final
        // score to its arms. A member with `r == 0` was never a phase-1
        // candidate — it reached the assembled block purely by structural
        // expansion (BFS over structural edges / chunk-group siblings), so it
        // contributes `d*w_daemon` (the structural arm) and nothing to the
        // query arm. A member with `r > 0` carries a query-relevance arm
        // (lexical keyword BM25 / vector similarity / recent flat score).
        // The arm/content formatting and the `graph.node` lookup run only when
        // a trace subscriber is present - never per-member with tracing
        // disabled.
        if tracing::enabled!(target: "lambo::recall", tracing::Level::TRACE) {
            let arm = if r > 0.0 && relevance.contains_key(&s.item) {
                "lexical/vector"
            } else if r > 0.0 {
                "graph"
            } else {
                "structural"
            };
            let content = match graph.node(s.item) {
                Some(Node::Concept(c)) => c.content.as_str(),
                _ => "<non-concept>",
            };
            tracing::trace!(
                target: "lambo::recall",
                phase = "assemble",
                node = %s.item,
                content = %content,
                arm = arm,
                daemon = d,
                relevance = r,
                w_daemon = w_daemon,
                w_query = w_query,
                cold = cold,
                contrib_daemon = daemon_part,
                contrib_query = r * w_query,
                final = s.score,
                "recall arm {arm}: {content} daemon={d}*{w_daemon} relevance={r}*{w_query} final={}",
                s.score
            );
        }
    }
    // top_k normal members (counted by VALID emitted hits — a graph-missing
    // member such as a stale durable-vector id must not consume a top_k
    // slot), plus every force-included hot member, in score order.
    // Blast radii for every canonical hit, computed ONCE.
    let radii = format::blast_radii(graph);
    let mut hits: Vec<RecallHit> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut detailed: Vec<DetailedHit> = Vec::new();
    // Block per emitted hit, score order.
    let mut hit_blocks: Vec<format::ContextBlock> = Vec::new();
    let emission = emitted(graph, &members, forced, query.top_k, selection.as_mut());
    let mut skipped = emission.skipped;
    let shown = with_ordinary_companions(
        graph,
        emission.hits,
        hot_payloads,
        &forced_companions,
        |id| score_of(id, cold).3,
    );
    // What the result shows, read after membership is final. #198: a
    // suspected pair is named only when both of its concepts are in it.
    let shown_ids: HashSet<NodeId> = shown.hits.iter().map(|s| s.item).collect();
    // #181: a skipped member the companion step brought back (it
    // contradicts a shown hit) is a hit of its own, not a copy named on the
    // kept one, so no skip list lists anything in the result.
    for list in skipped.values_mut() {
        list.retain(|s| !shown_ids.contains(&s.node_id));
    }
    for s in shown.hits {
        let Some(Node::Concept(c)) = graph.node(s.item) else {
            continue; // `emitted` yields graph concepts only
        };

        let canonical = format::load_bearing(c);
        let hit = RecallHit {
            node_id: c.id,
            content: c.content.clone(),
            concept_type: Some(c.concept_type),
            score: s.score,
            is_canonical: canonical,
            blast_radius: if canonical {
                Some(radii.get(&c.id).copied().unwrap_or(0))
            } else {
                None
            },
            repo_scope: crate::graph::resource::repo_scope_of_key(&c.canonical_key),
        };
        // The full status comes from the SAME graph snapshot the hit was
        // assembled from (never reconstructed from `is_canonical` or a later
        // store read), and each typed warning is attached here, where its
        // producer is still known, BEFORE the flat `warnings` extend below.
        // Status `None` is carried as absent (the wire contract).
        let mut detailed_hit = DetailedHit::new(
            &hit,
            (c.canonization_status != CanonizationStatus::None).then_some(c.canonization_status),
        );
        detailed_hit.names = graph.display_names(c.id);
        if let Some(s) = skipped.get(&c.id) {
            detailed_hit.skipped_redundant = s.clone();
        }

        // Warning lines for this hit: ⚑ (canonical), hot-list conditions,
        // then the active reservation (soft lock). Each line carries its
        // pinned kind alongside the rendered text.
        let mut lines: Vec<String> = Vec::new();
        if let Some(count) = hit.blast_radius {
            let text = format::blast_radius_warning(count);
            detailed_hit
                .annotations
                .push(Annotation::new(AnnotationKind::LoadBearing, text.clone()));
            lines.push(text);
        }
        if let Some(payloads) = hot_payloads.get(&c.id) {
            for p in payloads {
                let (kind, text) = match p {
                    HotListPayload::Conflict { .. } => {
                        (AnnotationKind::Conflict, format::hot_warning(p))
                    }
                    HotListPayload::HighRisk { .. }
                    | HotListPayload::Drift { .. }
                    | HotListPayload::Stale { .. } => (AnnotationKind::Hot, format::hot_warning(p)),
                    HotListPayload::Contradiction { by, writer, at } => (
                        AnnotationKind::Contradiction,
                        format::contradiction_warning(
                            *by,
                            writer,
                            *at,
                            same_session_concept(graph, c, *by).map(|b| b.content.as_str()),
                        ),
                    ),
                };
                detailed_hit
                    .annotations
                    .push(Annotation::new(kind, text.clone()));
                lines.push(text);
            }
        }
        if let Some(targets) = shown.companions.get(&c.id) {
            detailed_hit.contradicts = targets.clone();
            for target in targets {
                let Some(Node::Concept(t)) = graph.node(*target) else {
                    continue;
                };
                let text = format::contradicts_warning(t.id, &t.content);
                detailed_hit
                    .annotations
                    .push(Annotation::new(AnnotationKind::Contradicts, text.clone()));
                lines.push(text);
            }
        }
        if shown.forced.contains(&c.id) {
            detailed_hit.companion_of = shown.companions.get(&c.id).cloned().unwrap_or_default();
        }
        // #207: stale by dependency. A warning only: nothing is forced or
        // added, so membership and order are exactly as without it.
        for text in stale_citation_lines(
            graph,
            c.id,
            contradiction_min_age,
            now,
            &timeline,
            &mut stale_memo,
        ) {
            detailed_hit.annotations.push(Annotation::new(
                AnnotationKind::RestsOnContradicted,
                text.clone(),
            ));
            lines.push(text);
        }
        // #198: suspected supersession, when the suspected replacement is
        // shown too. A warning only, at most one per hit; the structured
        // field is set whether or not the line is shown.
        if let Some(by) = possibly_superseded_by(graph, c, &shown_ids) {
            detailed_hit.possibly_superseded_by = Some(by.id);
            if suspected_line {
                let text = format::possibly_superseded_warning(by.id, &by.content);
                detailed_hit.annotations.push(Annotation::new(
                    AnnotationKind::PossiblySuperseded,
                    text.clone(),
                ));
                lines.push(text);
            }
        }
        // #20: history, after the live lines. Not a hot-list condition and
        // never forced: it annotates a hit that is already in the result.
        if c.canonization_status != CanonizationStatus::Canonical
            && let Some((by, at)) = superseded.get(&c.id)
        {
            let by_content = same_session_concept(graph, c, *by).map(|b| b.content.as_str());
            let text = format::superseded_warning(*by, *at, by_content);
            detailed_hit
                .annotations
                .push(Annotation::new(AnnotationKind::Superseded, text.clone()));
            lines.push(text);
        }
        if let Some(r) = active_reservation(graph, c.id, now) {
            let text = format::reservation_warning(r);
            detailed_hit
                .annotations
                .push(Annotation::new(AnnotationKind::Reservation, text.clone()));
            lines.push(text);
        }

        // Warning lines reflect the included hit set, independent of the token
        // budget (see module docs); a block truncated from the context still
        // reports its conditions.
        // #181: the members skipped as redundant with this hit are named
        // in its label (`also <id>`), so the reader can inspect them.
        let block = format::ContextBlock::for_hit(&hit, &lines)
            .with_meta(&redundancy::also_meta(&detailed_hit.skipped_redundant))
            .with_meta(&format::names_meta(&detailed_hit.names));
        warnings.extend(lines);
        hit_blocks.push(block);
        hits.push(hit);
        detailed.push(detailed_hit);
    }

    // Context: the shared budget cut (`format::fit_blocks`): the longest
    // ranked prefix of whole blocks, measured on the ACTUAL joined text
    // (separators included) so the rendered output is within budget; a
    // lower-ranked block never follows a skipped one; a first block too long
    // on its own is truncated with a marker naming its id instead of leaving
    // the context empty (#130).
    let fitted = format::fit_blocks(&hit_blocks, query.max_tokens, &token_fn);

    // `included_in_context` is recorded AT the token-budget cut — true
    // exactly for the longest ranked prefix of hits whose complete rendered
    // blocks appear in the context. Every hit stays in `hits`; later ones
    // report `false` (their annotations remain, token exclusion never
    // discards them). A truncated first block is not complete, so it reports
    // `false` with `truncated_in_context` set.
    let truncation = DetailedRecall::mark_context(&mut detailed, &fitted);

    DetailedRecall {
        concept_count: Some(graph.concept_count()),
        anchor: None,
        hits,
        context: fitted.context,
        truncation,
        warnings,
        // Attached by the caller, which owns the phase-1 result this
        // assembly ran over. Assembly itself sees only the expanded member
        // list, so inventing legs here would mean guessing.
        legs: Default::default(),
        cold_start: cold,
        // #256: attached by the caller too, from the same phase-1 result.
        top_legs: Default::default(),
        confidence: None,
        detailed,
        response_annotations: Vec::new(),
    }
}

/// `id` as a concept of `of`'s own session, or `None` (#19(c): a
/// contradiction never reaches across sessions, so neither does recall).
fn same_session_concept<'g>(
    graph: &'g Graph,
    of: &crate::types::Concept,
    id: NodeId,
) -> Option<&'g crate::types::Concept> {
    match graph.node(id) {
        Some(Node::Concept(c)) if c.session_id == of.session_id && c.id != of.id => Some(c),
        _ => None,
    }
}

/// The shown concept suspected of replacing `of` without declaring it
/// (#198): a source of a `SuspectedSupersedes` edge into `of`, of `of`'s
/// session, in `shown`. With several, the newest by the trigger's clock
/// ([`crate::graph::suspected::dated_at`]), then the smallest id, so the
/// line is deterministic and there is at most one per hit.
fn possibly_superseded_by<'g>(
    graph: &'g Graph,
    of: &crate::types::Concept,
    shown: &HashSet<NodeId>,
) -> Option<&'g crate::types::Concept> {
    graph
        .in_neighbors_typed(of.id, crate::types::EdgeType::SuspectedSupersedes)
        .into_iter()
        .filter(|id| shown.contains(id))
        .filter_map(|id| same_session_concept(graph, of, id))
        .max_by(|a, b| {
            crate::graph::suspected::dated_at(graph, a)
                .cmp(&crate::graph::suspected::dated_at(graph, b))
                .then_with(|| b.id.0.cmp(&a.id.0))
        })
}

/// Whether `id` is either end of a suspected pair of its own session
/// (#198). The older end may carry a [`possibly_superseded_by`] annotation,
/// which needs its replacement shown; so neither end is skipped as
/// redundant (#181).
fn in_suspected_pair(graph: &Graph, id: NodeId) -> bool {
    let Some(Node::Concept(of)) = graph.node(id) else {
        return false;
    };
    let ty = crate::types::EdgeType::SuspectedSupersedes;
    graph
        .in_neighbors_typed(id, ty)
        .into_iter()
        .chain(graph.out_neighbors_typed(id, ty))
        .any(|other| same_session_concept(graph, of, other).is_some())
}

/// The stale-by-dependency lines of one hit (#207): one per contradicted
/// concept its own `depends_on` cites
/// ([`crate::daemon::contradiction::stale_citations`]), in the cited
/// concepts' id order, at most [`format::STALE_CITATION_LINES`] of them,
/// then one overflow line counting the rest. Empty for a hit that cites
/// nothing contradicted, so its block is unchanged. `memo` holds the
/// assembly's verdict per cited concept, so hits citing one concept
/// evaluate it once.
fn stale_citation_lines(
    graph: &Graph,
    hit: NodeId,
    min_age: std::time::Duration,
    now: Timestamp,
    timeline: &crate::daemon::conflict::SharedTimeline,
    memo: &mut HashMap<NodeId, Option<crate::daemon::contradiction::ContradictionHit>>,
) -> Vec<String> {
    let stale = crate::daemon::contradiction::stale_citations_memo(
        graph, hit, min_age, now, timeline, memo,
    );
    let mut lines: Vec<String> = stale
        .iter()
        .take(format::STALE_CITATION_LINES)
        .filter_map(|s| match (graph.node(s.node), graph.node(s.by)) {
            (Some(Node::Concept(cited)), Some(Node::Concept(by))) => Some(
                format::rests_on_contradicted_warning(cited.id, &cited.content, by.id, &by.content),
            ),
            _ => None, // the detector only names live concepts
        })
        .collect();
    if stale.len() > format::STALE_CITATION_LINES {
        lines.push(format::rests_on_more_warning(
            stale.len() - format::STALE_CITATION_LINES,
        ));
    }
    lines
}

/// #20's history: every concept whose **latest** demotion in the graph's
/// audit was a supersession, with its source and time. One pass over the
/// audit per assembly; a later budget demotion replaces an earlier
/// supersession (the line names why it is down now).
fn superseded_by(graph: &Graph) -> HashMap<NodeId, (NodeId, crate::time::Timestamp)> {
    let mut latest: HashMap<NodeId, Option<(NodeId, crate::time::Timestamp)>> = HashMap::new();
    for e in graph.canonization_events() {
        match e.demotion_reason() {
            Some(crate::types::DemotionReason::Superseded { by }) => {
                latest.insert(e.node_id, Some((by, e.occurred_at)));
            }
            // A later budget (or unreadable) demotion is why it is down now.
            Some(
                crate::types::DemotionReason::Budget | crate::types::DemotionReason::Unknown { .. },
            ) => {
                latest.insert(e.node_id, None);
            }
            None => {}
        }
    }
    latest
        .into_iter()
        .filter_map(|(node, s)| s.map(|s| (node, s)))
        .collect()
}

/// The contradicting concepts recall force-includes (#19(c)): every `by` of
/// a `Contradiction` payload on a Canonical or Venerable concept in
/// `hot_payloads`, mapped to the
/// contradicted concepts it is shown beside, id-ascending. A `by` that is
/// not a concept of the target's session (collected since the payload was
/// built, or foreign) is not pulled in; its target's line still names it.
fn contradiction_companions(
    graph: &Graph,
    hot_payloads: &HashMap<NodeId, Vec<HotListPayload>>,
) -> HashMap<NodeId, Vec<NodeId>> {
    let mut out: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
    for (target, payloads) in hot_payloads {
        let Some(Node::Concept(t)) = graph.node(*target) else {
            continue;
        };
        if !crate::daemon::contradiction::forces_inclusion(t) {
            continue; // #179: an ordinary target's companion waits for its slot
        }
        for p in payloads {
            if let HotListPayload::Contradiction { by, .. } = p
                && same_session_concept(graph, t, *by).is_some()
            {
                out.entry(*by).or_default().push(*target);
            }
        }
    }
    for targets in out.values_mut() {
        targets.sort_by_key(|id| id.0);
        targets.dedup();
    }
    out
}

/// Whether a hot member is force-included: every hot-list condition does,
/// except a contradiction of an ordinary concept (#179), which annotates the
/// hit but leaves its rank to decide whether it is shown.
fn forces(graph: &Graph, id: NodeId, hot_payloads: &HashMap<NodeId, Vec<HotListPayload>>) -> bool {
    let Some(payloads) = hot_payloads.get(&id) else {
        return false;
    };
    payloads.iter().any(|p| match p {
        HotListPayload::Contradiction { .. } => matches!(
            graph.node(id),
            Some(Node::Concept(c)) if crate::daemon::contradiction::forces_inclusion(c)
        ),
        _ => true,
    })
}

/// The contradicting concept recall shows beside a contradicted hit: the
/// `by` of the hit's `Contradiction` payload when it is a live concept of
/// the hit's session, else `None`. A node carries at most one contradiction
/// payload (the hot list keeps one entry per node and condition, the
/// detector's newest-first pick), so this is at most one companion per hit.
///
/// The one contradiction check recall makes per hit, shared by assembly and
/// meant for #181's redundancy rule: a hit and its companion are two
/// different claims, never duplicates.
pub(crate) fn contradiction_companion(
    graph: &Graph,
    hit: NodeId,
    hot_payloads: &HashMap<NodeId, Vec<HotListPayload>>,
) -> Option<NodeId> {
    let Some(Node::Concept(t)) = graph.node(hit) else {
        return None;
    };
    hot_payloads.get(&hit)?.iter().find_map(|p| match p {
        HotListPayload::Contradiction { by, .. } => {
            same_session_concept(graph, t, *by).map(|b| b.id)
        }
        _ => None,
    })
}

/// What a recall shows once contradiction companions are settled.
struct Shown {
    /// The emitted hits, in recall order.
    hits: Vec<Scored<NodeId>>,
    /// Each shown contradicting concept, mapped to the shown hits it
    /// contradicts, id-ascending.
    companions: HashMap<NodeId, Vec<NodeId>>,
    /// The companions that hold no `top_k` slot: in the result only as a
    /// contradiction companion (the wire's `companion_of`).
    forced: HashSet<NodeId>,
}

/// #179: after the `top_k` cut, every shown ordinary contradicted hit brings
/// its contradicting concept ([`contradiction_companion`]) into the result.
/// A companion already shown is not added again; one that is not is added
/// beyond `top_k`, at most one per contradicted hit, and ranked among the
/// hits by its own score. Adding one never moves the cut: a companion holds
/// no slot, so the hits that earned slots are exactly the ones `emitted`
/// chose. Companions are not chased further: a companion that is itself
/// contradicted brings nothing in (one level, so a chain cannot grow the
/// result).
fn with_ordinary_companions(
    graph: &Graph,
    emitted: Vec<Scored<NodeId>>,
    hot_payloads: &HashMap<NodeId, Vec<HotListPayload>>,
    forced_companions: &HashMap<NodeId, Vec<NodeId>>,
    score: impl Fn(NodeId) -> f64,
) -> Shown {
    let mut in_result: HashSet<NodeId> = emitted.iter().map(|s| s.item).collect();
    let mut companions = forced_companions.clone();
    let mut forced: HashSet<NodeId> = forced_companions
        .keys()
        .copied()
        .filter(|id| in_result.contains(id))
        .collect();
    let mut added: Vec<Scored<NodeId>> = Vec::new();
    for s in &emitted {
        if forced.contains(&s.item) {
            continue; // a forced companion brings nothing further (one level)
        }
        let Some(Node::Concept(t)) = graph.node(s.item) else {
            continue;
        };
        if crate::daemon::contradiction::forces_inclusion(t) {
            continue; // #19's path: its companion is already forced
        }
        let Some(by) = contradiction_companion(graph, s.item, hot_payloads) else {
            continue;
        };
        companions.entry(by).or_default().push(s.item);
        if in_result.insert(by) {
            forced.insert(by);
            added.push(Scored::new(by, score(by)));
        }
    }
    for targets in companions.values_mut() {
        targets.sort_by_key(|id| id.0);
        targets.dedup();
    }
    let mut hits = emitted;
    if !added.is_empty() {
        hits.extend(added);
        rank_members(graph, &mut hits);
    }
    Shown {
        hits,
        companions,
        forced,
    }
}

/// Sort members into recall order.
///
/// Spec §10 "always promoted first": Canonical members are partitioned
/// ahead of the rest, score order applies inside each group. See the
/// module docs for why this is a partition and not a score boost. Ties
/// fall to canonical key asc, then node id asc: the id alone is minted per
/// run, so it must not decide equal-score order (issue #2). Like
/// `is_canonical`, the key lookup runs inside the comparator; members that
/// are not graph concepts (stale durable-vector ids) have no key and fall
/// straight to the id.
fn rank_members(graph: &Graph, members: &mut [Scored<NodeId>]) {
    members.sort_by(|a, b| rank_cmp(graph, a, b));
}

/// The comparator [`rank_members`] sorts by: Canonical first, then score
/// descending (`f64::total_cmp`), then [`tie_break_by_key`].
fn rank_cmp(graph: &Graph, a: &Scored<NodeId>, b: &Scored<NodeId>) -> std::cmp::Ordering {
    let is_canonical = |id: NodeId| {
        matches!(
            graph.node(id),
            Some(Node::Concept(c)) if c.canonization_status == CanonizationStatus::Canonical
        )
    };
    let key = |id: NodeId| match graph.node(id) {
        Some(Node::Concept(c)) => Some(c.canonical_key.as_str()),
        _ => None,
    };
    is_canonical(b.item)
        .cmp(&is_canonical(a.item))
        .then_with(|| b.score.total_cmp(&a.score))
        .then_with(|| tie_break_by_key(key(a.item), &a.item, key(b.item), &b.item))
}

/// #181's rule for one assembly: the redundancy test, which members would
/// carry a warning line of their own (never skipped), and the pair verdicts
/// computed so far.
struct Selection<'s> {
    redundancy: &'s Redundancy,
    warns: &'s mut dyn FnMut(NodeId) -> bool,
    /// Each pair's verdict, by unordered pair, computed once per assembly:
    /// [`emitted`] runs up to three times (the reservation, cold-start and
    /// final passes) and reuses them. At most [`redundancy::PAIR_BUDGET`].
    verdicts: HashMap<(NodeId, NodeId), Option<redundancy::RedundancySignal>>,
}

impl Selection<'_> {
    /// The first signal that finds `b` redundant with `a`
    /// ([`Redundancy::signal`], which is symmetric), memoized. Once
    /// [`redundancy::PAIR_BUDGET`] verdicts are computed, a pair not yet
    /// judged is not redundant, so a recall computes at most that many
    /// whatever its passes see.
    fn verdict(
        &mut self,
        graph: &Graph,
        a: (&crate::types::Concept, &str),
        b: (&crate::types::Concept, &str),
    ) -> Option<redundancy::RedundancySignal> {
        let key = if a.0.id.0 <= b.0.id.0 {
            (a.0.id, b.0.id)
        } else {
            (b.0.id, a.0.id)
        };
        if let Some(v) = self.verdicts.get(&key) {
            return *v;
        }
        if self.verdicts.len() >= redundancy::PAIR_BUDGET {
            return None;
        }
        let v = self.redundancy.signal(graph, a, b);
        self.verdicts.insert(key, v);
        v
    }
}

/// What [`emitted`] chose.
struct Emission {
    /// The emitted members, in recall order.
    hits: Vec<Scored<NodeId>>,
    /// #181: each emitted hit that a member was skipped as redundant with,
    /// mapped to those members in skip (recall) order. Empty without a
    /// [`Selection`].
    skipped: HashMap<NodeId, Vec<RedundantSkip>>,
}

/// The members a recall emits, in order: the first `top_k` graph concepts
/// of `ranked`, plus every `forced` member wherever it sorts.
///
/// A graph-missing member such as a stale durable-vector id must not consume
/// a top_k slot, and a forced member never consumes one.
/// The cold-mode trigger runs this over the query-only order to ask whether
/// a fresh concept could be shown at all, so both callers share one rule.
///
/// With a `selection` (#181), each of the first
/// [`redundancy::window`]`(top_k)` ordinary members is compared with the
/// first [`redundancy::WINDOW_MAX`] members already emitted; one some signal
/// finds redundant is skipped, unless it would carry a warning of its own,
/// and the next member takes its slot. A forced member is never skipped.
/// When nothing is skipped the result is exactly the one without it.
fn emitted(
    graph: &Graph,
    ranked: &[Scored<NodeId>],
    forced: impl Fn(NodeId) -> bool,
    top_k: usize,
    mut selection: Option<&mut Selection<'_>>,
) -> Emission {
    let mut out = Vec::new();
    let mut skipped: HashMap<NodeId, Vec<RedundantSkip>> = HashMap::new();
    let mut slots = 0usize; // valid non-forced hits accepted toward top_k
    let window = redundancy::window(top_k);
    let mut checked = 0usize; // ordinary members the rule has looked at
                              // The members a later one may be redundant with, with their normalized
                              // text: the first WINDOW_MAX emitted, which bounds the pair checks.
    let mut taken: Vec<(&crate::types::Concept, String)> = Vec::new();
    for s in ranked {
        let Some(Node::Concept(c)) = graph.node(s.item) else {
            continue; // graph-missing (e.g. stale vector id): skip, no slot
        };
        let force = forced(s.item);
        if !force && slots >= top_k {
            continue; // keep scanning: a force-included member may sort lower
        }
        let mut norm = None;
        if let Some(sel) = selection.as_deref_mut() {
            let check = !force && checked < window;
            if check || taken.len() < redundancy::WINDOW_MAX {
                let text = redundancy::normalized_content(&c.content);
                if check {
                    checked += 1;
                    let found = taken.iter().find_map(|(t, t_norm)| {
                        sel.verdict(graph, (t, t_norm), (c, &text))
                            .map(|signal| (t.id, signal))
                    });
                    if let Some((kept, signal)) = found
                        && !(sel.warns)(c.id)
                    {
                        skipped.entry(kept).or_default().push(RedundantSkip {
                            node_id: c.id,
                            signal,
                        });
                        continue;
                    }
                }
                norm = Some(text);
            }
        }
        if !force {
            slots += 1;
        }
        if let Some(text) = norm
            && taken.len() < redundancy::WINDOW_MAX
        {
            taken.push((c, text));
        }
        out.push(s.clone());
    }
    Emission { hits: out, skipped }
}

/// Finite, non-negative weight, else `0.0` (mirrors the `ScoringWeights`
/// sanitization).
fn sane_weight(w: f64) -> f64 {
    if w.is_finite() && w >= 0.0 {
        w
    } else {
        0.0
    }
}

#[cfg(test)]
mod proptests;

/// Test-only access to the private ranking and emission, for
/// `crate::formal_oracle_tests` (#291), which replays the Lean models'
/// vectors (`formal/oracle/Order.json`, `formal/oracle/TopK.json`) through
/// them.
#[cfg(test)]
pub(crate) mod formal_oracle {
    use super::{Graph, HashMap, NodeId, Redundancy, Scored, Selection};

    /// [`super::emitted`] with a selection built from `redundancy` and
    /// `warns`: the emitted ids, and the skips flattened to
    /// `(kept, skipped)` pairs in no particular order.
    pub(crate) fn emitted(
        graph: &Graph,
        ranked: &[Scored<NodeId>],
        forced: impl Fn(NodeId) -> bool,
        top_k: usize,
        selection: Option<(&Redundancy, &mut dyn FnMut(NodeId) -> bool)>,
    ) -> (Vec<NodeId>, Vec<(NodeId, NodeId)>) {
        let mut sel = selection.map(|(redundancy, warns)| Selection {
            redundancy,
            warns,
            verdicts: HashMap::new(),
        });
        let e = super::emitted(graph, ranked, forced, top_k, sel.as_mut());
        let hits = e.hits.iter().map(|s| s.item).collect();
        let skips = e
            .skipped
            .iter()
            .flat_map(|(&kept, list)| list.iter().map(move |s| (kept, s.node_id)))
            .collect();
        (hits, skips)
    }

    pub(crate) fn rank_cmp(
        graph: &Graph,
        a: &Scored<NodeId>,
        b: &Scored<NodeId>,
    ) -> std::cmp::Ordering {
        super::rank_cmp(graph, a, b)
    }

    pub(crate) fn rank_members(graph: &Graph, members: &mut [Scored<NodeId>]) {
        super::rank_members(graph, members)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    use crate::daemon::hotlist::{Condition, HotList, HotListEntry};
    use crate::types::{AgentId, Concept, ConceptType, Interaction, Reservation, SessionId};

    fn ts(minutes: i64) -> Timestamp {
        let base = Timestamp::new(1_752_000_000, 0).unwrap();
        base + crate::time::SignedDuration::from_mins(minutes)
    }

    fn sid() -> SessionId {
        SessionId::from("test-session")
    }

    /// Concept ids (pair 2, mirroring the candidates.rs test convention).
    fn uid(u: u64) -> NodeId {
        NodeId(Uuid::from_u64_pair(2, u))
    }

    /// Interaction ids (pair 1): disjoint from concept ids.
    fn iid(u: u64) -> NodeId {
        NodeId(Uuid::from_u64_pair(1, u))
    }

    fn interaction(id: u64) -> Interaction {
        Interaction {
            event_time: None,
            id: iid(id),
            session_id: sid(),
            agent_id: AgentId::from("agent-a"),
            prompt_text: Some(format!("prompt {id}")),
            previous_id: None,
            created_at: ts(0),
        }
    }

    fn concept(id: u64, origin: NodeId, content: &str) -> Concept {
        Concept {
            id: uid(id),
            session_id: sid(),
            content: content.into(),
            canonical_key: content.into(),
            concept_type: ConceptType::Entity,
            origin_interaction: origin,
            origin_agent: AgentId::from("agent-a"),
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

    /// Graph with concepts c1..=cn and one interaction.
    fn graph_with(n: u64) -> Graph {
        let mut g = Graph::new(sid());
        let i1 = interaction(1);
        g.insert_interaction(i1.clone()).unwrap();
        for id in 1..=n {
            g.insert_concept(concept(id, i1.id, &format!("concept {id}")), i1.id)
                .unwrap();
        }
        g
    }

    /// What `Daemon::recall_detailed` hands assembly: the expanded members'
    /// hot-list payloads, re-validated at `now` (a test-only daemon use).
    fn revalidated(
        hot: &mut HotList,
        g: &Graph,
        expanded: &ExpandedSet,
        now: Timestamp,
    ) -> HashMap<NodeId, Vec<HotListPayload>> {
        hot.revalidate_members(
            g,
            expanded
                .required
                .iter()
                .chain(expanded.siblings.iter())
                .map(|s| s.item),
            now,
        )
    }

    fn ids_of(result: &DetailedRecall) -> Vec<NodeId> {
        result.hits.iter().map(|h| h.node_id).collect()
    }

    fn approx(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    fn query(top_k: usize, max_tokens: usize) -> RecallQuery {
        RecallQuery {
            query: "irrelevant".into(),
            top_k,
            max_tokens,
            traversal_depth: 2,
        }
    }

    // -----------------------------------------------------------------------
    // Scoring
    // -----------------------------------------------------------------------

    #[test]
    fn final_score_mixes_daemon_and_relevance_with_planted_weights() {
        let g = graph_with(6);
        // Expanded set: c1/c2 are phase-1 members; c3 is BFS-reached (no
        // phase-1 evidence); c4/c5/c6 are chunk siblings.
        let expanded = ExpandedSet {
            required: vec![
                Scored::new(uid(1), 0.0),
                Scored::new(uid(2), 0.0),
                Scored::new(uid(3), 0.0),
            ],
            siblings: vec![
                Scored::new(uid(4), 0.0),
                Scored::new(uid(5), 0.0),
                Scored::new(uid(6), 0.0),
            ],
        };
        let phase1 = vec![
            Scored::new(uid(1), 1.0),
            Scored::new(uid(2), 0.5),
            Scored::new(uid(5), 0.2),
        ];
        // c2 has an EXPLICIT daemon score of 0.0 (scored, so the blend
        // applies; #79's cold mode is for a phase-1 concept with no entry, see
        // the next test); c6 has a daemon score but no phase-1 evidence
        // (-> relevance 0.0).
        let scores = ScoreTable {
            epoch: 7,
            ranked: vec![
                Scored::new(uid(1), 0.8),
                Scored::new(uid(2), 0.0),
                Scored::new(uid(3), 0.2),
                Scored::new(uid(4), 0.4),
                Scored::new(uid(5), 0.6),
                Scored::new(uid(6), 0.6),
            ],
        };
        let weights = RecallWeights {
            w_daemon: 0.25,
            w_query: 0.75,
        };

        let hot = HashMap::new();
        let result = assemble(
            &g,
            &expanded,
            &phase1,
            &scores,
            &hot,
            &query(10, 10_000),
            weights,
            ts(0),
            default_token_count,
        );

        // c1: 0.8×0.25 + 1.0×0.75 = 0.95
        // c2: 0.0×0.25 + 0.5×0.75 = 0.375 (explicit daemon zero)
        // c3: 0.2×0.25 + 0.0×0.75 = 0.05  (BFS member, no relevance)
        // c4: 0.4×0.25 + 0.0×0.75 = 0.10  (sibling, no relevance)
        // c5: 0.6×0.25 + 0.2×0.75 = 0.30
        // c6: 0.6×0.25 + 0.0×0.75 = 0.15
        let want_order = vec![uid(1), uid(2), uid(5), uid(6), uid(4), uid(3)];
        // Score desc; the six planted finals are all distinct, so the tie
        // arms below the score (canonical-first, then canonical key, then id)
        // do not fire in this test — the chain itself is pinned by
        // `final_score_ties_break_by_canonical_key_ahead_of_node_id`.
        assert_eq!(ids_of(&result), want_order);
        let score = |id: NodeId| {
            result
                .hits
                .iter()
                .find(|h| h.node_id == id)
                .expect("hit present")
                .score
        };
        assert!(approx(score(uid(1)), 0.95));
        assert!(approx(score(uid(2)), 0.375));
        assert!(approx(score(uid(5)), 0.30));
        assert!(approx(score(uid(6)), 0.15));
        assert!(approx(score(uid(4)), 0.10));
        assert!(approx(score(uid(3)), 0.05));
        // The id-asc tie-break is exercised in the dedicated test below.
        assert!(result.warnings.is_empty());
    }

    /// #79: the same planted fixture with c2 MISSING from the daemon table
    /// (it was derived after the table was computed). Before #79 a missing
    /// entry scored 0.0 inside the blend and this produced the previous
    /// test's order. Now one unscored query-backed phase-1 concept puts the
    /// whole recall in cold mode: every member scores `r × w_query`, so the
    /// structural-only members (c3 BFS, c4/c6 siblings) tie at zero and fall
    /// back to canonical key order. This is the legacy golden that #79
    /// changes, documented in the CHANGELOG and the fix-79 note.
    #[test]
    fn a_missing_phase1_daemon_score_puts_the_planted_fixture_in_cold_mode() {
        let g = graph_with(6);
        let expanded = ExpandedSet {
            required: vec![
                Scored::new(uid(1), 0.0),
                Scored::new(uid(2), 0.0),
                Scored::new(uid(3), 0.0),
            ],
            siblings: vec![
                Scored::new(uid(4), 0.0),
                Scored::new(uid(5), 0.0),
                Scored::new(uid(6), 0.0),
            ],
        };
        let phase1 = vec![
            Scored::new(uid(1), 1.0),
            Scored::new(uid(2), 0.5),
            Scored::new(uid(5), 0.2),
        ];
        let scores = ScoreTable {
            epoch: 7,
            ranked: vec![
                Scored::new(uid(1), 0.8),
                Scored::new(uid(3), 0.2),
                Scored::new(uid(4), 0.4),
                Scored::new(uid(5), 0.6),
                Scored::new(uid(6), 0.6),
            ],
        };
        let result = assemble(
            &g,
            &expanded,
            &phase1,
            &scores,
            &HashMap::new(),
            &query(10, 10_000),
            RecallWeights {
                w_daemon: 0.25,
                w_query: 0.75,
            },
            ts(0),
            default_token_count,
        );
        // Before #79: c1,c2,c5,c6,c4,c3 at 0.95/0.375/0.30/0.15/0.10/0.05.
        // c1: 1.0×0.75 = 0.75; c2: 0.5×0.75 = 0.375; c5: 0.2×0.75 = 0.15;
        // c3, c4, c6: 0.0, tied, canonical key order.
        assert_eq!(
            ids_of(&result),
            vec![uid(1), uid(2), uid(5), uid(3), uid(4), uid(6)]
        );
        let score = |id: NodeId| {
            result
                .hits
                .iter()
                .find(|h| h.node_id == id)
                .expect("hit present")
                .score
        };
        assert!(approx(score(uid(1)), 0.75));
        assert!(approx(score(uid(2)), 0.375));
        assert!(approx(score(uid(5)), 0.15));
        assert!(approx(score(uid(3)), 0.0));
        assert!(approx(score(uid(4)), 0.0));
        assert!(approx(score(uid(6)), 0.0));
        assert!(result.warnings.is_empty());
    }

    // -----------------------------------------------------------------------
    // Canonical-first ordering (spec §10 "always promoted first")
    // -----------------------------------------------------------------------

    /// Mark `ids` Canonical through the write path (the state machine forbids
    /// skipping stages, so each concept walks None -> Candidate -> Venerable
    /// -> Canonical).
    fn canonize(g: &mut Graph, ids: &[u64]) {
        use crate::types::CanonizationEvent;
        for &id in ids {
            for (from, to) in [
                (CanonizationStatus::None, CanonizationStatus::Candidate),
                (CanonizationStatus::Candidate, CanonizationStatus::Venerable),
                (CanonizationStatus::Venerable, CanonizationStatus::Canonical),
            ] {
                g.apply_canonization_transition(CanonizationEvent {
                    id: NodeId::new(),
                    session_id: sid(),
                    node_id: uid(id),
                    from_status: from,
                    to_status: to,
                    blast_radius: None,
                    last_demotion_time: None,
                    occurred_at: ts(0),
                    reason: None,
                })
                .unwrap();
            }
        }
    }

    /// Spec §10: a Canonical node ranks ahead of every non-Canonical one,
    /// whatever the scores say. Here c1 is Canonical with the *lowest* daemon
    /// score in the set, so pure score order would put it last.
    #[test]
    fn canonical_members_rank_ahead_of_higher_scoring_peers() {
        let mut g = graph_with(4);
        canonize(&mut g, &[1]);
        let expanded = ExpandedSet {
            required: (1..=4).map(|i| Scored::new(uid(i), 0.0)).collect(),
            siblings: Vec::new(),
        };
        let scores = ScoreTable {
            epoch: 0,
            ranked: vec![
                Scored::new(uid(1), 0.1),
                Scored::new(uid(2), 0.9),
                Scored::new(uid(3), 0.8),
                Scored::new(uid(4), 0.7),
            ],
        };
        let hot = HashMap::new();
        let result = assemble(
            &g,
            &expanded,
            &[],
            &scores,
            &hot,
            &query(10, 10_000),
            RecallWeights {
                w_daemon: 1.0,
                w_query: 0.0,
            },
            ts(0),
            default_token_count,
        );
        assert_eq!(
            ids_of(&result),
            vec![uid(1), uid(2), uid(3), uid(4)],
            "the Canonical node is promoted first; the rest stay score-ordered"
        );
        assert!(result.hits[0].is_canonical);
        assert!(
            approx(result.hits[0].score, 0.1),
            "ordering must not rewrite the spec §8 score: {}",
            result.hits[0].score
        );
    }

    /// The failure the rule exists to prevent: a Canonical concept below the
    /// `top_k` cut was silently absent from the read. Four members, `top_k =
    /// 2`, and the Canonical one scores worst — it must still be emitted (and
    /// carry its `[canonical]` marker into the rendered context).
    #[test]
    fn canonical_member_below_the_top_k_cut_is_still_returned() {
        let mut g = graph_with(4);
        canonize(&mut g, &[4]);
        let expanded = ExpandedSet {
            required: (1..=4).map(|i| Scored::new(uid(i), 0.0)).collect(),
            siblings: Vec::new(),
        };
        let scores = ScoreTable {
            epoch: 0,
            ranked: vec![
                Scored::new(uid(1), 0.9),
                Scored::new(uid(2), 0.8),
                Scored::new(uid(3), 0.7),
                Scored::new(uid(4), 0.1),
            ],
        };
        let hot = HashMap::new();
        let result = assemble(
            &g,
            &expanded,
            &[],
            &scores,
            &hot,
            &query(2, 10_000),
            RecallWeights {
                w_daemon: 1.0,
                w_query: 0.0,
            },
            ts(0),
            default_token_count,
        );
        assert_eq!(
            ids_of(&result),
            vec![uid(4), uid(1)],
            "spec §10: the Canonical node is promoted first, so top_k=2 keeps \
             it and drops the lowest-scoring non-Canonical instead"
        );
        assert!(result.context.contains("[Entity, canonical]"));
    }

    /// Several Canonicals keep score order **among themselves**, and the
    /// non-Canonical tail keeps its own — the partition is one level of the
    /// sort key, not a replacement for it.
    #[test]
    fn canonical_group_is_score_ordered_internally() {
        let mut g = graph_with(4);
        canonize(&mut g, &[1, 3]);
        let expanded = ExpandedSet {
            required: (1..=4).map(|i| Scored::new(uid(i), 0.0)).collect(),
            siblings: Vec::new(),
        };
        let scores = ScoreTable {
            epoch: 0,
            ranked: vec![
                Scored::new(uid(1), 0.2),
                Scored::new(uid(2), 0.9),
                Scored::new(uid(3), 0.5),
                Scored::new(uid(4), 0.4),
            ],
        };
        let hot = HashMap::new();
        let result = assemble(
            &g,
            &expanded,
            &[],
            &scores,
            &hot,
            &query(10, 10_000),
            RecallWeights {
                w_daemon: 1.0,
                w_query: 0.0,
            },
            ts(0),
            default_token_count,
        );
        assert_eq!(
            ids_of(&result),
            vec![uid(3), uid(1), uid(2), uid(4)],
            "canonicals first (0.5 then 0.2), then the rest (0.9 then 0.4)"
        );
    }

    #[test]
    fn final_score_ties_break_by_canonical_key_ahead_of_node_id() {
        // Issue #2: equal finals order by canonical key asc, id asc only
        // behind that. The graph's keys are chosen so the key order
        // contradicts the id order ("alpha" rides the LARGER id, c2), so the
        // old id-first chain fails this test.
        let mut g = Graph::new(sid());
        let i1 = interaction(1);
        g.insert_interaction(i1.clone()).unwrap();
        g.insert_concept(concept(1, i1.id, "beta"), i1.id).unwrap();
        g.insert_concept(concept(2, i1.id, "alpha"), i1.id).unwrap();
        let expanded = ExpandedSet {
            required: vec![Scored::new(uid(2), 0.0), Scored::new(uid(1), 0.0)],
            siblings: Vec::new(),
        };
        // Both nodes: daemon 0.8, no relevance -> identical finals regardless
        // of weights; input order is deliberately reversed (c2 first).
        let scores = ScoreTable {
            epoch: 0,
            ranked: vec![Scored::new(uid(2), 0.8), Scored::new(uid(1), 0.8)],
        };
        let hot = HashMap::new();
        let result = assemble(
            &g,
            &expanded,
            &[],
            &scores,
            &hot,
            &query(10, 10_000),
            RecallWeights::default(),
            ts(0),
            default_token_count,
        );
        assert_eq!(
            ids_of(&result),
            vec![uid(2), uid(1)],
            "equal finals tie on canonical key (alpha < beta), not the per-run id"
        );
    }

    #[test]
    fn non_finite_and_negative_weights_sanitize_to_zero() {
        let g = graph_with(1);
        let expanded = ExpandedSet {
            required: vec![Scored::new(uid(1), 0.0)],
            siblings: Vec::new(),
        };
        let phase1 = vec![Scored::new(uid(1), 1.0)];
        let scores = ScoreTable {
            epoch: 0,
            ranked: vec![Scored::new(uid(1), 1.0)],
        };
        let hot = HashMap::new();
        // NaN and negative weights must not poison the final score.
        let result = assemble(
            &g,
            &expanded,
            &phase1,
            &scores,
            &hot,
            &query(10, 10_000),
            RecallWeights {
                w_daemon: f64::NAN,
                w_query: -1.0,
            },
            ts(0),
            default_token_count,
        );
        assert_eq!(result.hits.len(), 1);
        assert_eq!(result.hits[0].score, 0.0);
    }

    #[test]
    fn non_finite_daemon_or_relevance_inputs_sanitize_to_zero() {
        // The "final score finite for every input" contract is honored for
        // the INPUTS too, not just the weights. A non-finite
        // store-provided relevance (or daemon score) must sanitize to 0.0 and
        // never rank first via total_cmp.
        let g = graph_with(2);
        let expanded = ExpandedSet {
            required: vec![Scored::new(uid(1), 0.0), Scored::new(uid(2), 0.0)],
            siblings: Vec::new(),
        };
        // uid(1): non-finite daemon AND relevance; uid(2): sane.
        let phase1 = vec![Scored::new(uid(1), f64::NAN), Scored::new(uid(2), 1.0)];
        let scores = ScoreTable {
            epoch: 0,
            ranked: vec![Scored::new(uid(1), f64::NAN), Scored::new(uid(2), 1.0)],
        };
        let result = assemble(
            &g,
            &expanded,
            &phase1,
            &scores,
            &HashMap::new(),
            &query(10, 10_000),
            RecallWeights::default(),
            ts(0),
            default_token_count,
        );
        // uid(1) sanitizes to 0.0; uid(2) ranks above it.
        assert_eq!(result.hits.len(), 2);
        assert_eq!(
            result.hits[0].node_id,
            uid(2),
            "non-finite input must not rank first"
        );
        assert_eq!(result.hits[1].node_id, uid(1));
        assert!(
            result.hits[1].score.is_finite(),
            "sanitized score is finite"
        );
        assert_eq!(result.hits[1].score, 0.0);
    }

    // -----------------------------------------------------------------------
    // Hot-list force-include
    // -----------------------------------------------------------------------

    /// Conflict predicate shaped like the daemon conflict detector's: the
    /// recency window is derived from the caller's `now`, so a lapsed window
    /// evicts the entry and a live one rebuilds `seconds_ago` at read time.
    fn conflict_entry(
        node: NodeId,
        writer: AgentId,
        agents: Vec<AgentId>,
        write_at: Timestamp,
        window_secs: i64,
    ) -> HotListEntry {
        HotListEntry::new(
            node,
            Condition::Conflict,
            HotListPayload::Conflict {
                agents: agents.clone(),
                writer: writer.clone(),
                seconds_ago: 999, // stale sentinel: must be rebuilt before render
            },
            move |_, now| {
                let secs = now.duration_since(write_at).as_secs();
                if (0..=window_secs).contains(&secs) {
                    Some(HotListPayload::Conflict {
                        agents: agents.clone(),
                        writer: writer.clone(),
                        seconds_ago: secs as u64,
                    })
                } else {
                    None
                }
            },
        )
    }

    #[test]
    fn hot_force_include_keeps_live_and_drops_lapsed() {
        let g = graph_with(3);
        // Daemon-only scores -> order c3 > c2 > c1; top_k=1 keeps only c3.
        let scores = ScoreTable {
            epoch: 0,
            ranked: vec![
                Scored::new(uid(3), 1.0),
                Scored::new(uid(2), 0.5),
                Scored::new(uid(1), 0.1),
            ],
        };
        let expanded = ExpandedSet {
            required: vec![
                Scored::new(uid(1), 0.0),
                Scored::new(uid(2), 0.0),
                Scored::new(uid(3), 0.0),
            ],
            siblings: Vec::new(),
        };
        let now = ts(60);
        let writer = AgentId::from("agent-a");
        let agents = vec![AgentId::from("agent-a"), AgentId::from("agent-b")];
        let mut hot = HotList::new();
        // c1: live (write 11s before now, 30s window) -> force-included.
        let _ = hot.insert(conflict_entry(
            uid(1),
            writer.clone(),
            agents.clone(),
            now - crate::time::SignedDuration::from_secs(11),
            30,
        ));
        // c2: lapsed (write 31s before now) -> dropped by re-validation.
        let _ = hot.insert(conflict_entry(
            uid(2),
            writer,
            agents,
            now - crate::time::SignedDuration::from_secs(31),
            30,
        ));

        let hot_payloads = revalidated(&mut hot, &g, &expanded, now);
        let result = assemble(
            &g,
            &expanded,
            &[],
            &scores,
            &hot_payloads,
            &query(1, 10_000),
            RecallWeights::default(),
            now,
            default_token_count,
        );

        // c3 (rank 1) + force-included c1; c2 is neither in top_k nor hot.
        assert_eq!(ids_of(&result), vec![uid(3), uid(1)]);
        assert_eq!(
            result.warnings,
            vec!["Agent A wrote to it 11 seconds ago".to_string()],
            "rebuilt payload, not the stale 999 sentinel"
        );
        assert!(
            result.context.contains("concept 1"),
            "force-included block rendered"
        );
        assert!(!result.context.contains("concept 2"), "lapsed entry absent");
        // That the lapsed entry also left the list, and the live one stayed
        // with its read-time payload, is the hot list's own contract since
        // #25 moved re-validation into the daemon:
        // `daemon::hotlist::tests::revalidate_members_keeps_live_and_drops_lapsed`.
    }

    // -----------------------------------------------------------------------
    // #19(c): contradiction warnings and their companions
    // -----------------------------------------------------------------------

    fn contradiction(by: u64) -> HotListPayload {
        HotListPayload::Contradiction {
            by: uid(by),
            writer: AgentId::from("agent-c"),
            at: ts(30),
        }
    }

    fn assemble_contradicted(
        g: &Graph,
        in_expanded: &[u64],
        payloads: &[(u64, u64)],
        q: RecallQuery,
    ) -> DetailedRecall {
        // Daemon-only scores: the higher the id, the higher the rank.
        let scores = ScoreTable {
            epoch: 0,
            ranked: in_expanded
                .iter()
                .map(|&id| Scored::new(uid(id), id as f64))
                .collect(),
        };
        let expanded = ExpandedSet {
            required: in_expanded
                .iter()
                .map(|&id| Scored::new(uid(id), 0.0))
                .collect(),
            siblings: Vec::new(),
        };
        let mut hot: HashMap<NodeId, Vec<HotListPayload>> = HashMap::new();
        for &(target, by) in payloads {
            hot.entry(uid(target)).or_default().push(contradiction(by));
        }
        assemble(
            g,
            &expanded,
            &[],
            &scores,
            &hot,
            &q,
            RecallWeights::default(),
            ts(60),
            default_token_count,
        )
    }

    fn kinds(result: &DetailedRecall, id: u64) -> Vec<AnnotationKind> {
        result
            .detailed
            .iter()
            .find(|h| h.node_id == uid(id))
            .map(|h| h.annotations.iter().map(|a| a.kind).collect())
            .unwrap_or_default()
    }

    /// `graph_with(n)` with `ids` Venerable: #19's forced path (a Venerable
    /// concept is not partitioned ahead like a Canonical one, so the score
    /// order of the tests stays the id order).
    fn venerable(n: u64, ids: &[u64]) -> Graph {
        let mut g = graph_with(n);
        for &id in ids {
            promote_to(&mut g, id, CanonizationStatus::Venerable);
        }
        g
    }

    fn companion_of(result: &DetailedRecall, id: u64) -> Vec<NodeId> {
        result
            .detailed
            .iter()
            .find(|h| h.node_id == uid(id))
            .map(|h| h.companion_of.clone())
            .unwrap_or_default()
    }

    #[test]
    fn a_contradicted_hit_is_forced_and_pulls_in_its_contradicting_concept() {
        let g = venerable(5, &[1]);
        // c1 (lowest rank) is contradicted by c5, which is not in the
        // expanded set at all; top_k 1 keeps only c3.
        let result = assemble_contradicted(&g, &[1, 2, 3], &[(1, 5)], query(1, 10_000));
        assert_eq!(ids_of(&result), vec![uid(3), uid(1), uid(5)]);
        assert_eq!(kinds(&result, 1), vec![AnnotationKind::Contradiction]);
        assert_eq!(kinds(&result, 5), vec![AnnotationKind::Contradicts]);
        let short = format::short_id(uid(5));
        assert_eq!(
            result.warnings,
            vec![
                format!(
                    "⚠ Contradicted at {} by agent-c: \"concept 5\" (id {short})",
                    ts(30).to_secs_z_text()
                ),
                format!(
                    "⚠ Contradicts \"concept 1\" (id {})",
                    format::short_id(uid(1))
                ),
            ]
        );
    }

    #[test]
    fn a_companion_already_in_the_result_is_not_duplicated() {
        let g = venerable(3, &[1]);
        let result = assemble_contradicted(&g, &[1, 2, 3], &[(1, 3)], query(1, 10_000));
        // c3 is forced as a companion, so it takes no top_k slot and c2
        // fills it; c3 appears once.
        assert_eq!(ids_of(&result), vec![uid(3), uid(2), uid(1)]);
        assert_eq!(kinds(&result, 3), vec![AnnotationKind::Contradicts]);
    }

    #[test]
    fn a_companion_contradicting_two_hits_names_both_in_id_order() {
        let g = venerable(5, &[1, 2]);
        let result = assemble_contradicted(&g, &[1, 2, 3], &[(2, 5), (1, 5)], query(1, 10_000));
        assert_eq!(
            kinds(&result, 5),
            vec![AnnotationKind::Contradicts, AnnotationKind::Contradicts]
        );
        let lines: Vec<String> = result
            .detailed
            .iter()
            .find(|h| h.node_id == uid(5))
            .unwrap()
            .annotations
            .iter()
            .map(|a| a.text.clone())
            .collect();
        assert!(lines[0].contains("concept 1") && lines[1].contains("concept 2"));
        assert_eq!(
            ids_of(&result).iter().filter(|&&id| id == uid(5)).count(),
            1
        );
    }

    /// The token budget still applies to the companion's block, but the
    /// contradicted hit's line names it, so nothing is lost.
    #[test]
    fn a_companion_cut_by_the_budget_is_still_named_on_its_target() {
        let g = venerable(5, &[1]);
        let full = assemble_contradicted(&g, &[1, 2, 3], &[(1, 5)], query(1, 10_000));
        let first_two: usize = full
            .context
            .split("\n\n")
            .take(2)
            .map(|b| b.len() + 2)
            .sum();
        let budget = (first_two as f64 / 3.5).ceil() as usize;
        let cut = assemble_contradicted(&g, &[1, 2, 3], &[(1, 5)], query(1, budget));
        assert_eq!(ids_of(&cut), vec![uid(3), uid(1), uid(5)], "still a hit");
        assert!(
            !cut.context.contains("[Entity] (score 5"),
            "{}",
            cut.context
        );
        let companion = cut.detailed.iter().find(|h| h.node_id == uid(5)).unwrap();
        assert!(!companion.included_in_context);
        assert!(cut.context.contains(&format::short_id(uid(5))));
        assert!(cut.context.contains("\"concept 5\""));
    }

    /// A payload whose contradicting concept left the graph (collected after
    /// the last revalidation would drop it, or never present) pulls nothing
    /// in, and the line keeps the id without a quote.
    #[test]
    fn a_missing_contradicting_concept_is_named_by_id_only() {
        let g = venerable(3, &[1]);
        let result = assemble_contradicted(&g, &[1, 2, 3], &[(1, 9)], query(1, 10_000));
        assert_eq!(ids_of(&result), vec![uid(3), uid(1)]);
        assert_eq!(
            result.warnings,
            vec![format!(
                "⚠ Contradicted at {} by agent-c (id {})",
                ts(30).to_secs_z_text(),
                format::short_id(uid(9))
            )]
        );
    }

    // -----------------------------------------------------------------------
    // #207: stale by dependency
    // -----------------------------------------------------------------------

    /// A `Contradicts` edge `src -> dst`, written at `ts(10)`: after every
    /// concept's origin (`ts(0)`) and before the tests' `now` (`ts(60)`).
    fn contradicts_edge(src: u64, dst: u64) -> crate::types::Edge {
        crate::types::Edge {
            edge_type: crate::types::EdgeType::Contradicts,
            created_at: ts(10),
            last_reinforced: ts(10),
            ..dep_edge(src, dst)
        }
    }

    /// `graph_with(6)` where c2 cites c1 (`depends_on`) and, with
    /// `contradicted`, c5 contradicts c1. The citation shares c1's origin,
    /// so it is not #179 evidence for c1.
    fn citing_graph(contradicted: bool) -> Graph {
        let mut g = graph_with(6);
        g.upsert_edge(dep_edge(2, 1)).unwrap();
        if contradicted {
            g.upsert_edge(contradicts_edge(5, 1)).unwrap();
        }
        g
    }

    fn rests_on(cited: u64, by: u64) -> String {
        format!(
            "⚠ Rests on a contradicted concept: \"concept {cited}\" (id {}), contradicted by \"concept {by}\" (id {})",
            format::short_id(uid(cited)),
            format::short_id(uid(by))
        )
    }

    fn texts(result: &DetailedRecall, id: u64) -> Vec<String> {
        result
            .detailed
            .iter()
            .find(|h| h.node_id == uid(id))
            .map(|h| h.annotations.iter().map(|a| a.text.clone()).collect())
            .unwrap_or_default()
    }

    /// The hit that cites the contradicted c1 carries one line naming c1
    /// and c5; neither is added, and hits, scores and order are exactly
    /// those of the same recall before c5 contradicted c1. A Venerable c1
    /// changes nothing: the warning never forces anything.
    #[test]
    fn a_hit_citing_a_contradicted_concept_is_warned_and_nothing_else_changes() {
        for status in [CanonizationStatus::None, CanonizationStatus::Venerable] {
            let mut before = citing_graph(false);
            let mut after = citing_graph(true);
            if status != CanonizationStatus::None {
                promote_to(&mut before, 1, status);
                promote_to(&mut after, 1, status);
            }
            let clean = assemble_contradicted(&before, &[2, 3], &[], query(1, 10_000));
            let warned = assemble_contradicted(&after, &[2, 3], &[], query(1, 10_000));
            assert!(clean.warnings.is_empty(), "{status:?}");
            assert!(kinds(&clean, 2).is_empty(), "{status:?}");

            let line = rests_on(1, 5);
            assert_eq!(kinds(&warned, 3), Vec::<AnnotationKind>::new());
            // top_k 1: c3 outranks c2, so c2 is not shown; at top_k 2 it is.
            assert_eq!(ids_of(&warned), ids_of(&clean), "{status:?}");
            assert_eq!(ids_of(&warned), vec![uid(3)]);
            let clean = assemble_contradicted(&before, &[2, 3], &[], query(2, 10_000));
            let warned = assemble_contradicted(&after, &[2, 3], &[], query(2, 10_000));
            assert_eq!(ids_of(&warned), vec![uid(3), uid(2)], "{status:?}");
            assert_eq!(ids_of(&warned), ids_of(&clean));
            let scores = |r: &DetailedRecall| r.hits.iter().map(|h| h.score).collect::<Vec<_>>();
            assert_eq!(scores(&warned), scores(&clean));
            assert_eq!(kinds(&warned, 2), vec![AnnotationKind::RestsOnContradicted]);
            assert_eq!(texts(&warned, 2), vec![line.clone()]);
            assert_eq!(warned.warnings, vec![line.clone()]);
            assert!(warned.context.contains(&line), "{}", warned.context);
            assert!(warned.detailed.iter().all(|h| h.companion_of.is_empty()));
        }
    }

    /// No stale citation anywhere: the result is byte-identical to a graph
    /// with neither the citation nor any contradiction, although a hit cites
    /// an uncontradicted concept and another concept is contradicted by a
    /// concept nothing shown cites.
    #[test]
    fn without_a_stale_citation_the_result_is_byte_identical() {
        let plain = graph_with(6);
        let mut busy = graph_with(6);
        busy.upsert_edge(dep_edge(2, 1)).unwrap(); // c1 is not contradicted
        busy.upsert_edge(contradicts_edge(5, 4)).unwrap(); // nobody cites c4
        let a = assemble_contradicted(&plain, &[1, 2, 3], &[], query(3, 10_000));
        let b = assemble_contradicted(&busy, &[1, 2, 3], &[], query(3, 10_000));
        assert_eq!(a.context, b.context);
        assert_eq!(a.warnings, b.warnings);
        assert_eq!(
            serde_json::to_string(&a).unwrap(),
            serde_json::to_string(&b).unwrap()
        );
        assert!(b.warnings.is_empty());
    }

    /// Two shown hits citing one contradicted concept each carry the same
    /// line: the per-assembly verdict memo evaluates c1 once and serves
    /// both, in score order, exactly as two separate evaluations would.
    #[test]
    fn hits_citing_one_contradicted_concept_share_its_verdict() {
        let mut g = citing_graph(true);
        g.upsert_edge(dep_edge(3, 1)).unwrap();
        let result = assemble_contradicted(&g, &[2, 3], &[], query(2, 10_000));
        assert_eq!(ids_of(&result), vec![uid(3), uid(2)]);
        assert_eq!(texts(&result, 3), vec![rests_on(1, 5)]);
        assert_eq!(texts(&result, 2), vec![rests_on(1, 5)]);
        assert_eq!(result.warnings, vec![rests_on(1, 5), rests_on(1, 5)]);
    }

    /// A hit citing more contradicted concepts than `STALE_CITATION_LINES`
    /// shows the first ones in id order, then one count line.
    #[test]
    fn several_stale_citations_are_bounded_and_in_id_order() {
        let mut g = graph_with(6);
        // Cited in reverse id order: the lines must not follow edge order.
        for cited in [4, 3, 2, 1] {
            g.upsert_edge(dep_edge(6, cited)).unwrap();
            g.upsert_edge(contradicts_edge(5, cited)).unwrap();
        }
        let result = assemble_contradicted(&g, &[6], &[], query(1, 10_000));
        assert_eq!(ids_of(&result), vec![uid(6)]);
        assert_eq!(format::STALE_CITATION_LINES, 3);
        assert_eq!(
            texts(&result, 6),
            vec![
                rests_on(1, 5),
                rests_on(2, 5),
                rests_on(3, 5),
                "⚠ Rests on 1 more contradicted concept".to_string(),
            ]
        );
        assert_eq!(
            kinds(&result, 6),
            vec![AnnotationKind::RestsOnContradicted; 4]
        );
    }

    // -----------------------------------------------------------------------
    // #179: contradictions of ordinary memory
    // -----------------------------------------------------------------------

    /// An ordinary contradicted hit is not forced: ranked below the cut, it
    /// stays out, and so does its companion.
    #[test]
    fn an_ordinary_contradicted_hit_below_the_cut_is_not_forced() {
        let g = graph_with(5);
        let result = assemble_contradicted(&g, &[1, 2, 3], &[(1, 5)], query(1, 10_000));
        assert_eq!(ids_of(&result), vec![uid(3)]);
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
    }

    /// The #179 case: the stale ordinary fact earns its slot, and the newer
    /// concept that contradicts it is added beside it although retrieval
    /// never found it. One extra hit, beyond `top_k`, marked as a companion.
    #[test]
    fn a_shown_ordinary_contradicted_hit_brings_its_contradicting_concept() {
        let g = graph_with(5);
        let result = assemble_contradicted(&g, &[1, 2, 3], &[(3, 5)], query(1, 10_000));
        assert_eq!(ids_of(&result), vec![uid(3), uid(5)], "top_k 1, plus one");
        assert_eq!(kinds(&result, 3), vec![AnnotationKind::Contradiction]);
        assert_eq!(kinds(&result, 5), vec![AnnotationKind::Contradicts]);
        assert_eq!(companion_of(&result, 5), vec![uid(3)]);
        assert!(companion_of(&result, 3).is_empty());
        assert!(result.context.contains("concept 5"), "{}", result.context);
        let wire = serde_json::to_value(&result).unwrap();
        assert_eq!(
            wire["hits"][1]["companion_of"],
            serde_json::json!([uid(3)]),
            "{wire}"
        );
        assert!(wire["hits"][0].get("companion_of").is_none(), "{wire}");
    }

    /// A companion that ranked in on its own keeps its slot: nothing is
    /// added, the cut does not move, and it is not marked as a companion.
    #[test]
    fn an_ordinary_companion_already_shown_is_not_added_again() {
        let g = graph_with(3);
        let result = assemble_contradicted(&g, &[1, 2, 3], &[(2, 3)], query(2, 10_000));
        assert_eq!(ids_of(&result), vec![uid(3), uid(2)]);
        assert_eq!(kinds(&result, 3), vec![AnnotationKind::Contradicts]);
        assert!(companion_of(&result, 3).is_empty(), "it earned its slot");
    }

    /// The contradicting concept is gone from the graph (collected): the
    /// warning names it by id, and nothing is added.
    #[test]
    fn an_ordinary_contradicted_hit_with_a_missing_companion_is_annotated_only() {
        let g = graph_with(3);
        let result = assemble_contradicted(&g, &[1, 2, 3], &[(3, 9)], query(1, 10_000));
        assert_eq!(ids_of(&result), vec![uid(3)]);
        assert_eq!(kinds(&result, 3), vec![AnnotationKind::Contradiction]);
        assert!(result.warnings[0].contains(&format::short_id(uid(9))));
    }

    /// Two shown hits contradicted by one concept bring it in once, naming
    /// both; two contradicted hits with different companions bring one each.
    #[test]
    fn ordinary_companions_are_one_per_contradicted_hit_and_never_duplicated() {
        let g = graph_with(6);
        let shared = assemble_contradicted(&g, &[1, 2, 3], &[(3, 5), (2, 5)], query(2, 10_000));
        assert_eq!(ids_of(&shared), vec![uid(3), uid(2), uid(5)]);
        assert_eq!(companion_of(&shared, 5), vec![uid(2), uid(3)]);
        let two = assemble_contradicted(&g, &[1, 2, 3], &[(3, 5), (2, 6)], query(2, 10_000));
        let ids = ids_of(&two);
        assert_eq!(ids.len(), 4, "{ids:?}");
        assert_eq!(
            &ids[..2],
            &[uid(3), uid(2)],
            "the earned slots are unchanged"
        );
        assert!(ids.contains(&uid(5)) && ids.contains(&uid(6)));
    }

    /// Companions are not chased: a companion that is itself contradicted
    /// brings nothing more in, so a chain cannot grow the result.
    #[test]
    fn a_contradicted_companion_brings_nothing_further() {
        let g = graph_with(6);
        let result = assemble_contradicted(&g, &[1, 2, 3], &[(3, 5), (5, 6)], query(1, 10_000));
        assert_eq!(ids_of(&result), vec![uid(3), uid(5)]);
    }

    /// CodeRabbit on #194: a forced companion of a Venerable hit is not a
    /// source either. `2` contradicts Venerable `1` and is itself
    /// contradicted by `6`; `6` is not pulled in after it.
    #[test]
    fn a_forced_companion_brings_nothing_further() {
        let g = venerable(6, &[1]);
        let result = assemble_contradicted(&g, &[1, 2, 3], &[(1, 2), (2, 6)], query(1, 10_000));
        let mut ids = ids_of(&result);
        ids.sort_by_key(|id| id.0);
        assert_eq!(ids, vec![uid(1), uid(2), uid(3)]);
        assert_eq!(companion_of(&result, 2), vec![uid(1)]);
    }

    /// The Canonical/Venerable control: #19's forced path is unchanged by
    /// #179 (the contradicted hit is kept past `top_k`, its companion too).
    #[test]
    fn a_venerable_contradicted_hit_below_the_cut_is_still_forced() {
        let g = venerable(5, &[1]);
        let result = assemble_contradicted(&g, &[1, 2, 3], &[(1, 5)], query(1, 10_000));
        assert_eq!(ids_of(&result), vec![uid(3), uid(1), uid(5)]);
        assert_eq!(companion_of(&result, 5), vec![uid(1)]);
    }

    /// Deterministic: the same inputs give the same result.
    #[test]
    fn ordinary_companions_are_deterministic() {
        let g = graph_with(6);
        let a = assemble_contradicted(&g, &[1, 2, 3], &[(3, 5), (2, 6)], query(2, 10_000));
        let b = assemble_contradicted(&g, &[1, 2, 3], &[(3, 5), (2, 6)], query(2, 10_000));
        assert_eq!(ids_of(&a), ids_of(&b));
        assert_eq!(a.context, b.context);
    }

    // -----------------------------------------------------------------------
    // Assembly: top_k, max_tokens, no split blocks
    // -----------------------------------------------------------------------

    #[test]
    fn top_k_and_max_tokens_drop_whole_lowest_blocks() {
        let g = graph_with(4);
        let scores = ScoreTable {
            epoch: 0,
            ranked: vec![
                Scored::new(uid(1), 1.0),
                Scored::new(uid(2), 0.8),
                Scored::new(uid(3), 0.6),
                Scored::new(uid(4), 0.4),
            ],
        };
        let expanded = ExpandedSet {
            required: vec![
                Scored::new(uid(1), 0.0),
                Scored::new(uid(2), 0.0),
                Scored::new(uid(3), 0.0),
                Scored::new(uid(4), 0.0),
            ],
            siblings: Vec::new(),
        };
        let hot = HashMap::new();

        // top_k=3: c4 is excluded from hits entirely.
        let result = assemble(
            &g,
            &expanded,
            &[],
            &scores,
            &hot,
            &query(3, 10_000),
            RecallWeights::default(),
            ts(0),
            default_token_count,
        );
        assert_eq!(ids_of(&result), vec![uid(1), uid(2), uid(3)]);
        assert_eq!(result.hits.len(), 3, "top_k respected");

        // Rebuild the rendered blocks the way assemble should, then find the
        // largest score-ordered prefix that fits the budget: the context must
        // equal that prefix (whole blocks only, highest-scoring kept).
        let blocks: Vec<String> = result
            .hits
            .iter()
            .map(|h| crate::recall::format::render_block(h, &[]))
            .collect();
        let mut budget = 0usize;
        let mut kept = 0usize;
        for b in &blocks {
            if budget + default_token_count(b) <= 200 {
                budget += default_token_count(b);
                kept += 1;
            } else {
                break;
            }
        }
        let expected = blocks[..kept].join("\n\n");
        let result2 = assemble(
            &g,
            &expanded,
            &[],
            &scores,
            &hot,
            &query(3, 200),
            RecallWeights::default(),
            ts(0),
            default_token_count,
        );
        assert_eq!(result2.context, expected, "longest whole-block prefix");
        assert_eq!(result2.hits.len(), 3, "truncation never removes hits");
        assert!(
            !result2.context.contains("concept 4"),
            "c4 was cut by top_k before rendering"
        );
    }

    #[test]
    fn custom_token_fn_drives_truncation() {
        let g = graph_with(3);
        let scores = ScoreTable {
            epoch: 0,
            ranked: vec![
                Scored::new(uid(1), 1.0),
                Scored::new(uid(2), 0.8),
                Scored::new(uid(3), 0.6),
            ],
        };
        let expanded = ExpandedSet {
            required: vec![
                Scored::new(uid(1), 0.0),
                Scored::new(uid(2), 0.0),
                Scored::new(uid(3), 0.0),
            ],
            siblings: Vec::new(),
        };
        let hot = HashMap::new();

        // token_fn = byte length; budget = exactly block 1's bytes -> only
        // the highest-scoring block survives (whole-block rule).
        let hit1 = RecallHit {
            repo_scope: None,
            node_id: uid(1),
            content: "concept 1".into(),
            concept_type: Some(ConceptType::Entity),
            score: 1.0 * 0.5,
            is_canonical: false,
            blast_radius: None,
        };
        let block1 = crate::recall::format::render_block(&hit1, &[]);
        let result = assemble(
            &g,
            &expanded,
            &[],
            &scores,
            &hot,
            &query(10, block1.len()),
            RecallWeights::default(),
            ts(0),
            |s| s.len(),
        );
        assert_eq!(result.hits.len(), 3, "hits unaffected by token budget");
        assert_eq!(result.context, block1, "custom estimator honored");
        assert!(!result.context.contains("concept 2"));
    }

    #[test]
    fn max_tokens_zero_yields_empty_context_but_full_hits() {
        let g = graph_with(2);
        let scores = ScoreTable {
            epoch: 0,
            ranked: vec![Scored::new(uid(1), 1.0), Scored::new(uid(2), 0.8)],
        };
        let expanded = ExpandedSet {
            required: vec![Scored::new(uid(1), 0.0), Scored::new(uid(2), 0.0)],
            siblings: Vec::new(),
        };
        let hot = HashMap::new();
        let result = assemble(
            &g,
            &expanded,
            &[],
            &scores,
            &hot,
            &query(10, 0),
            RecallWeights::default(),
            ts(0),
            default_token_count,
        );
        assert_eq!(result.context, "");
        assert_eq!(result.hits.len(), 2);
    }

    // -----------------------------------------------------------------------
    // Reservations
    // -----------------------------------------------------------------------

    #[test]
    fn reservation_rendered_when_active_and_absent_when_expired() {
        let expanded = ExpandedSet {
            required: vec![Scored::new(uid(1), 0.0)],
            siblings: Vec::new(),
        };
        let scores = ScoreTable {
            epoch: 0,
            ranked: vec![Scored::new(uid(1), 1.0)],
        };
        let now = ts(60);
        let hot = HashMap::new();

        let run = |expires_at: Timestamp| {
            let mut g = graph_with(1);
            g.set_reservation(Reservation {
                session_id: sid(),
                node_id: uid(1),
                agent_id: AgentId::from("agent-c"),
                expires_at,
            });
            assemble(
                &g,
                &expanded,
                &[],
                &scores,
                &hot,
                &query(10, 10_000),
                RecallWeights::default(),
                now,
                default_token_count,
            )
        };

        let live = run(now + crate::time::SignedDuration::from_secs(60));
        assert_eq!(
            live.warnings,
            vec!["Reserved by agent-c until 2025-07-08T19:41:00Z".to_string()]
        );
        assert!(
            live.context.contains("Reserved by agent-c"),
            "active line shown"
        );

        let gone = run(now - crate::time::SignedDuration::from_secs(60));
        assert!(
            gone.warnings.is_empty(),
            "expired reservation renders nothing"
        );
        assert!(!gone.context.contains("Reserved by"));
    }

    // -----------------------------------------------------------------------
    // THE GOLDEN: the demo query against the shipped fixture (spec §13).
    //
    // Scenario construction (deterministic):
    // * graph + inverted index: `fixtures/session-rest-api.json`, the spec §13
    //   demo world in miniature;
    // * phase 1: the real union over that index (`limit = top_k`);
    // * phase 2: the real BFS expansion (`traversal_depth = 2`);
    // * daemon scores: the MERGED daemon scorer (`daemon::score::rescore`)
    //   over the fixture — session-relative, wall-clock-free, so the table is
    //   stable;
    // * hot list: built directly with a Conflict predicate shaped like the
    //   daemon conflict detector's, on `user schema` whose recency window
    //   derives from the caller's `now`;
    // * `now`: a fixed instant (base + 60 min), so the conflict's rebuilt
    //   `seconds_ago` is exactly 11 at read time.
    // The golden file is the byte-for-byte expected context block. The 0.35
    // recent floor is reflected there: it no longer masks a stronger
    // non-recent candidate during phase-1 ordering.
    #[cfg(feature = "fixtures")]
    #[test]
    fn golden_update_user_schema_demo_context_block() {
        use crate::config::ScoringWeights;
        use crate::daemon::score::rescore;
        use crate::fixtures;
        use crate::graph::index::InvertedIndex;
        use crate::recall::candidates::{candidates, Phase1Input};
        use crate::recall::expand::expand;

        let snap = fixtures::load_snapshot("session-rest-api").unwrap();
        let graph = Graph::from_snapshot(snap.clone()).unwrap();
        let index = InvertedIndex::from_snapshot(&snap);

        let query = RecallQuery {
            query: "update user schema".into(),
            top_k: 5,
            max_tokens: 500,
            traversal_depth: 2,
        };
        let phase1 = candidates(
            &graph,
            &index,
            Phase1Input::default(),
            &query.query,
            query.top_k,
        );
        let expanded = expand(&graph, phase1.clone(), query.traversal_depth);
        let scores = ScoreTable {
            epoch: graph.epoch(),
            ranked: rescore(&graph, &ScoringWeights::default()),
        };

        let now = ts(60);
        let us = NodeId("f0000000-0000-4000-8000-000000001001".parse().unwrap());
        let mut hot = HotList::new();
        let _ = hot.insert(conflict_entry(
            us,
            AgentId::from("agent-a"),
            vec![AgentId::from("agent-a"), AgentId::from("agent-b")],
            now - crate::time::SignedDuration::from_secs(11),
            30,
        ));

        let hot_payloads = revalidated(&mut hot, &graph, &expanded, now);
        let result = assemble(
            &graph,
            &expanded,
            &phase1,
            &scores,
            &hot_payloads,
            &query,
            RecallWeights::default(),
            now,
            default_token_count,
        );

        let golden_path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/fixtures/recall-context-golden.txt"
        );
        let golden = std::fs::read_to_string(golden_path).expect("golden context fixture present");
        assert_eq!(
            result.context, golden,
            "the demo context block is the product: it must render byte-for-byte"
        );

        // The three demo features, explicitly:
        assert!(
            result.context.contains("user schema [Entity, canonical]"),
            "canonical marker on the demo pillar"
        );
        assert!(
            result
                .context
                .contains("⚑ Load-bearing pillar — 14 nodes depend on this. Modify with caution."),
            "load-bearing warning with the graph-computed count"
        );
        assert!(
            result
                .context
                .contains("Agent A wrote to it 11 seconds ago"),
            "conflict line: writer, never the first-listed agent"
        );
        assert_eq!(result.hits[0].node_id, us, "demo pillar ranks first");
        assert!(result.hits[0].is_canonical);
        assert_eq!(result.hits[0].blast_radius, Some(14));
        // The accumulated warnings: the ⚑ line then the conflict line, in hit
        // order (user schema is the only warned hit in this result).
        assert_eq!(
            result.warnings,
            vec![
                "⚑ Load-bearing pillar — 14 nodes depend on this. Modify with caution.".to_string(),
                "Agent A wrote to it 11 seconds ago".to_string(),
            ]
        );
    }

    // The token budget charges the separator AND stops at the first
    // non-fitting block (ranked-prefix) — a lower-ranked short block must
    // not follow a skipped higher-ranked one. Provable with a tiny token_fn
    // that returns the byte length, and blocks whose sizes straddle a budget.
    #[test]
    fn budget_charges_separators_and_enforces_ranked_prefix() {
        let g = graph_with(3);
        let scores = ScoreTable {
            epoch: 0,
            ranked: vec![
                Scored::new(uid(1), 1.0),
                Scored::new(uid(2), 0.5),
                Scored::new(uid(3), 0.1),
            ],
        };
        let expanded = ExpandedSet {
            required: vec![
                Scored::new(uid(1), 0.0),
                Scored::new(uid(2), 0.0),
                Scored::new(uid(3), 0.0),
            ],
            siblings: Vec::new(),
        };
        // token_fn = byte length. The discriminating budget is derived from
        // blocks the same shape renders (the custom_token_fn pattern), so the
        // test self-adjusts when the render changes: block1+block2 fits with
        // one byte to spare only while the join separator is free, and stops
        // fitting once the "\n\n" join is charged. Under a separator-free
        // accumulator the old code rendered two blocks here; the fixed
        // code must stop at block1 (ranked-prefix: block2, though it might
        // fit alone, must NOT appear after block1).
        let hit1 = RecallHit {
            repo_scope: None,
            node_id: uid(1),
            content: "concept 1".into(),
            concept_type: Some(ConceptType::Entity),
            score: 1.0 * 0.5,
            is_canonical: false,
            blast_radius: None,
        };
        let hit2 = RecallHit {
            repo_scope: None,
            node_id: uid(2),
            content: "concept 2".into(),
            concept_type: Some(ConceptType::Entity),
            score: 0.5 * 0.5,
            is_canonical: false,
            blast_radius: None,
        };
        let block1 = crate::recall::format::render_block(&hit1, &[]);
        let block2 = crate::recall::format::render_block(&hit2, &[]);
        let result = assemble(
            &g,
            &expanded,
            &[],
            &scores,
            &HashMap::new(),
            &query(3, block1.len() + block2.len() + 1),
            RecallWeights::default(),
            ts(60),
            byte_len,
        );
        let contexts = result.context.split("\n\n").collect::<Vec<_>>();
        assert_eq!(
            contexts.len(),
            1,
            "ranked-prefix: only the first block fits"
        );
        assert!(result.context.starts_with("concept 1"), "first block kept");

        // With a large budget everything fits in rank order.
        let all = assemble(
            &g,
            &expanded,
            &[],
            &scores,
            &HashMap::new(),
            &query(3, 10_000),
            RecallWeights::default(),
            ts(60),
            byte_len,
        );
        assert_eq!(all.context.split("\n\n").count(), 3);
    }

    // The context is a STRICT ranked prefix.
    // A lower-ranked block that would fit alone must NOT appear after a
    // higher-ranked block that does not fit. Sizes are computed at runtime so
    // the test is robust to render changes.
    #[test]
    fn ranked_prefix_stops_at_first_nonfit_block() {
        let mut g = Graph::new(sid());
        let i1 = interaction(1);
        g.insert_interaction(i1.clone()).unwrap();
        // Long, highest-scoring block (does not fit); short, lower-scoring block
        // (fits alone). Correct code: the short block never renders. Below the
        // #130 marker's size the context is empty; above it the long block is
        // truncated and still nothing follows it.
        g.insert_concept(concept(1, i1.id, &"A".repeat(60)), i1.id)
            .unwrap();
        g.insert_concept(concept(2, i1.id, "B"), i1.id).unwrap();
        let scores = ScoreTable {
            epoch: 0,
            ranked: vec![Scored::new(uid(1), 1.0), Scored::new(uid(2), 0.1)],
        };
        let expanded = ExpandedSet {
            required: vec![Scored::new(uid(1), 0.0), Scored::new(uid(2), 0.0)],
            siblings: Vec::new(),
        };
        let long = format!("{} [Entity] (score 0.50)", "A".repeat(60));
        let short = "B [Entity] (score 0.05)".to_owned();
        assert!(long.len() > short.len());
        // Budget fits the short block alone but not the long block.
        let budget = short.len() + 2;
        assert!(budget < long.len(), "budget must exclude the long block");
        let result = assemble(
            &g,
            &expanded,
            &[],
            &scores,
            &HashMap::new(),
            &RecallQuery {
                query: "irrelevant".into(),
                top_k: 2,
                max_tokens: budget,
                traversal_depth: 2,
            },
            RecallWeights::default(),
            ts(60),
            byte_len,
        );
        assert_eq!(
            result.context, "",
            "below the marker's size a non-fitting top block yields empty \
             context, never a lower block"
        );
        assert!(!result.context.contains("B [Entity]"));

        // #130: a budget above the marker's size but still below the long
        // block truncates the long block, and the short one stays out.
        let full_long = crate::recall::format::render_block(&result.hits[0], &[]);
        let truncated = assemble(
            &g,
            &expanded,
            &[],
            &scores,
            &HashMap::new(),
            &RecallQuery {
                query: "irrelevant".into(),
                top_k: 2,
                max_tokens: full_long.len() - 1,
                traversal_depth: 2,
            },
            RecallWeights::default(),
            ts(60),
            byte_len,
        );
        assert!(truncated.truncation.is_some(), "{}", truncated.context);
        assert!(truncated.context.starts_with('A'), "{}", truncated.context);
        assert!(
            !truncated.context.contains("B [Entity]"),
            "a lower-ranked block never follows the truncated one: {}",
            truncated.context
        );
        assert!(truncated.context.len() < full_long.len());
    }

    // A graph-missing member within top_k (e.g. a stale durable vector id)
    // must NOT consume a top_k slot — the next valid member fills it.
    #[test]
    fn stale_graph_missing_member_does_not_consume_top_k_slot() {
        // expanded.required includes uid(9) which is NOT in the graph (stale
        // vector id), ahead of the valid c1. top_k=1 must yield [c1], not [].
        let g = graph_with(3);
        let scores = ScoreTable {
            epoch: 0,
            ranked: vec![],
        };
        let expanded = ExpandedSet {
            required: vec![
                Scored::new(uid(9), 0.9), // graph-missing / stale
                Scored::new(uid(1), 0.1),
            ],
            siblings: Vec::new(),
        };
        let result = assemble(
            &g,
            &expanded,
            &[],
            &scores,
            &HashMap::new(),
            &query(1, 10_000),
            RecallWeights::default(),
            ts(60),
            byte_len,
        );
        assert_eq!(ids_of(&result), vec![uid(1)], "valid member fills the slot");
    }

    fn byte_len(s: &str) -> usize {
        s.len()
    }

    // -----------------------------------------------------------------------
    // Structured recall payload golden (blended pipeline)
    // -----------------------------------------------------------------------

    /// Walk `id` through the audited transition path and stop at `to` (the
    /// state machine forbids skipping stages, so partial promotions must be
    /// walked hop by hop).
    fn promote_to(g: &mut Graph, id: u64, to: CanonizationStatus) {
        use crate::types::CanonizationEvent;
        for (from, target) in [
            (CanonizationStatus::None, CanonizationStatus::Candidate),
            (CanonizationStatus::Candidate, CanonizationStatus::Venerable),
            (CanonizationStatus::Venerable, CanonizationStatus::Canonical),
        ] {
            g.apply_canonization_transition(CanonizationEvent {
                id: NodeId::new(),
                session_id: sid(),
                node_id: uid(id),
                from_status: from,
                to_status: target,
                blast_radius: None,
                last_demotion_time: None,
                occurred_at: ts(0),
                reason: None,
            })
            .unwrap();
            if target == to {
                break;
            }
        }
    }

    fn dep_edge(src: u64, dst: u64) -> crate::types::Edge {
        crate::types::Edge {
            event_time: None,
            id: NodeId::new(),
            session_id: sid(),
            source: uid(src),
            target: uid(dst),
            edge_type: crate::types::EdgeType::Dependency,
            weight: 1.0,
            reinforcements: 1,
            created_at: ts(0),
            last_reinforced: ts(0),
        }
    }

    /// The blended payload golden — one result carrying the full annotation family:
    /// a Canonical load-bearing hit, a Candidate, a conflict, a non-conflict
    /// hot condition, a reservation, and an annotation-free hit. The payload
    /// is pinned byte-for-byte in `fixtures/recall-h3-goldens.json`.
    #[test]
    fn h3_blended_payload_matches_golden() {
        let mut g = Graph::new(sid());
        let i1 = interaction(1);
        g.insert_interaction(i1.clone()).unwrap();
        let contents = [
            (1u64, "user schema"),
            (2, "auth middleware"),
            (3, "rate limiter"),
            (4, "caching layer"),
            (5, "logging config"),
            (6, "ping endpoint"),
        ];
        for (id, content) in contents {
            g.insert_concept(concept(id, i1.id, content), i1.id)
                .unwrap();
        }
        promote_to(&mut g, 1, CanonizationStatus::Canonical);
        promote_to(&mut g, 2, CanonizationStatus::Candidate);

        // Two dependents of the canonical pillar (blast radius 2): each
        // depends on it through a Dependency edge into it (#36). They are
        // never candidates, so they never become hits.
        for id in [7u64, 8] {
            g.insert_concept(concept(id, i1.id, &format!("dep {id}")), i1.id)
                .unwrap();
            g.upsert_edge(dep_edge(id, 1)).unwrap();
        }

        // A soft lock another agent holds on the reservation hit.
        g.set_reservation(Reservation {
            session_id: sid(),
            node_id: uid(5),
            agent_id: AgentId::from("agent-c"),
            expires_at: ts(60) + crate::time::SignedDuration::from_secs(3600),
        });

        // Hot entries, re-validated at the pinned `now`: a conflict on uid(3)
        // (written 11s ago, the spec §13 sentence) and a HighRisk condition on
        // uid(4) (the non-conflict hot kind).
        let mut hot = HotList::new();
        let agents = vec![AgentId::from("agent-a"), AgentId::from("agent-b")];
        let writer = AgentId::from("agent-a");
        let write_at = ts(60) - crate::time::SignedDuration::from_secs(11);
        let conflict_agents = agents.clone();
        let conflict_writer = writer.clone();
        let _ = hot.insert(HotListEntry::new(
            uid(3),
            Condition::Conflict,
            HotListPayload::Conflict {
                agents: agents.clone(),
                writer: writer.clone(),
                seconds_ago: 999, // stale sentinel: revalidate must rebuild
            },
            move |_, now| {
                let secs = now.duration_since(write_at).as_secs();
                if (0..=30).contains(&secs) {
                    Some(HotListPayload::Conflict {
                        agents: conflict_agents.clone(),
                        writer: conflict_writer.clone(),
                        seconds_ago: secs as u64,
                    })
                } else {
                    None
                }
            },
        ));
        let high_risk = HotListPayload::HighRisk {
            reason: "8 dependents share this pillar".into(),
        };
        let _ = hot.insert(HotListEntry::new(
            uid(4),
            Condition::HighRiskModification,
            high_risk.clone(),
            move |_, _| Some(high_risk.clone()),
        ));

        let scores = ScoreTable {
            epoch: 0,
            ranked: vec![
                Scored::new(uid(1), 1.0),
                Scored::new(uid(2), 0.9),
                Scored::new(uid(3), 0.8),
                Scored::new(uid(4), 0.7),
                Scored::new(uid(5), 0.6),
                Scored::new(uid(6), 0.5),
            ],
        };
        let expanded = ExpandedSet {
            required: (1u64..=6).map(|i| Scored::new(uid(i), 0.0)).collect(),
            siblings: Vec::new(),
        };
        let now = ts(60);
        let hot_payloads = revalidated(&mut hot, &g, &expanded, now);
        let result = assemble(
            &g,
            &expanded,
            &[],
            &scores,
            &hot_payloads,
            &query(10, 10_000),
            RecallWeights::default(),
            now,
            default_token_count,
        );

        // The six required kinds, from typed producers:
        let hit = |content: &str| {
            result
                .detailed
                .iter()
                .find(|h| h.content == content)
                .unwrap_or_else(|| panic!("hit {content} present"))
        };
        assert_eq!(
            hit("user schema").status,
            Some(CanonizationStatus::Canonical)
        );
        assert_eq!(
            hit("user schema").annotations[0].kind,
            AnnotationKind::LoadBearing
        );
        assert_eq!(
            hit("auth middleware").status,
            Some(CanonizationStatus::Candidate)
        );
        assert_eq!(
            hit("rate limiter").annotations[0].kind,
            AnnotationKind::Conflict
        );
        assert_eq!(
            hit("caching layer").annotations[0].kind,
            AnnotationKind::Hot
        );
        assert_eq!(
            hit("logging config").annotations[0].kind,
            AnnotationKind::Reservation
        );
        assert!(hit("ping endpoint").annotations.is_empty());
        assert!(
            result.detailed.iter().all(|h| h.included_in_context),
            "a 10k budget includes every block"
        );
        // Status came from the graph snapshot, never `is_canonical`: the
        // Candidate is not canonical yet still carries its full status.
        assert!(!result.hits[1].is_canonical);

        // The wire shape is the golden.
        let actual = serde_json::to_value(&result).expect("payload serializes");
        let golden_path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/fixtures/recall-h3-goldens.json"
        );
        let golden: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(golden_path).expect("golden fixture present"),
        )
        .expect("golden parses");
        assert_eq!(
            actual, golden["blended"],
            "blended structured payload must match the golden"
        );
    }

    #[test]
    fn cold_start_uses_one_query_scale_for_old_and_new_candidates() {
        let g = graph_with(4);
        let phase1 = vec![
            Scored::new(uid(1), 0.60), // old noise, high daemon score
            Scored::new(uid(2), 0.75), // established relevant, low daemon score
            Scored::new(uid(3), 0.80), // fresh relevant text/image
            Scored::new(uid(4), 0.68), // fresh irrelevant image
        ];
        let expanded = ExpandedSet {
            required: phase1.clone(),
            siblings: Vec::new(),
        };
        let old_scores = ScoreTable {
            epoch: 1,
            ranked: vec![Scored::new(uid(1), 0.90), Scored::new(uid(2), 0.20)],
        };
        let run = |scores: &ScoreTable, weights| {
            assemble(
                &g,
                &expanded,
                &phase1,
                scores,
                &HashMap::new(),
                &query(4, 10_000),
                weights,
                ts(0),
                default_token_count,
            )
        };
        let cold = run(&old_scores, RecallWeights::default());
        assert_eq!(ids_of(&cold), vec![uid(3), uid(2), uid(4), uid(1)]);
        assert!(cold.cold_start);
        let cold_scores: Vec<f64> = cold.hits.iter().map(|hit| hit.score).collect();
        for (actual, expected) in cold_scores.iter().zip([0.40, 0.375, 0.34, 0.30]) {
            assert!(approx(*actual, expected));
        }

        // Keep the configured query weight as a common factor. The daemon
        // share is withheld until it is available for every phase-1 concept.
        let weighted = run(
            &old_scores,
            RecallWeights {
                w_daemon: 0.25,
                w_query: 0.75,
            },
        );
        assert_eq!(ids_of(&weighted), ids_of(&cold));
        for (hit, expected) in weighted.hits.iter().zip([0.60, 0.5625, 0.51, 0.45]) {
            assert!(approx(hit.score, expected));
        }

        // A later daemon table restores the ordinary mix for every member.
        // The resulting rank change is accepted and documented.
        let settled_scores = ScoreTable {
            epoch: 2,
            ranked: vec![
                Scored::new(uid(1), 0.90),
                Scored::new(uid(2), 0.20),
                Scored::new(uid(3), 0.10),
                Scored::new(uid(4), 0.60),
            ],
        };
        let settled = run(&settled_scores, RecallWeights::default());
        assert_eq!(ids_of(&settled), vec![uid(1), uid(4), uid(2), uid(3)]);
        assert!(!settled.cold_start);
        assert!(approx(settled.hits[0].score, 0.75));
        assert!(approx(settled.hits[1].score, 0.64));
    }

    #[test]
    fn explicit_daemon_zero_and_structural_absence_do_not_start_cold_mode() {
        let g = graph_with(3);
        let phase1 = vec![Scored::new(uid(1), 0.60), Scored::new(uid(2), 0.80)];
        let expanded = ExpandedSet {
            required: vec![
                Scored::new(uid(1), 0.0),
                Scored::new(uid(2), 0.0),
                Scored::new(uid(3), 0.0), // BFS-only, absent from score table
            ],
            siblings: Vec::new(),
        };
        let scores = ScoreTable {
            epoch: 1,
            ranked: vec![Scored::new(uid(1), 0.90), Scored::new(uid(2), 0.0)],
        };
        let result = assemble(
            &g,
            &expanded,
            &phase1,
            &scores,
            &HashMap::new(),
            &query(3, 10_000),
            RecallWeights::default(),
            ts(0),
            default_token_count,
        );
        assert_eq!(ids_of(&result), vec![uid(1), uid(2), uid(3)]);
        assert!(approx(result.hits[0].score, 0.75));
        assert!(approx(result.hits[1].score, 0.40));
        assert!(approx(result.hits[2].score, 0.0));
    }

    #[test]
    fn recent_only_unscored_hit_does_not_switch_query_order() {
        let g = graph_with(2);
        let phase1 = vec![Scored::new(uid(1), 0.80), Scored::new(uid(2), 0.35)];
        let expanded = ExpandedSet {
            required: phase1.clone(),
            siblings: Vec::new(),
        };
        let scores = ScoreTable {
            epoch: 1,
            ranked: vec![Scored::new(uid(1), 0.80)],
        };
        let mut legs = HashMap::new();
        legs.insert(
            uid(1),
            LegScores {
                keyword: Some(0.80),
                ..LegScores::default()
            },
        );
        legs.insert(
            uid(2),
            LegScores {
                recent: Some(0.35),
                ..LegScores::default()
            },
        );
        let run = |legs: &HashMap<NodeId, LegScores>| {
            assemble_with_legs(
                &g,
                &expanded,
                &phase1,
                Some(legs),
                &scores,
                &HashMap::new(),
                &query(2, 10_000),
                RecallWeights::default(),
                crate::Config::default().canonization_edge_min_age,
                true,
                None,
                ts(0),
                default_token_count,
            )
        };
        let ordinary = run(&legs);
        assert_eq!(ids_of(&ordinary), vec![uid(1), uid(2)]);
        assert!(approx(ordinary.hits[0].score, 0.80));
        assert!(approx(ordinary.hits[1].score, 0.175));

        // A vector score equal to RECENT_SCORE is still query evidence: the
        // leg's presence, not its numeric value, controls cold mode.
        legs.get_mut(&uid(2)).unwrap().vector = Some(0.35);
        let cold = run(&legs);
        assert_eq!(ids_of(&cold), vec![uid(1), uid(2)]);
        assert!(approx(cold.hits[0].score, 0.40));
        assert!(approx(cold.hits[1].score, 0.175));
    }

    #[test]
    fn daemon_only_weight_does_not_switch_to_query_order() {
        let g = graph_with(2);
        let phase1 = vec![Scored::new(uid(1), 0.60), Scored::new(uid(2), 0.80)];
        let expanded = ExpandedSet {
            required: phase1.clone(),
            siblings: Vec::new(),
        };
        let scores = ScoreTable {
            epoch: 1,
            ranked: vec![Scored::new(uid(1), 0.90)],
        };
        let result = assemble(
            &g,
            &expanded,
            &phase1,
            &scores,
            &HashMap::new(),
            &query(2, 10_000),
            RecallWeights {
                w_daemon: 1.0,
                w_query: 0.0,
            },
            ts(0),
            default_token_count,
        );
        assert_eq!(ids_of(&result), vec![uid(1), uid(2)]);
        assert!(approx(result.hits[0].score, 0.90));
        assert!(approx(result.hits[1].score, 0.0));
    }

    #[test]
    fn stale_vector_id_absent_from_the_graph_does_not_start_cold_mode() {
        // The vector leg can return an id the graph no longer holds (a store
        // row whose concept was removed); `rank` keeps it in phase 1. It is
        // unscored by construction, but it is not a fresh concept, so it
        // must not withhold the daemon share from everything else.
        let g = graph_with(1);
        let stale = uid(9);
        let phase1 = vec![Scored::new(stale, 0.90), Scored::new(uid(1), 0.80)];
        let expanded = ExpandedSet {
            required: vec![Scored::new(uid(1), 0.80)],
            siblings: Vec::new(),
        };
        let scores = ScoreTable {
            epoch: 1,
            ranked: vec![Scored::new(uid(1), 0.60)],
        };
        let mut legs = HashMap::new();
        legs.insert(
            stale,
            LegScores {
                vector: Some(0.90),
                ..LegScores::default()
            },
        );
        legs.insert(
            uid(1),
            LegScores {
                vector: Some(0.80),
                ..LegScores::default()
            },
        );
        for legs in [None, Some(&legs)] {
            let result = assemble_with_legs(
                &g,
                &expanded,
                &phase1,
                legs,
                &scores,
                &HashMap::new(),
                &query(2, 10_000),
                RecallWeights::default(),
                crate::Config::default().canonization_edge_min_age,
                true,
                None,
                ts(0),
                default_token_count,
            );
            assert_eq!(ids_of(&result), vec![uid(1)]);
            // Blended: 0.5 × 0.60 + 0.5 × 0.80, not cold 0.5 × 0.80.
            assert!(approx(result.hits[0].score, 0.70));
        }
    }

    /// From the #79 review: a fresh unscored keyword hit that query-only order
    /// would place below the `top_k` cut cannot be shown in either mode, so
    /// it must not withhold the daemon share from the hits that are shown.
    /// Moved inside the cut, the same hit does switch the recall to cold.
    #[test]
    fn unscored_hit_below_the_top_k_cut_keeps_the_blend() {
        let g = graph_with(4);
        let scores = ScoreTable {
            epoch: 1,
            ranked: vec![
                Scored::new(uid(1), 0.10), // relevant, low daemon score
                Scored::new(uid(2), 0.90), // weaker match, high daemon score
                Scored::new(uid(3), 0.20),
            ],
        };
        let mut legs = HashMap::new();
        for id in 1..=4 {
            legs.insert(
                uid(id),
                LegScores {
                    keyword: Some(1.0),
                    ..LegScores::default()
                },
            );
        }
        let run = |fresh_q: f64| {
            let phase1 = vec![
                Scored::new(uid(1), 0.80),
                Scored::new(uid(2), 0.70),
                Scored::new(uid(3), 0.60),
                Scored::new(uid(4), fresh_q), // fresh, no daemon entry
            ];
            let expanded = ExpandedSet {
                required: phase1.clone(),
                siblings: Vec::new(),
            };
            assemble_with_legs(
                &g,
                &expanded,
                &phase1,
                Some(&legs),
                &scores,
                &HashMap::new(),
                &query(2, 10_000),
                RecallWeights::default(),
                crate::Config::default().canonization_edge_min_age,
                true,
                None,
                ts(0),
                default_token_count,
            )
        };

        // Rank 4 by q with top_k 2: the blend stands for every shown hit.
        let below = run(0.20);
        assert_eq!(ids_of(&below), vec![uid(2), uid(1)]);
        assert!(approx(below.hits[0].score, 0.80)); // 0.5 × 0.90 + 0.5 × 0.70
        assert!(approx(below.hits[1].score, 0.45)); // 0.5 × 0.10 + 0.5 × 0.80
        assert!(!below.cold_start, "nothing unscored is shown");

        // Rank 1 by q: the fresh hit could be shown, so the recall is cold.
        let inside = run(0.95);
        assert_eq!(ids_of(&inside), vec![uid(4), uid(1)]);
        assert!(approx(inside.hits[0].score, 0.475));
        assert!(approx(inside.hits[1].score, 0.40));
        assert!(inside.cold_start, "the result reports cold mode (M2)");
    }

    /// The force-included edge of the same rule: a hot-listed fresh hit is emitted past
    /// `top_k`, so it can be shown and still switches the recall to cold.
    #[test]
    fn unscored_hot_hit_below_the_top_k_cut_still_starts_cold_mode() {
        let g = graph_with(3);
        let phase1 = vec![
            Scored::new(uid(1), 0.80),
            Scored::new(uid(2), 0.70),
            Scored::new(uid(3), 0.20), // fresh, no daemon entry, hot
        ];
        let expanded = ExpandedSet {
            required: phase1.clone(),
            siblings: Vec::new(),
        };
        let scores = ScoreTable {
            epoch: 1,
            ranked: vec![Scored::new(uid(1), 0.10), Scored::new(uid(2), 0.90)],
        };
        let mut hot = HashMap::new();
        hot.insert(
            uid(3),
            vec![HotListPayload::Stale {
                seconds_inactive: 60,
            }],
        );
        let result = assemble(
            &g,
            &expanded,
            &phase1,
            &scores,
            &hot,
            &query(1, 10_000),
            RecallWeights::default(),
            ts(0),
            default_token_count,
        );
        assert_eq!(ids_of(&result), vec![uid(1), uid(3)]);
        assert!(approx(result.hits[0].score, 0.40));
        assert!(approx(result.hits[1].score, 0.10));
    }

    /// From the #79 review: a reservation holder the blend would show keeps its
    /// slot and its Reservation warning in cold mode, even when query-only
    /// order ranks it below the cut. A holder the blend would not show is
    /// not promoted, and the blend itself forces no holder.
    #[test]
    fn cold_mode_keeps_a_reservation_holder_the_blend_would_show() {
        let mut g = graph_with(3);
        let now = ts(60);
        for id in [1, 3] {
            g.set_reservation(Reservation {
                session_id: sid(),
                node_id: uid(id),
                agent_id: AgentId::from("agent-c"),
                expires_at: now + crate::time::SignedDuration::from_secs(60),
            });
        }
        let scores = ScoreTable {
            epoch: 1,
            ranked: vec![
                Scored::new(uid(1), 0.90), // reserved, shown by the blend
                Scored::new(uid(3), 0.05), // reserved, shown by neither
            ],
        };
        let run = |fresh_q: f64| {
            let phase1 = vec![
                Scored::new(uid(1), 0.30),
                Scored::new(uid(2), fresh_q), // fresh, no daemon entry
                Scored::new(uid(3), 0.10),
            ];
            let expanded = ExpandedSet {
                required: phase1.clone(),
                siblings: Vec::new(),
            };
            assemble(
                &g,
                &expanded,
                &phase1,
                &scores,
                &HashMap::new(),
                &query(1, 10_000),
                RecallWeights::default(),
                now,
                default_token_count,
            )
        };

        // Cold: the fresh hit takes the one slot, the blend's reserved hit
        // stays (at its cold score) with its warning, uid 3 stays out.
        let cold = run(0.80);
        assert!(cold.cold_start);
        assert_eq!(ids_of(&cold), vec![uid(2), uid(1)]);
        assert!(approx(cold.hits[1].score, 0.15));
        assert_eq!(
            cold.warnings,
            vec!["Reserved by agent-c until 2025-07-08T19:41:00Z".to_string()]
        );

        // Blend (the fresh hit cannot be shown): one hit, no forcing.
        let blend = run(0.05);
        assert!(!blend.cold_start);
        assert_eq!(ids_of(&blend), vec![uid(1)]);
    }

    /// From the #79 review: kept reservation holders take no `top_k` slot in cold
    /// mode, so a cold result holds `top_k` query-ranked hits plus the holders
    /// it keeps, and never more: a holder the blend would not show is not
    /// added.
    #[test]
    fn a_cold_result_exceeds_top_k_by_exactly_the_kept_reservation_holders() {
        let mut g = graph_with(5);
        let now = ts(60);
        // uid 5 also holds a reservation, but the blend does not show it.
        let holders = [uid(1), uid(3)];
        for id in [uid(1), uid(3), uid(5)] {
            g.set_reservation(Reservation {
                session_id: sid(),
                node_id: id,
                agent_id: AgentId::from("agent-c"),
                expires_at: now + crate::time::SignedDuration::from_secs(60),
            });
        }
        // The blend shows both holders (0.50 and 0.525 against 0.45).
        let scores = ScoreTable {
            epoch: 1,
            ranked: vec![
                Scored::new(uid(1), 0.90),
                Scored::new(uid(3), 0.95),
                Scored::new(uid(4), 0.10),
                Scored::new(uid(5), 0.05),
            ],
        };
        let phase1 = vec![
            Scored::new(uid(1), 0.10),
            Scored::new(uid(2), 0.95), // fresh, no daemon entry
            Scored::new(uid(3), 0.10),
            Scored::new(uid(4), 0.80),
            Scored::new(uid(5), 0.70),
        ];
        let expanded = ExpandedSet {
            required: phase1.clone(),
            siblings: Vec::new(),
        };
        let top_k = 2;
        let result = assemble(
            &g,
            &expanded,
            &phase1,
            &scores,
            &HashMap::new(),
            &query(top_k, 10_000),
            RecallWeights::default(),
            now,
            default_token_count,
        );
        assert!(result.cold_start);
        let ids: HashSet<NodeId> = ids_of(&result).into_iter().collect();
        assert_eq!(ids, HashSet::from([uid(1), uid(2), uid(3), uid(4)]));
        let kept = result
            .hits
            .iter()
            .filter(|h| holders.contains(&h.node_id))
            .count();
        assert_eq!(kept, holders.len());
        assert_eq!(
            result.hits.len(),
            top_k + kept,
            "top_k plus the kept holders"
        );
        assert_eq!(result.warnings.len(), holders.len());
    }

    // #175: graph relevance through the actual assembly path.
    mod graph_relevance;

    // #198: the suspected-supersession surface.
    mod suspected;
}

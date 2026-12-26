//! Write operations: session metadata, `derive` / `record_action` (sync and
//! acknowledged-before-the-embedder), `demote`, `retract`, and soft locks.
//!
//! Invariants kept here:
//!
//! * every mutating method enters the writers gate first ([`super::gate`]);
//! * **the graph lock is never held across `.await`**: each method takes it,
//!   works, releases, and only then does I/O;
//! * **graph before index**: every concept write is mirrored into the inverted
//!   index through `mirror_concepts` (graph read, then index write), and
//!   `retract` removes from both under the graph write lock;
//! * **interactions are server-stamped** from the process clock
//!   (`begin_interaction_full`); no caller supplies a timestamp;
//! * the synchronous surface stays synchronous and read-your-writes; the
//!   `*_async_as` methods are the additive J3 path that validates on the call
//!   path, pins the interaction, and hands the job to the write queue, whose
//!   execution and receipt state `Memory` owns ([`Memory::pipeline`]).

use std::time::Duration;

use crate::time::Timestamp;

use super::{DryRun, ImpactReport, Memory};
use crate::graph::action::{record_action as graph_record_action, Action, ActionOutcome};
use crate::graph::canonical::CanonicalizeResult;
use crate::graph::cite;
use crate::graph::demote;
use crate::graph::derive::{derive_cited, DeriveOutcome, ParentOf};
use crate::graph::reserve::{release as graph_release, reserve as graph_reserve};
use crate::graph::{hybrid, Graph};
use crate::recall::format;
use crate::surface::resolve::{attribute_foreign, ForeignScopes, NoForeignScopes};
use crate::types::{
    AgentId, ConceptCitations, ConceptType, Interaction, LamboError, MatchStrategy, Node, NodeId,
    PinnedCitations, Reservation, SessionId, StoreError,
};
use crate::writeq::{Submitted, WritePipeline};
use std::sync::Arc;

/// Bound on [`Memory::retract`]'s durable blast-radius query (R2-5).
///
/// It was the one store call on a user-facing path with no bound at all, and
/// the writers gate turned that into `close()`'s problem: `retract` holds a
/// read permit across this await, so `close()`'s step 0 waited on it — an
/// unresponsive backend made shutdown unbounded, defeating the point of the
/// `FLUSH_ATTEMPT_TIMEOUT` bound on step 4.
///
/// **The same 30s as [`hybrid::HYBRID_IO_TIMEOUT`]**, and defined from it so
/// there is one number: that constant bounds exactly this shape — the store I/O
/// of a `&self` write method that holds the gate — and `retract` earning its own
/// value would only invite the two to drift. Named for its own site because the
/// hybrid *derive* path is not the caller.
pub(super) const RETRACT_IO_TIMEOUT: Duration = hybrid::HYBRID_IO_TIMEOUT;

/// Resolve a caller-supplied string to a concept id.
///
/// The text is asked as a label (`Entity`), so the durable-name rule never
/// refuses a retract target (#375). In order:
///
/// 1. a full node id names exactly that concept (#129);
/// 2. a durable name the text reaches, in any word order, names its target;
/// 3. otherwise the concepts holding the text's canonical key that the text
///    is ([`crate::graph::canonical::same_concept`]): a label (`Entity`,
///    `Resource`) in any order of its words, a statement only in its own
///    word order. The key is read through the
///    legacy synonym table, so a synonym still reaches a label; it no
///    longer reaches a statement, whose word order the table cannot give;
/// 4. then an exact `content` match, which is what makes an `Observation`
///    reachable: the key index leaves Observations out by design.
///
/// Retract is destructive, so it never picks between two concepts the text
/// could mean. It is refused as
/// [`ReferenceRefusalKind::Ambiguous`](crate::types::ReferenceRefusalKind),
/// listing the candidates, when:
///
/// * step 3 finds two (a label written in another order beside a statement
///   in the text's order), unless exactly one of them has the text as its
///   exact content;
/// * step 2 or 3 answers, and the text is also the exact content of another
///   concept: an Observation, a concept a legacy synonym row keys apart, or
///   (#129) another repository's path of the same name;
/// * step 4 finds two: an Observation repeated word for word, or two
///   repositories' paths.
pub(super) fn resolve_concept(graph: &Graph, target: &str) -> Result<NodeId, LamboError> {
    use crate::graph::canonical::{name_leg, ordered_stems, same_concept, text_key};
    use crate::surface::resolve::{is_hyphenated_id, parse_full_id};
    if let Some(id) = is_hyphenated_id(target.trim())
        .then(|| parse_full_id(target.trim()))
        .flatten()
        && matches!(graph.node(id), Some(Node::Concept(_)))
    {
        return Ok(id);
    }
    let exact: Vec<NodeId> = graph
        .concepts()
        .filter(|c| c.content == target)
        .map(|c| c.id)
        .collect();
    let named = match name_leg(target, ConceptType::Entity, graph)? {
        Some(CanonicalizeResult::Matched { node, .. }) => Some(node),
        _ => None,
    };
    let mut candidates: Vec<NodeId> = match named {
        // The name answers in any word order.
        Some(node) => vec![node],
        None => {
            let key = text_key(target, graph);
            let order = ordered_stems(target);
            let keyed: Vec<NodeId> = graph
                .concepts_by_key(&key)
                .iter()
                .copied()
                .filter(|id| {
                    matches!(graph.node(*id), Some(Node::Concept(c))
                        if same_concept(ConceptType::Entity, &key, &order, c))
                })
                .collect();
            let own: Vec<NodeId> = keyed
                .iter()
                .copied()
                .filter(|id| exact.contains(id))
                .collect();
            // Its own words settle a text two keyed concepts answer to.
            if own.len() == 1 {
                own
            } else {
                keyed
            }
        }
    };
    // If the text is also some other concept's own content, the caller may
    // mean either.
    for id in exact {
        if !candidates.contains(&id) {
            candidates.push(id);
        }
    }
    match candidates.as_slice() {
        [] => Err(LamboError::Store(StoreError::NotFound(format!(
            "no concept matching {target:?} in session {}",
            graph.session_id()
        )))),
        [one] => Ok(*one),
        _ => {
            let key_of = |id: NodeId| match graph.node(id) {
                Some(Node::Concept(c)) => Some(c.canonical_key.clone()),
                _ => None,
            };
            candidates.sort_by(|a, b| {
                crate::types::tie_break_by_key(key_of(*a).as_deref(), a, key_of(*b).as_deref(), b)
            });
            Err(crate::surface::resolve::refusal(
                crate::types::ReferenceField::RetractTarget,
                None,
                target,
                crate::types::ReferenceRefusalKind::Ambiguous {
                    candidates: crate::surface::resolve::candidates(graph, &candidates),
                },
            ))
        }
    }
}

impl Memory {
    /// Bind a durable, normalized name to an existing concept identity.
    /// Returns `false` for an identical repeated binding. Conflicting names
    /// and concept keys are refused; a name is never retargeted.
    pub fn declare_name(&self, name: &str, target: NodeId) -> Result<bool, LamboError> {
        let _writing = self.begin_write_sync()?;
        let changed = {
            let mut graph = self.graph.write();
            graph.ensure_replay_writable()?;
            graph.declare_name(name, target)?
        };
        self.daemon.wake();
        Ok(changed)
    }

    /// Declare the session's root goal (spec §9 drift anchor). Concepts the
    /// goal names are promoted to `Venerable` through the audited transition
    /// path, so the promotion is durable. A goal text names a concept by its
    /// exact content or stored key, or as a content reference with that text
    /// would reach it ([`crate::graph::Graph::root_goal_concepts`]).
    pub fn set_root_goal(&self, goals: &[&str]) -> Result<(), LamboError> {
        let _writing = self.begin_write_sync()?;
        let value = serde_json::to_value(goals)
            .map_err(|e| LamboError::Config(format!("set_root_goal: {e}")))?;
        {
            let mut graph = self.graph.write();
            graph.ensure_replay_writable()?;
            graph.set_root_goal(Some(value));
        }
        self.daemon.wake();
        Ok(())
    }

    /// Declare a durable name for an existing concept. The target must already
    /// exist; normalization and collisions follow the graph's name contract.
    /// Prefer this operation to the legacy graph-only synonym importer.
    pub fn declare_synonym(&self, source: &str, canonical: &str) -> Result<(), LamboError> {
        let _writing = self.begin_write_sync()?;
        let mut graph = self.graph.write();
        graph.ensure_replay_writable()?;
        let (target, _) = crate::surface::resolve::resolve_existing_scoped(
            &graph,
            crate::types::ReferenceField::DependsOn,
            None,
            canonical,
            None,
        )?;
        graph.declare_name(source, target)?;
        self.daemon.wake();
        Ok(())
    }

    /// Record one explicit human confirmation of a concept (C2, spec §3.2's
    /// "Human Confirmed" term — the solo score's `Human Confirmed × 4.0`).
    ///
    /// ## What "human confirmed" means operationally
    ///
    /// A **deliberate human verdict on one concept**, carried by a dedicated
    /// verb rather than inferred: no agent write path (`derive`,
    /// `record_action`, recall) reaches this counter, so agent activity cannot
    /// inflate the heaviest term in the solo formula. Each call bumps the
    /// concept's `human_confirmed` count by one and appends an `UpsertNode`
    /// mutation, so the value is durable on every store adapter. Surfacing the
    /// verb on MCP/CLI is deliberately deferred: unlike `event_time`, whose MCP
    /// wire form now has a historical-ingest consumer, `confirm_human` still
    /// needs a consumer-designed wire contract. The in-process API remains the
    /// contract future confirm tooling will call.
    ///
    /// A missing id or a non-concept node is an error — a confirmation that
    /// cannot be applied must fail loudly, never silently vanish.
    pub fn confirm_human(&self, node: NodeId) -> Result<i32, LamboError> {
        let _writing = self.begin_write_sync()?;
        let confirmed = {
            let mut graph = self.graph.write();
            graph.ensure_replay_writable()?;
            graph.confirm_human(node)?
        };
        self.daemon.wake();
        Ok(confirmed)
    }

    /// Derive concepts from a fresh interaction (spec §7) — **async**.
    ///
    /// Async because `MatchStrategy::Hybrid` dispatches to
    /// [`crate::graph::hybrid::derive`], which embeds and queries the store.
    /// One shape serves both strategies rather than two divergent signatures;
    /// the `Canonical` arm does no I/O and never awaits.
    ///
    /// Mirrors every created **and** matched concept into the inverted index
    /// (`index.add` is idempotent per node id, so re-mirroring a matched
    /// concept is a cheap re-index, not a duplicate posting).
    ///
    /// Every refusal of the input itself comes before the interaction is
    /// opened and leaves nothing behind (the strategy's pre-pass, as on the
    /// asynchronous ack). A failure after that (the embedder, the store, or a
    /// concurrent write that changed what the input means) leaves the
    /// interaction in the graph: interactions are append-only in v0.1 (spec
    /// §9) and an empty one is harmless. `derive` itself is
    /// validate-then-mutate, so no partial concept write can survive an
    /// error.
    pub async fn derive(
        &self,
        concepts: &[(&str, ConceptType)],
        parent_of: &ParentOf<'_>,
    ) -> Result<DeriveOutcome, LamboError> {
        self.derive_as(&self.agent, concepts, parent_of).await
    }

    /// [`Memory::derive`] on behalf of `agent` (J1).
    ///
    /// The acting agent lands on the interaction this call opens and on every
    /// `Provenance` edge below it, so "who derived this" survives into the
    /// graph rather than being flattened to the handle's own id. Everything
    /// else — validation, canonicalization, the write-behind log, the
    /// single-writer lease and its fencing token — is unchanged and still
    /// process-wide: this parameter names the *writer*, not a second session.
    ///
    /// Identity is whatever the caller passed. Over MCP that is caller-asserted
    /// and unauthenticated (see `lambo_reserve`'s tool doc), which is exactly
    /// the trust level lambo's soft locks already assume.
    pub async fn derive_as(
        &self,
        agent: &AgentId,
        concepts: &[(&str, ConceptType)],
        parent_of: &ParentOf<'_>,
    ) -> Result<DeriveOutcome, LamboError> {
        self.derive_for_ingest_as(agent, None, concepts, parent_of)
            .await
    }

    /// [`Memory::derive`] for a fact whose about-time the caller knows (D).
    ///
    /// This is the historical-corpus entry point: `event_time` — a commit
    /// date, a transcript timestamp — is carried on the interaction this call
    /// opens and inherited by every concept and edge derived under it. Flush
    /// time stays process-stamped exactly as in [`Memory::derive`]; F18's
    /// server-authority rule is about *observed-at* claims, not about-time,
    /// which no store-side clock could know. Canonization's age floors,
    /// coverage bar and session separation then measure the replayed history
    /// on its own timeline; see `crate::canon::event_time`.
    ///
    /// Passing `None` is exactly [`Memory::derive`]: the fallback rule makes
    /// the interaction behave as if D never happened.
    pub async fn derive_for_ingest(
        &self,
        event_time: Timestamp,
        concepts: &[(&str, ConceptType)],
        parent_of: &ParentOf<'_>,
    ) -> Result<DeriveOutcome, LamboError> {
        self.derive_for_ingest_as(&self.agent, Some(event_time), concepts, parent_of)
            .await
    }

    /// [`Memory::derive_for_ingest`] on behalf of `agent` (J1), with an
    /// explicit `Option` so an ingester can mix timestamped turns with live
    /// ones through one seam.
    pub async fn derive_for_ingest_as(
        &self,
        agent: &AgentId,
        event_time: Option<Timestamp>,
        concepts: &[(&str, ConceptType)],
        parent_of: &ParentOf<'_>,
    ) -> Result<DeriveOutcome, LamboError> {
        self.derive_cited_for_ingest_as(agent, event_time, concepts, parent_of, &[])
            .await
    }

    /// [`Memory::derive_as`] with citations (#36 PR 4): each
    /// [`ConceptCitations`] names one of `concepts` by its content and the
    /// existing concepts it depends on (`citing -Dependency-> cited`). Every
    /// reference must resolve to exactly one existing concept of this
    /// session, by full node id, recall's short id, a durable name or its
    /// canonical key; one that does not, or that would cite the
    /// concept itself or close a `Dependency` cycle, refuses the whole call
    /// with [`LamboError::Reference`] and writes nothing. With no citations
    /// this is exactly [`Memory::derive_as`].
    pub async fn derive_cited_as(
        &self,
        agent: &AgentId,
        concepts: &[(&str, ConceptType)],
        parent_of: &ParentOf<'_>,
        citations: &[ConceptCitations],
    ) -> Result<DeriveOutcome, LamboError> {
        self.derive_cited_for_ingest_as(agent, None, concepts, parent_of, citations)
            .await
    }

    /// [`Memory::derive_cited_as`] with an optional about-time, as
    /// [`Memory::derive_for_ingest_as`].
    pub async fn derive_cited_for_ingest_as(
        &self,
        agent: &AgentId,
        event_time: Option<Timestamp>,
        concepts: &[(&str, ConceptType)],
        parent_of: &ParentOf<'_>,
        citations: &[ConceptCitations],
    ) -> Result<DeriveOutcome, LamboError> {
        // #129: the full repo_scope check, once, on the call path.
        crate::graph::resource::validate_repo_scope(parent_of.repo_scope())?;
        // Held across every await below, so a concurrent `close()` either
        // waits for this whole derive or refuses it (T81-1).
        let _writing = self.begin_write().await?;
        // Everything the input can be refused for is asked before the
        // interaction opens, as on the asynchronous path, so a refusal leaves
        // nothing behind. The write runs the same checks again, and the
        // commit re-resolves the citations under the write lock. The size
        // limits are hybrid's own; the canonical strategy has none here.
        if self.config.match_strategy == MatchStrategy::Hybrid {
            hybrid::validate_limits(concepts, parent_of, self.config.semantic_match_threshold)?;
        }
        let pinned = self.derive_prepass(concepts, parent_of, citations)?;
        let prompt = hybrid::derive_prompt(concepts.iter().map(|(content, _)| *content));
        let interaction = self.begin_interaction_full(agent, Some(prompt), event_time)?;

        let outcome = match self.config.match_strategy {
            MatchStrategy::Hybrid => {
                hybrid::derive_with(
                    self.graph.clone(),
                    self.derive_vector_candidates(),
                    self.embedder.as_ref(),
                    &self.embedding,
                    interaction,
                    agent,
                    concepts,
                    parent_of,
                    self.config.max_cooccurrence_per_derive,
                    self.config.semantic_match_threshold,
                    // A text derive supplies no vector (#22).
                    None,
                    &pinned,
                    // The synchronous path has no durable intent to consume —
                    // the caller holds the outcome directly (J3).
                    None,
                )
                .await?
            }
            MatchStrategy::Canonical => {
                // Short critical section; the guard dies with this block, well
                // before the mirroring below. No `.await` inside it (§6.4).
                let mut g = self.graph.write();
                g.ensure_replay_writable()?;
                derive_cited(
                    &mut g,
                    interaction,
                    agent,
                    concepts,
                    parent_of,
                    self.config.max_cooccurrence_per_derive,
                    &pinned,
                )?
            }
        };

        let mut touched = outcome.created.clone();
        touched.extend(outcome.matched.iter().copied());
        self.mirror_concepts(&touched);
        self.daemon.wake();
        Ok(outcome)
    }

    /// Record an agent action (spec §7): a `Resource` concept plus `Causal` /
    /// `Dependency` edges, on a fresh interaction.
    ///
    /// Synchronous — unlike `derive` there is no hybrid twin and no I/O.
    pub fn record_action(&self, action: &Action<'_>) -> Result<ActionOutcome, LamboError> {
        self.record_action_as(&self.agent, action)
    }

    /// [`Memory::record_action`] on behalf of `agent` (J1). See
    /// [`Memory::derive_as`] for what the per-call id does and does not change.
    ///
    /// The action's own `event_time` (D) — when it carries one — stamps the
    /// interaction opened for this call, and through it every edge the call
    /// creates. Flush time is still process-stamped here, never caller-set.
    pub fn record_action_as(
        &self,
        agent: &AgentId,
        action: &Action<'_>,
    ) -> Result<ActionOutcome, LamboError> {
        self.record_action_sync(agent, action, &[])
    }

    /// [`Memory::record_action_as`] with `against` (#19(b)), synchronous:
    /// resolved before the interaction opens, re-resolved under the write
    /// lock in the write's transaction.
    fn record_action_sync(
        &self,
        agent: &AgentId,
        action: &Action<'_>,
        against: &[String],
    ) -> Result<ActionOutcome, LamboError> {
        crate::graph::resource::validate_repo_scope(action.repo_scope)?;
        let _writing = self.begin_write_sync()?;
        // Refused before the interaction opens, so a bad action or reference
        // leaves nothing behind. The record plans it again under the write
        // lock.
        let against = {
            let g = self.graph.read();
            crate::graph::action::validate(&g, action)?;
            if against.is_empty() {
                Vec::new()
            } else {
                crate::graph::action::validate_against(&g, action, against)?
            }
        };
        let interaction =
            self.begin_interaction_full(agent, Some(action.action.to_string()), action.event_time)?;
        let outcome = {
            let mut g = self.graph.write();
            g.ensure_replay_writable()?;
            if against.is_empty() {
                graph_record_action(&mut g, interaction, agent, action)?
            } else {
                crate::graph::action::record_action_against(
                    &mut g,
                    interaction,
                    agent,
                    action,
                    &crate::graph::action::ActionEmbeddings::new(),
                    &[],
                    &against,
                    None,
                )?
            }
        };

        // The action node may be pre-existing (already indexed) — mirroring it
        // anyway is idempotent and covers the case where it is not.
        let mut touched = outcome.created.clone();
        touched.push(outcome.action_node);
        self.mirror_concepts(&touched);
        self.daemon.wake();
        Ok(outcome)
    }

    /// [`Memory::record_action`] with an embedder hop, so the concepts it
    /// creates are findable by semantic recall and not only by keyword.
    ///
    /// **Async because embedding is I/O**, which is precisely why
    /// [`Memory::record_action`] never did it: that entry point is
    /// synchronous, and a sync signature has nowhere to put a model call. The
    /// cost of the omission was measured on the dogfood session 2026-09-01 —
    /// 555 of 946 concepts with no vector, every one of them from an action —
    /// so the sync path is now the deliberate keyword-only choice rather than
    /// the default one. Callers holding a runtime should prefer this.
    ///
    /// Under [`MatchStrategy::Canonical`] this is exactly
    /// [`Memory::record_action_as`]: that strategy has no vector leg, and
    /// embedding here would stamp a contract on a session that asked for none.
    /// Under `Hybrid` on a store without `VECTOR_SEARCH` nothing is embedded
    /// either, the same degrade hybrid `derive` makes.
    ///
    /// An embedder failure fails the call with **nothing written** (J3-R3-1's
    /// rule, see [`crate::graph::action::embed_action_contents`]).
    pub async fn record_action_embedded_as(
        &self,
        agent: &AgentId,
        action: &Action<'_>,
    ) -> Result<ActionOutcome, LamboError> {
        self.record_action_against_embedded_as(agent, action, &[])
            .await
    }

    /// [`Memory::record_action_embedded_as`] with the concepts the action
    /// contradicts (#19(b)); see [`Memory::record_action_against_async_as`]
    /// for what `against` takes. With none it is exactly
    /// `record_action_embedded_as`.
    pub async fn record_action_against_embedded_as(
        &self,
        agent: &AgentId,
        action: &Action<'_>,
        against: &[String],
    ) -> Result<ActionOutcome, LamboError> {
        crate::graph::resource::validate_repo_scope(action.repo_scope)?;
        if self.config.match_strategy == MatchStrategy::Canonical {
            return self.record_action_sync(agent, action, against);
        }
        // Held across the embed await below, so a concurrent `close()` either
        // waits for this whole call or refuses it (T81-1), matching `derive`.
        let _writing = self.begin_write().await?;
        // What each `depends_on` entry names now, including missing text; the
        // apply below, after the embed await, refuses one that has changed.
        let pins = crate::graph::action::validate_pinned(&self.graph.read(), action)?;
        // #19(b): the contradictions, pinned the same way.
        let against = crate::graph::action::validate_against(&self.graph.read(), action, against)?;
        // Off-lock: real model calls. Skipped when the store cannot search
        // vectors, as hybrid `derive` skips them: the write is keyword-only.
        let embeddings = if self.vector_candidates().available() {
            crate::graph::action::embed_action_contents(self.embedder.as_ref(), action).await?
        } else {
            crate::graph::action::ActionEmbeddings::new()
        };
        let interaction =
            self.begin_interaction_full(agent, Some(action.action.to_string()), action.event_time)?;
        let outcome = {
            let mut g = self.graph.write();
            g.ensure_replay_writable()?;
            // #19(b) review L3: stamped by the record, after the recheck.
            crate::graph::action::record_action_against(
                &mut g,
                interaction,
                agent,
                action,
                &embeddings,
                &pins,
                &against,
                (!embeddings.is_empty()).then(|| self.embedding.clone()),
            )?
        };
        let mut touched = outcome.created.clone();
        touched.push(outcome.action_node);
        self.mirror_concepts(&touched);
        self.daemon.wake();
        Ok(outcome)
    }

    /// The J3 write pipeline and its receipt store.
    ///
    /// The MCP server needs it for the two delivery surfaces the pipeline
    /// deliberately does not own — the piggyback on the next tool response and
    /// the fetch-by-id tool — and `lambo_stats` needs its counters.
    pub fn pipeline(&self) -> &Arc<WritePipeline> {
        &self.pipeline
    }

    /// [`Memory::derive_as`] **acknowledged before the embedder** (J3).
    ///
    /// What stays synchronous, and why each part does:
    ///
    /// * The **writers gate**, so a concurrent `close()` cannot slip between
    ///   the checks below and the enqueue.
    /// * The **validation pre-pass**, so the errors a caller can actually fix
    ///   still arrive at call time rather than on a receipt. It is **the
    ///   pre-pass the session's `match_strategy` actually uses**, and the two
    ///   are not the same set of rules:
    ///   * `Hybrid` (the default — see `config.rs`): `hybrid::validate_limits`
    ///     then `hybrid::validate_graph_inputs` and
    ///     `hybrid::validate_embed_budget`, which is deliberately the
    ///     **smaller** set. It omits the repeated-`Observation` and
    ///     single-`Hierarchical`-parent rejections, because hybrid's own write
    ///     path does not enforce them and validation that disagrees with the
    ///     write is worse than none (defect 3 in §J3 Status).
    ///   * `Canonical`: `hybrid::validate_limits` then
    ///     [`crate::graph::derive::validate`], the read-only half of the
    ///     synchronous path — the same checks against the same graph in the
    ///     same order.
    ///
    ///   Under `Hybrid`, then, five error classes move from call time to the
    ///   receipt, and all five need the embedder or the store: embedder
    ///   failure, an embedder dim/contract mismatch,
    ///   [`crate::graph::hybrid::HYBRID_IO_TIMEOUT`] expiry,
    ///   `MAX_HYBRID_REPLANS` exhaustion, and store errors from the vector
    ///   candidate check. Nothing a *caller* could act on moved, and no rule
    ///   was removed from the write path: `validate_graph_inputs` still runs
    ///   inside `derive_planned`'s phase 1. Under `Canonical` nothing moves.
    ///   (The bullet this replaces claimed "the same checks, run against the
    ///   same graph, in the same order" for every strategy, three lines above
    ///   the comment correcting it — J3-R1-4.)
    /// * The **interaction**, which pins this write's place in the `Temporal`
    ///   chain at submission time. That is why the chain cannot be corrupted by
    ///   an out-of-order drain: the drain no longer decides the order. Scoped to
    ///   *sequential* calls from one agent — for two this agent has in flight at
    ///   once, this line and the queue's own enqueue are separate critical
    ///   sections and can disagree (J3-R1-10, and see `writeq`'s §Ordering).
    ///
    /// What moves off the call path is the embedder wait — 22 to 27 ms of a
    /// warm 27 ms `derive` — not the 0.4 ms round trip, which is not worth
    /// removing.
    ///
    /// D's optional **event time** rides the same seam as on
    /// [`Memory::record_action_async_as`]: the interaction is opened
    /// synchronously at submit (before the job is queued), so the parameter is
    /// stamped straight into that interaction via `begin_interaction_full` and
    /// every edge the queued derive later creates inherits it. `None` is a live
    /// fact (fallback rule: about-time = created-at).
    ///
    /// Returns the receipt. **A refused admission is not an `Err`**: the
    /// receipt carries [`crate::writeq::ReceiptAnswer::Dropped`] and the drop
    /// is counted in `lambo_stats`. An `Err` here means the call was rejected
    /// before a receipt existed — a closed or fenced session, or input the
    /// pre-pass refused.
    pub async fn derive_async_as(
        &self,
        agent: &AgentId,
        concepts: &[(&str, ConceptType)],
        parent_of: &ParentOf<'_>,
        event_time: Option<Timestamp>,
    ) -> Result<Submitted, LamboError> {
        self.derive_cited_async_scoped(
            agent,
            concepts,
            parent_of,
            &[],
            event_time,
            &NoForeignScopes,
            None,
        )
        .await
    }

    /// [`Memory::derive_async_as`] with citations (#36 PR 4); see
    /// [`Memory::derive_cited_as`] for what they are.
    ///
    /// The citations join the call-path pre-pass: every reference is
    /// resolved against this session's graph before the ack, and a refusal
    /// is an `Err` here, before a receipt exists. What each one resolved to
    /// is pinned on the job (and its durable intent); the background commit
    /// re-resolves under the write lock and fails the receipt with
    /// [`crate::types::ReferenceRefusalKind::Changed`] if the answer
    /// differs, so the pre-pass and the background write never disagree
    /// silently.
    pub async fn derive_cited_async_as(
        &self,
        agent: &AgentId,
        concepts: &[(&str, ConceptType)],
        parent_of: &ParentOf<'_>,
        citations: &[ConceptCitations],
        event_time: Option<Timestamp>,
    ) -> Result<Submitted, LamboError> {
        self.derive_cited_async_scoped(
            agent,
            concepts,
            parent_of,
            citations,
            event_time,
            &NoForeignScopes,
            None,
        )
        .await
    }

    /// [`Memory::derive_cited_async_as`], with the other sessions the caller
    /// reads (`foreign`) consulted for a reference this session does not
    /// hold, so it is refused as foreign ("is in scope 'general'") instead of
    /// missing. Each scope is read only after this session's lock is
    /// released (one session's lock at a time, none across an await).
    ///
    /// `deliver_to` (#33 PR 4) names the session whose server delivers the
    /// receipt when it is not this one: a layered session's write scoped to
    /// this layer. `None` for this session's own writes.
    // One parameter per input of the write; a struct would only rename them.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn derive_cited_async_scoped(
        &self,
        agent: &AgentId,
        concepts: &[(&str, ConceptType)],
        parent_of: &ParentOf<'_>,
        citations: &[ConceptCitations],
        event_time: Option<Timestamp>,
        foreign: &dyn ForeignScopes,
        deliver_to: Option<&SessionId>,
    ) -> Result<Submitted, LamboError> {
        // #129: the full repo_scope check, once, on the call path.
        crate::graph::resource::validate_repo_scope(parent_of.repo_scope())?;
        let _writing = self.begin_write().await?;
        // The pre-pass, on the call path. The background path re-runs its own
        // planning validation; this one exists so the common errors do not have
        // to be collected from a receipt.
        //
        hybrid::validate_limits(concepts, parent_of, self.config.semantic_match_threshold)?;
        // This session's guard is gone when the pre-pass returns: only now
        // may another session's be read for the foreign-scope label.
        let pinned = self
            .derive_prepass(concepts, parent_of, citations)
            .map_err(|e| attribute_foreign(e, foreign))?;
        let prompt = hybrid::derive_prompt(concepts.iter().map(|(content, _)| *content));
        let interaction = self.begin_interaction_full(agent, Some(prompt), event_time)?;
        Ok(self
            .pipeline
            .submit_derive(
                agent.clone(),
                interaction,
                concepts
                    .iter()
                    .map(|(c, t)| ((*c).to_string(), *t))
                    .collect(),
                parent_of
                    .pairs()
                    .iter()
                    .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
                    .collect(),
                pinned,
                parent_of.repo_scope().map(str::to_string),
                deliver_to.cloned(),
            )
            .await)
    }

    /// A text derive's checks against the graph, on the call path of both
    /// entry points and before either opens its interaction: the strategy's
    /// own pre-pass, then the citations and names over the same dry run.
    /// Returns what each citation resolved to. Takes the graph's read lock
    /// for itself and writes nothing.
    ///
    /// **The pre-pass must be the one the strategy actually uses.** Hybrid's
    /// and the canonical path's are different sets of rules — hybrid omits
    /// the repeated-`Observation` and single-`Hierarchical`-parent
    /// rejections — so running the wrong one here would refuse writes the
    /// write itself would have accepted, and validation that disagrees with
    /// the write is worse than none.
    fn derive_prepass(
        &self,
        concepts: &[(&str, ConceptType)],
        parent_of: &ParentOf<'_>,
        citations: &[ConceptCitations],
    ) -> Result<PinnedCitations, LamboError> {
        let g = self.graph.read();
        let plan = match self.config.match_strategy {
            MatchStrategy::Hybrid => {
                // The call's dry run, on every call (#375): each declared
                // concept and `parent_of` end resolved once, for this
                // pre-pass, the embed budget and the citations.
                let plan = hybrid::validate_graph_inputs_scoped(&g, parent_of, concepts)?;
                // The embed budget too: an over-budget call is refused here,
                // not after the ack as a timeout at apply.
                hybrid::validate_embed_budget_planned(
                    &plan,
                    concepts,
                    self.vector_candidates().available(),
                )?;
                // #74: and the embedding-context limits, so an over-long call
                // is a refusal now, not a failed receipt.
                hybrid::validate_embed_context(concepts, parent_of, None, self.derive_embeds())?;
                plan
            }
            MatchStrategy::Canonical => {
                crate::graph::derive::validate_planned(&g, concepts, parent_of)?
            }
        };
        // #36 PR 4: the citations, against the same graph read and the same
        // dry run. The commit re-resolves them (`cite::recheck`).
        cite::validate_planned(&g, concepts, citations, parent_of, &plan)
    }

    /// [`Memory::record_action_as`] acknowledged before the graph write (J3).
    ///
    /// `record_action` has no embedder hop of its own, so what asynchrony buys
    /// here is not latency but **ordering with `derive`**: both tools feed one
    /// per-agent lane, so an agent that records an action and then derives from
    /// it gets them applied in that order. Routing only `derive` through the
    /// queue would have let a later synchronous `record_action` overtake an
    /// earlier queued `derive` on the same agent's chain.
    ///
    /// The interaction — and with it the action's optional D `event_time` — is
    /// pinned at submit time exactly as in [`Memory::record_action_as`].
    ///
    /// See [`Memory::derive_async_as`] for what stays on the call path.
    pub async fn record_action_async_as(
        &self,
        agent: &AgentId,
        action: &Action<'_>,
    ) -> Result<Submitted, LamboError> {
        self.record_action_async_scoped(agent, action, &[], &NoForeignScopes, None)
            .await
    }

    /// [`Memory::record_action_async_as`] with the concepts the action
    /// contradicts (#19(b)): each `against` entry must resolve to exactly one
    /// existing concept of this session, by full node id, recall's short id
    /// or its canonical key, as a derive's citations do
    /// ([`Memory::derive_cited_as`]); one that does not, or that names the
    /// action's own concept, refuses the call before the ack with
    /// [`LamboError::Reference`]. Each is written as `action -Contradicts->
    /// target`, re-resolved under the write lock at apply.
    pub async fn record_action_against_async_as(
        &self,
        agent: &AgentId,
        action: &Action<'_>,
        against: &[String],
    ) -> Result<Submitted, LamboError> {
        self.record_action_async_scoped(agent, action, against, &NoForeignScopes, None)
            .await
    }

    /// [`Memory::record_action_async_as`], consulting `foreign` for a
    /// `depends_on` node id this session does not hold (see
    /// [`Memory::derive_cited_async_scoped`]).
    ///
    /// #36 PR 4: a `depends_on` entry that names a concept by full node id or
    /// recall's short id resolves to it, and is pinned on the job; the
    /// background apply refuses the call if it names something else by then.
    /// A hyphenated node id that names nothing here and no concept by its
    /// text is text, as in 0.5.0, unless `foreign` finds it in another
    /// scope: then it is refused as cross-session rather than minted here.
    ///
    /// #19(b): `against` is resolved after `depends_on`, against the same
    /// session, and a target only `foreign` holds is refused as
    /// cross-session.
    /// #33 PR 4 review L1: a `depends_on` entry that names nothing here but
    /// a concept in a session `foreign` checks by text (for a write scoped
    /// to a layer, the caller's own session) is refused as cross-session
    /// too, as a derive's citation is, rather than minted here: a write
    /// into a shared layer must not copy the caller's own concepts into it.
    /// `deliver_to` is as for [`Memory::derive_cited_async_scoped`].
    pub(crate) async fn record_action_async_scoped(
        &self,
        agent: &AgentId,
        action: &Action<'_>,
        against: &[String],
        foreign: &dyn ForeignScopes,
        deliver_to: Option<&SessionId>,
    ) -> Result<Submitted, LamboError> {
        // #129: the full repo_scope check, once, on the call path.
        crate::graph::resource::validate_repo_scope(action.repo_scope)?;
        let _writing = self.begin_write().await?;
        // The guard is a temporary of this statement only; `foreign` reads
        // another session in the next one, after it is gone.
        let pins = crate::graph::action::validate_pinned(&self.graph.read(), action);
        let pins = pins.map_err(|e| attribute_foreign(e, foreign))?;
        // #19(b): likewise, the guard dies with the statement.
        let against = crate::graph::action::validate_against(&self.graph.read(), action, against);
        let against = against.map_err(|e| attribute_foreign(e, foreign))?;
        // Hyphenated ids that will be taken as new text (the guard is again a
        // temporary of its statement)...
        let unresolved = crate::graph::action::unresolved_ids(&self.graph.read(), action)?;
        // ...are refused when another scope holds them.
        for entry in unresolved {
            if let Some(scope) = foreign.holder_of(entry) {
                return Err(crate::surface::resolve::refusal(
                    crate::types::ReferenceField::ActionDependsOn,
                    Some(action.action),
                    entry,
                    crate::types::ReferenceRefusalKind::ForeignScope { scope },
                ));
            }
        }
        // Entries this session does not hold (again a temporary guard)...
        let missing: Vec<&str> = {
            let g = self.graph.read();
            action
                .depends_on
                .iter()
                .copied()
                .filter(|e| {
                    matches!(
                        crate::surface::resolve::resolve_reference_scoped(&g, e, action.repo_scope),
                        crate::surface::resolve::Resolved::Missing
                    )
                })
                .collect()
        };
        // ...are refused when a session checked by text holds them.
        for entry in missing {
            if let Some(scope) = foreign.text_holder_of(entry) {
                return Err(crate::surface::resolve::refusal(
                    crate::types::ReferenceField::ActionDependsOn,
                    Some(action.action),
                    entry,
                    crate::types::ReferenceRefusalKind::ForeignScope { scope },
                ));
            }
        }
        let interaction =
            self.begin_interaction_full(agent, Some(action.action.to_string()), action.event_time)?;
        Ok(self
            .pipeline
            .submit_action(
                agent.clone(),
                interaction,
                action.action.to_string(),
                action.produces.iter().map(|s| (*s).to_string()).collect(),
                action.modifies.iter().map(|s| (*s).to_string()).collect(),
                action.depends_on.iter().map(|s| (*s).to_string()).collect(),
                pins,
                action.repo_scope.map(str::to_string),
                against,
                deliver_to.cloned(),
            )
            .await)
    }

    /// Context-overflow demotion (spec §7): one new `Observation` concept per
    /// sentence of `chunk`, all sharing `chunk_group_id` for T5.2 sibling
    /// co-retrieval, but for a sentence that is a named concept already.
    /// Returns one concept id per sentence, in sentence order.
    ///
    /// **The ids are not always new and not always distinct** (#386). A
    /// sentence whose key a durable name holds, written in the word order of
    /// the name's target, is that target: nothing is stored for it again,
    /// and its place in the result holds the target's id, the id of a
    /// concept that existed before the call. A chunk that states the ruling
    /// twice gets that id twice. The ruling does not join the chunk's group,
    /// so recall does not bring it along as a sibling of the other sentences;
    /// it gets a `Derives` edge from the call's interaction, which is evidence
    /// for its promotion as the edge of a derive that restates it is. Every
    /// other sentence is a fresh `Observation`, two identical sentences
    /// included.
    ///
    /// **All or nothing** (#386). One write lock and one
    /// [`Graph::transaction`](crate::graph::Graph::transaction) cover the
    /// interaction and every sentence, and every sentence is planned before
    /// the first write. On any error nothing of the call remains: no
    /// sentence, no interaction, no entry in the write-behind log, no change
    /// to the epoch, the temporal chain or the search index.
    ///
    /// The interaction opened here carries **no** `prompt_text`: the chunk is
    /// being demoted precisely because it overflowed the context window. Its
    /// sentences are kept, each as the content of its concept, and the chunk
    /// itself is kept nowhere.
    ///
    /// An empty or whitespace-only chunk is a no-op — not even an interaction
    /// is opened.
    ///
    /// # Errors
    ///
    /// * A typed [`LamboError::Reference`] on
    ///   [`ReferenceField::DemotedSentence`](crate::types::ReferenceField::DemotedSentence)
    ///   when a durable name holds a sentence's key and the sentence is not
    ///   in the word order of the name's target
    ///   ([`ReferenceRefusalKind::NameOrder`](crate::types::ReferenceRefusalKind::NameOrder),
    ///   which names the ruling), or the name's target is gone
    ///   ([`ReferenceRefusalKind::Retired`](crate::types::ReferenceRefusalKind::Retired)).
    ///   Its `reference` is the sentence. Where the refusal's
    ///   [`OwnWords`](crate::types::OwnWords) is not `No`, the ruling's own
    ///   words are the ruling: write them in the sentence's place, on a line
    ///   of their own. Otherwise reword the sentence, or leave it out of the
    ///   chunk and cite the ruling in the write that rests on it. Then send
    ///   the chunk again.
    /// * An invariant error for an empty `chunk_group_id`.
    /// * The errors of every write: a closed handle, a session whose replay
    ///   is not writable.
    pub fn demote(&self, chunk: &str, chunk_group_id: &str) -> Result<Vec<NodeId>, LamboError> {
        let _writing = self.begin_write_sync()?;
        if chunk.trim().is_empty() {
            return Ok(Vec::new());
        }
        let interaction = NodeId::new();
        let created_at = (self.clock)();
        let demoted = {
            // One critical section for the plan, the interaction and every
            // sentence, so no other writer can declare a name in between.
            // No `.await` inside it (§6.4).
            let mut g = self.graph.write();
            g.ensure_replay_writable()?;
            // Reads only: a refusal here has written nothing.
            let pieces = demote::plan(&g, chunk, chunk_group_id)?;
            g.transaction(|g| {
                self.open_interaction(g, interaction, created_at, &self.agent, None, None)?;
                demote::write(g, interaction, &self.agent, pieces, chunk_group_id)
            })?
        };
        // Observations are concepts: the mod.rs contract names `demote`
        // explicitly, and missing it is the classic silent-staleness bug. A
        // restated ruling was re-upserted and is mirrored with them, as
        // `derive` mirrors what it matched.
        self.mirror_concepts(&demoted.written);
        self.daemon.wake();
        Ok(demoted.ids)
    }

    /// Blast-radius report for `target`, optionally removing it (spec §6.1,
    /// §13) — **async** because the durable radius is a store query.
    ///
    /// `target` is a node id, a durable name in any word order, or text. As
    /// text it is asked as a label is (#375): a differently-cased phrase
    /// finds the same concept, an `Entity` or `Resource` in any order of its
    /// words and a `Logic` or `Constraint` only in its own word order. An
    /// exact `content` match is the fallback, which is how a demoted
    /// `Observation`, skipped by canonicalization's match step, is
    /// reachable. A text that could mean two concepts is refused as
    /// ambiguous instead of picking one, because the removal cannot be
    /// undone.
    ///
    /// [`DryRun::Yes`] mutates **nothing**. [`DryRun::No`] removes the node and
    /// every incident edge from the graph and drops it from the inverted index
    /// in the same critical section, so no reader can observe the node gone
    /// from one and present in the other.
    ///
    /// The report is **measured before the removal**, under a read lock that is
    /// released for the durable-radius store query: with a concurrent writer on
    /// another task, `blast_radius` / `incident_edges` describe the graph as of
    /// the measurement, not as of the removal (an edge added in between is
    /// destroyed but uncounted). Report accuracy only — the removal itself is
    /// atomic under one write lock.
    ///
    /// ## The durable-radius query is bounded (R2-5)
    ///
    /// That store call gets `RETRACT_IO_TIMEOUT`, and a timeout **fails the
    /// whole retraction** — nothing is removed, since the await precedes every
    /// mutation. Note the asymmetry with the arm above it, which is deliberate:
    /// a store *error* is an answer, and the commonest one ("no such session
    /// yet") is what a never-flushed session gives, so it degrades to a warning
    /// and an in-RAM-only count. A store that never answers is a different
    /// animal — the report's durable half cannot be honestly filled in, and
    /// `retract` holds the writers gate across this await, so an unbounded wait
    /// here is also an unbounded `close()` (its step 0 waits for exactly this
    /// permit).
    ///
    /// **This includes a dry run** (R3-3). [`DryRun::Yes`] mutates nothing, so
    /// nothing is at stake in *proceeding* — it could have degraded to the
    /// warning path like the error arm does. It does not, for three reasons.
    /// The asymmetry above is a judgement about the **store** ("an error is an
    /// answer, a hang is not"), and what this call was going to do next cannot
    /// change what the store said. A dry run is the *preview* an operator
    /// authorises the real retraction from, so quietly returning a report whose
    /// durable half is missing is least defensible exactly when the backend is
    /// wedged. And the two calls are meant to be read together: an operator who
    /// gets `Ok` from `DryRun::Yes` and, a second later, a timeout error from
    /// `DryRun::No` has been told two different things about one store. So a
    /// dry run against an unresponsive backend **errors**, having (as always)
    /// mutated nothing.
    pub async fn retract(&self, target: &str, dry_run: DryRun) -> Result<ImpactReport, LamboError> {
        // The gate spans the store call below, so a `close()` racing a live
        // retraction waits for it rather than draining past its removal —
        // which would acknowledge a retraction that resurrects on reattach
        // (T81-1). A DryRun::Yes retract takes the gate too: whether it will
        // mutate is known here, but the store call is the same, and holding a
        // shared read permit costs concurrent writers nothing.
        let _writing = self.begin_write().await?;

        // Resolve + measure under ONE read lock; released before the store call.
        let (node, content, canonization_status, blast_radius, incident_edges) = {
            let g = self.graph.read();
            let node = resolve_concept(&g, target)?;
            let concept = match g.node(node) {
                Some(Node::Concept(c)) => c,
                _ => {
                    return Err(LamboError::Store(StoreError::NotFound(format!(
                        "retract: {target:?} did not resolve to a concept"
                    ))))
                }
            };
            (
                node,
                concept.content.clone(),
                concept.canonization_status,
                format::blast_radius(&g, node),
                g.incident_edges(node).len(),
            )
        };

        // Durable radius — no lock held (spec §6.4), and bounded (R2-5).
        let mut warnings = Vec::new();
        let durable = tokio::time::timeout(
            RETRACT_IO_TIMEOUT,
            self.store
                .blast_radius(&self.session, node, Duration::ZERO, Timestamp::now()),
        )
        .await;
        let durable_blast_radius = match durable {
            Ok(Ok(count)) => Some(count),
            Ok(Err(err)) => {
                // Not fatal: the graph is the primary tier and already answered.
                // A never-flushed session legitimately lands here.
                warnings.push(format!(
                    "durable blast radius unavailable ({err}); reporting the in-RAM count only"
                ));
                None
            }
            Err(_elapsed) => {
                // Fatal, unlike the error arm above — see the rustdoc: an error
                // is an answer ("no such session yet"), a hang is not, and this
                // one holds the writers gate open behind it. Fatal for a DRY
                // RUN too (R3-3): a dry run is the preview the real retraction
                // is authorised from, so it must not be the one call that
                // quietly reports less about a wedged store.
                //
                // Nothing has been mutated at this point: every graph write is
                // below, so the retraction is refused whole rather than left
                // half-done.
                return Err(LamboError::Store(StoreError::Backend(format!(
                    "retract: durable blast-radius query timed out after {RETRACT_IO_TIMEOUT:?}; \
                     nothing was removed"
                ))));
            }
        };

        let removed = if dry_run.is_dry() {
            false
        } else {
            // graph -> index, the daemon GC's order. Both guards die here.
            let mut g = self.graph.write();
            g.ensure_replay_writable()?;
            g.remove_node(node)?;
            self.index.write().remove(node);
            drop(g);
            self.daemon.wake();
            true
        };

        Ok(ImpactReport {
            target: node,
            content,
            canonization_status,
            blast_radius,
            durable_blast_radius,
            incident_edges,
            dry_run: dry_run.is_dry(),
            removed,
            warnings,
        })
    }

    /// Acquire or extend a soft lock on `node` for this handle's agent
    /// (spec §11). Cross-agent contention returns [`LamboError::SoftLock`].
    ///
    /// # Not durable (pinned upstream contract S5)
    ///
    /// Reservations live in RAM only: like synonyms they have no `Mutation`
    /// kind, so no flush — [`Memory::close`]'s final one included — persists
    /// them and no reattach restores them. A restart releases every soft lock
    /// in the session; a caller that reattaches must re-`reserve` anything it
    /// still holds, and must not read "no reservation" after a restart as
    /// "nobody else was working on this".
    pub fn reserve(&self, node: NodeId, ttl: Duration) -> Result<Reservation, LamboError> {
        self.reserve_as(&self.agent, node, ttl)
    }

    /// [`Memory::reserve`] on behalf of `agent` (J1) — the call that makes soft
    /// locks work for more than one client of one process.
    ///
    /// Contention is now genuine: two distinct ids reserving one node produce a
    /// [`LamboError::SoftLock`] for the second, and [`Memory::release_as`]
    /// refuses an id that does not hold the lock. Two callers passing the *same*
    /// id share one lock and can release each other's — cooperative by design,
    /// and the MCP layer says so in the tool description. Nothing here
    /// authenticates `agent`; a soft lock never did.
    pub fn reserve_as(
        &self,
        agent: &AgentId,
        node: NodeId,
        ttl: Duration,
    ) -> Result<Reservation, LamboError> {
        let _writing = self.begin_write_sync()?;
        let mut g = self.graph.write();
        g.ensure_replay_writable()?;
        graph_reserve(&mut g, node, agent, ttl, Timestamp::now())
    }

    /// Release this agent's soft lock on `node` — the pair of
    /// [`Memory::reserve`]. A non-owner gets [`LamboError::SoftLock`].
    pub fn release(&self, node: NodeId) -> Result<(), LamboError> {
        self.release_as(&self.agent, node)
    }

    /// [`Memory::release`] on behalf of `agent` (J1). A caller that does not
    /// hold the lock under this id gets [`LamboError::SoftLock`] and the lock
    /// stands — which is what stops one client dropping another's lock.
    ///
    /// The gate comes first, so a fenced handle fails here with a
    /// [`LamboError::Conflict`] — a *different* variant, deliberately, because
    /// its message is operator-only and `mcp::server` must be able to tell the
    /// two apart without reading either (J1-R2-2).
    pub fn release_as(&self, agent: &AgentId, node: NodeId) -> Result<(), LamboError> {
        let _writing = self.begin_write_sync()?;
        let mut g = self.graph.write();
        g.ensure_replay_writable()?;
        graph_release(&mut g, node, agent)
    }

    /// Open a fresh interaction at the tail of the temporal chain.
    ///
    /// `created_at` is stamped **here**, from the process clock — never from a
    /// caller (P6 review F18: every concept and edge below this interaction
    /// inherits the timestamp, and backdating by 61s would neuter the
    /// `canonization_edge_min_age` inflation guard). `self.clock` *is* that
    /// process clock: [`Timestamp::now`] everywhere except `lambo demo`, which pins
    /// it at construction (see [`MemoryBuilder::clock`](super::MemoryBuilder::clock)).
    ///
    /// Reading the chain tail and inserting happen under one write lock, so two
    /// concurrent writers cannot both claim the same predecessor.
    ///
    /// The one interaction-opening seam, with D's optional **event time**.
    /// `demote` alone does not come through it: it opens its interaction
    /// inside its own transaction (`open_interaction`), stamped the same way.
    ///
    /// F18's rule guards flush time only: `created_at` remains process-stamped
    /// no matter what arrives here. `event_time` is a different concept — the
    /// instant the fact is *about* (a commit date, transcript timestamp), not
    /// an observation claim about the present — and it is stored verbatim as
    /// [`Interaction::event_time`] (`None` = live fact, fallback rule). Every
    /// edge the write creates inherits this interaction's about-time at
    /// creation, so one parameter stamps the whole turn.
    pub(super) fn begin_interaction_full(
        &self,
        agent: &AgentId,
        prompt: Option<String>,
        event_time: Option<Timestamp>,
    ) -> Result<NodeId, LamboError> {
        let id = NodeId::new();
        let created_at = (self.clock)();
        let mut g = self.graph.write();
        g.ensure_replay_writable()?;
        self.open_interaction(&mut g, id, created_at, agent, prompt, event_time)?;
        Ok(id)
    }

    /// Append interaction `id` to the chain of a graph the caller holds for
    /// writing: the body of [`Self::begin_interaction_full`], for a writer
    /// that opens its interaction inside its own transaction (`demote`).
    fn open_interaction(
        &self,
        g: &mut crate::graph::Graph,
        id: NodeId,
        created_at: Timestamp,
        agent: &AgentId,
        prompt: Option<String>,
        event_time: Option<Timestamp>,
    ) -> Result<(), LamboError> {
        let previous_id = g.temporal_chain().last().copied();
        g.insert_interaction(Interaction {
            id,
            session_id: self.session.clone(),
            agent_id: agent.clone(),
            prompt_text: prompt,
            previous_id,
            created_at,
            event_time: event_time.map(Into::into),
        })
    }

    /// Mirror concept writes into the inverted index (the `src/graph/mod.rs`
    /// contract).
    ///
    /// The body lives in [`crate::writeq::mirror_concepts`] — where the lock
    /// order that makes it safe is documented — because J3's background workers
    /// hold `Arc` clones of the graph and index rather than a `Memory`, and two
    /// copies of a lock-order rule is two chances to get it wrong.
    pub(super) fn mirror_concepts(&self, ids: &[NodeId]) {
        crate::writeq::mirror_concepts(&self.graph, &self.index, ids);
    }
}

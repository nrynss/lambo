//! Unit tests for `Memory`, grouped by subject.

use super::leases::ACTIVE_SESSIONS;
use super::writes::RETRACT_IO_TIMEOUT;
use super::*;
use crate::embed::FixtureEmbedder;
use crate::graph::action::Action;
use crate::graph::derive::ParentOf;
use crate::store::flush::FLUSH_ATTEMPT_TIMEOUT;
use crate::store::lease::{LeaseOutcome, LEASE_TTL};
use crate::store::Capabilities;
use crate::store::MemoryStore;
use crate::test_util::capture_logs;
// Only the fixtures-gated replay test builds an `Interaction` by hand.
use crate::time::Timestamp;
#[cfg(feature = "fixtures")]
use crate::types::Interaction;
use crate::types::{
    tie_break_by_key, CanonizationEvent, GraphSnapshot, InteractionSpan, Mutation, MutationBatch,
    Scored, StoreError,
};
use crate::types::{
    CanonizationStatus, ConceptType, LamboError, MatchStrategy, NodeId, RecallQuery,
};
use async_trait::async_trait;
use std::collections::HashSet;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

mod access;
mod action_order;
mod against;
mod ambiguous_label;
mod attach;
mod calibration;
mod citations;
mod context_limit;
mod contradiction;
mod demote;
mod image;
#[cfg(feature = "store-sqlite")]
mod issue221_fusion;
mod layered;
mod leases;
#[cfg(all(feature = "embed-eg2", feature = "store-sqlite"))]
mod live_eg2_cold;
mod outer_marks;
mod query_cache;
mod reads;
mod recall_by;
mod redundancy;
mod replay;
mod repo_scope;
mod shutdown;
mod stale_dependency;
mod statement_order;
mod supersession;
mod suspected;
mod token_edges;
mod top_legs;
mod writes;

fn contract(kind: &str, dim: usize) -> EmbeddingContract {
    EmbeddingContract {
        kind: kind.into(),
        model: None,
        dim,
    }
}

async fn memory_on(store: Arc<dyn GraphStore>, session: &str) -> Memory {
    Memory::builder()
        .session(session)
        .agent("agent-a")
        // A long flush interval keeps the background loop out of every
        // assertion: `close()` is what must make the tail durable.
        .flush_interval(Duration::from_secs(3_600))
        .store(store)
        .embedder(Arc::new(FixtureEmbedder::new()) as Arc<dyn Embedder>)
        .embedding_contract(contract("fixture", 1024))
        .build()
        .await
        .expect("build")
}

/// `GraphStore` that fails the first `fail_next` flushes (or every flush,
/// with `fail_next = usize::MAX`), so a batch is RETAINED inside the flush
/// task's pending buffer. Records every batch length it was handed.
struct FlakyStore {
    inner: Arc<dyn GraphStore>,
    fail_remaining: AtomicUsize,
    /// Flushes still to refuse with a constraint violation, before any
    /// `fail_remaining` count: the flush loop dead-letters each (#345).
    dead_letter_remaining: AtomicUsize,
    rejected_content: Option<&'static str>,
    /// Every batch it was handed, whole: the ordering assertions need the
    /// mutation **sequence**, not just the lengths.
    batches: PlMutex<Vec<MutationBatch>>,
    /// `write_flush_stats` panics instead of returning (#301).
    stats_panics: bool,
}

impl FlakyStore {
    fn new(inner: Arc<dyn GraphStore>, fail_next: usize) -> Self {
        Self {
            inner,
            fail_remaining: AtomicUsize::new(fail_next),
            dead_letter_remaining: AtomicUsize::new(0),
            rejected_content: None,
            batches: PlMutex::new(Vec::new()),
            stats_panics: false,
        }
    }

    /// Refuse the first `n` flushes with a constraint violation, which the
    /// flush loop dead-letters: the whole batch is dropped and the session
    /// goes on (#345).
    fn with_dead_letters(self, n: usize) -> Self {
        self.dead_letter_remaining.store(n, Ordering::SeqCst);
        self
    }

    fn with_rejected_content(mut self, content: &'static str) -> Self {
        self.rejected_content = Some(content);
        self
    }

    /// Fail the next `n` flushes with a backend error, from now on.
    fn fail_next(&self, n: usize) {
        self.fail_remaining.store(n, Ordering::SeqCst);
    }

    /// Make every `write_flush_stats` call panic (#301).
    fn with_panicking_stats(mut self) -> Self {
        self.stats_panics = true;
        self
    }

    fn batches(&self) -> Vec<MutationBatch> {
        self.batches.lock().clone()
    }

    fn batch_lens(&self) -> Vec<usize> {
        self.batches.lock().iter().map(|b| b.len()).collect()
    }
}

#[async_trait]
impl GraphStore for FlakyStore {
    async fn init_schema(&self) -> Result<(), StoreError> {
        self.inner.init_schema().await
    }
    fn capabilities(&self) -> Capabilities {
        self.inner.capabilities()
    }
    async fn flush(&self, batch: &MutationBatch, token: Option<u64>) -> Result<(), StoreError> {
        self.batches.lock().push(batch.clone());
        if let Some(content) = self.rejected_content
            && batch.mutations.iter().any(|mutation| {
                matches!(
                    mutation,
                    Mutation::UpsertNode { node: crate::types::Node::Concept(concept) }
                        if concept.content == content
                )
            })
        {
            return Err(StoreError::Constraint("23514".into()));
        }
        let dead_letter = self
            .dead_letter_remaining
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                (n > 0).then(|| n - 1)
            })
            .is_ok();
        if dead_letter {
            return Err(StoreError::Constraint("23505".into()));
        }
        let should_fail = self
            .fail_remaining
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                (n > 0).then(|| n - 1)
            })
            .is_ok();
        if should_fail {
            Err(StoreError::Backend("simulated outage".into()))
        } else {
            self.inner.flush(batch, token).await
        }
    }
    async fn load_session(&self, session: &SessionId) -> Result<GraphSnapshot, StoreError> {
        self.inner.load_session(session).await
    }
    async fn keyword_candidates(
        &self,
        session: &SessionId,
        tokens: &[String],
        limit: usize,
    ) -> Result<Vec<Scored<NodeId>>, StoreError> {
        self.inner.keyword_candidates(session, tokens, limit).await
    }
    async fn vector_candidates(
        &self,
        session: &SessionId,
        embedding: &[f32],
        limit: usize,
    ) -> Result<Vec<Scored<NodeId>>, StoreError> {
        self.inner
            .vector_candidates(session, embedding, limit)
            .await
    }
    async fn vector_candidates_checked(
        &self,
        session: &SessionId,
        embedding: &[f32],
        expected_contract: &EmbeddingContract,
        limit: usize,
    ) -> Result<Vec<Scored<NodeId>>, StoreError> {
        self.inner
            .vector_candidates_checked(session, embedding, expected_contract, limit)
            .await
    }
    async fn blast_radius(
        &self,
        session: &SessionId,
        node: NodeId,
        min_edge_age: Duration,
        now: Timestamp,
    ) -> Result<u64, StoreError> {
        self.inner
            .blast_radius(session, node, min_edge_age, now)
            .await
    }
    async fn interaction_span(
        &self,
        session: &SessionId,
        node: NodeId,
        min_age: Duration,
        now: Timestamp,
    ) -> Result<InteractionSpan, StoreError> {
        self.inner
            .interaction_span(session, node, min_age, now)
            .await
    }
    async fn interaction_span_with_window(
        &self,
        session: &SessionId,
        node: NodeId,
        min_age: Duration,
        now: Timestamp,
        window: Duration,
    ) -> Result<InteractionSpan, StoreError> {
        self.inner
            .interaction_span_with_window(session, node, min_age, now, window)
            .await
    }
    async fn record_canonization(
        &self,
        event: &CanonizationEvent,
        token: Option<u64>,
    ) -> Result<(), StoreError> {
        self.inner.record_canonization(event, token).await
    }

    async fn write_flush_stats(
        &self,
        _session: &SessionId,
        _stats: &crate::store::SessionFlushStats,
    ) -> Result<(), StoreError> {
        if self.stats_panics {
            panic!("simulated write_flush_stats panic (FlakyStore)");
        }
        Ok(())
    }
}

/// How a store charges for a flush.
#[derive(Clone, Copy, Debug, PartialEq)]
enum CostModel {
    /// What both SQL adapters did before they planned batches into
    /// statements: one statement, and so one network round-trip, per mutation
    /// in the batch.
    PerMutation,
    /// What they do now: one statement per planned [`FlushStep`].
    PerPlannedStatement,
}

/// A store that charges network latency for a flush, so a test can ask
/// whether a tail drains inside `close()`'s window.
///
/// The `+ 2` on every count is `BEGIN` and `COMMIT`, which both adapters pay
/// once per flush regardless of the batch.
struct RoundTripStore {
    inner: Arc<dyn GraphStore>,
    model: CostModel,
    /// Per-statement round-trip. The live cluster (CockroachDB serverless,
    /// GCP asia-south1) measured 10–30 ms.
    rtt: Duration,
    round_trips: AtomicUsize,
    released: AtomicUsize,
}

impl RoundTripStore {
    fn new(inner: Arc<dyn GraphStore>, model: CostModel, rtt: Duration) -> Self {
        Self {
            inner,
            model,
            rtt,
            round_trips: AtomicUsize::new(0),
            released: AtomicUsize::new(0),
        }
    }

    fn round_trips(&self) -> usize {
        self.round_trips.load(Ordering::SeqCst)
    }

    fn releases(&self) -> usize {
        self.released.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl GraphStore for RoundTripStore {
    async fn flush(&self, batch: &MutationBatch, token: Option<u64>) -> Result<(), StoreError> {
        let statements = match self.model {
            CostModel::PerMutation => batch.mutations.len(),
            CostModel::PerPlannedStatement => crate::store::batch::planned_statements(
                &batch.mutations,
                crate::store::batch::BulkLimits {
                    interactions: 1,
                    concepts: 256,
                    edges: 512,
                    accesses: 256,
                },
            ),
        } + 2;
        self.round_trips.fetch_add(statements, Ordering::SeqCst);
        tokio::time::sleep(self.rtt * u32::try_from(statements).unwrap()).await;
        self.inner.flush(batch, token).await
    }
    async fn release_lease(
        &self,
        session: &SessionId,
        holder: &LeaseHolder,
    ) -> Result<(), StoreError> {
        self.released.fetch_add(1, Ordering::SeqCst);
        self.inner.release_lease(session, holder).await
    }
    async fn init_schema(&self) -> Result<(), StoreError> {
        self.inner.init_schema().await
    }
    fn capabilities(&self) -> Capabilities {
        self.inner.capabilities()
    }
    async fn load_session(&self, session: &SessionId) -> Result<GraphSnapshot, StoreError> {
        self.inner.load_session(session).await
    }
    async fn keyword_candidates(
        &self,
        session: &SessionId,
        tokens: &[String],
        limit: usize,
    ) -> Result<Vec<Scored<NodeId>>, StoreError> {
        self.inner.keyword_candidates(session, tokens, limit).await
    }
    async fn vector_candidates(
        &self,
        session: &SessionId,
        embedding: &[f32],
        limit: usize,
    ) -> Result<Vec<Scored<NodeId>>, StoreError> {
        self.inner
            .vector_candidates(session, embedding, limit)
            .await
    }
    async fn vector_candidates_checked(
        &self,
        session: &SessionId,
        embedding: &[f32],
        expected_contract: &EmbeddingContract,
        limit: usize,
    ) -> Result<Vec<Scored<NodeId>>, StoreError> {
        self.inner
            .vector_candidates_checked(session, embedding, expected_contract, limit)
            .await
    }
    async fn blast_radius(
        &self,
        session: &SessionId,
        node: NodeId,
        min_edge_age: Duration,
        now: Timestamp,
    ) -> Result<u64, StoreError> {
        self.inner
            .blast_radius(session, node, min_edge_age, now)
            .await
    }
    async fn interaction_span(
        &self,
        session: &SessionId,
        node: NodeId,
        min_age: Duration,
        now: Timestamp,
    ) -> Result<InteractionSpan, StoreError> {
        self.inner
            .interaction_span(session, node, min_age, now)
            .await
    }
    async fn interaction_span_with_window(
        &self,
        session: &SessionId,
        node: NodeId,
        min_age: Duration,
        now: Timestamp,
        window: Duration,
    ) -> Result<InteractionSpan, StoreError> {
        self.inner
            .interaction_span_with_window(session, node, min_age, now, window)
            .await
    }
    async fn record_canonization(
        &self,
        event: &CanonizationEvent,
        token: Option<u64>,
    ) -> Result<(), StoreError> {
        self.inner.record_canonization(event, token).await
    }
}

/// Four `record_action` calls at the 64-target fan-out cap — the live repro's
/// burst — left un-flushed in the log.
async fn at_cap_burst(mem: &Memory) {
    for call in 0..4 {
        let produces: Vec<String> = (0..32).map(|n| format!("artifact {call}-{n}")).collect();
        let depends_on: Vec<String> = (0..32).map(|n| format!("dependency {call}-{n}")).collect();
        let produces_refs: Vec<&str> = produces.iter().map(String::as_str).collect();
        let depends_refs: Vec<&str> = depends_on.iter().map(String::as_str).collect();
        mem.record_action(&Action {
            repo_scope: None,
            event_time: None,
            action: &format!("burst action {call}"),
            produces: &produces_refs,
            modifies: &[],
            depends_on: &depends_refs,
        })
        .expect("at-cap record_action");
    }
}

/// Which store call [`ParkingStore`] suspends (once) until released.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ParkPoint {
    /// `retract`'s durable-radius query — the await inside a **write**,
    /// which is where the writers-gate race lives.
    BlastRadius,
    /// `recall`'s vector leg — the await inside a **read**, to show that
    /// `close()` does not wait for readers.
    VectorCandidates,
}

/// Delegating store that parks the **first** call to one chosen method on a
/// `Notify` and reports (on another `Notify`) that it got there. The
/// reviewer's deterministic race probe, kept as a fixture.
struct ParkingStore {
    inner: Arc<dyn GraphStore>,
    park_on: ParkPoint,
    armed: AtomicBool,
    entered: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
}

impl ParkingStore {
    fn new(inner: Arc<dyn GraphStore>, park_on: ParkPoint) -> Self {
        Self {
            inner,
            park_on,
            armed: AtomicBool::new(true),
            entered: Arc::new(tokio::sync::Notify::new()),
            release: Arc::new(tokio::sync::Notify::new()),
        }
    }

    /// Notified once the parked call is suspended. `notify_one` latches, so
    /// awaiting this after the fact still works.
    fn entered(&self) -> Arc<tokio::sync::Notify> {
        self.entered.clone()
    }

    fn release(&self) {
        self.release.notify_one();
    }

    async fn park(&self, point: ParkPoint) {
        if point != self.park_on || !self.armed.swap(false, Ordering::SeqCst) {
            return;
        }
        self.entered.notify_one();
        self.release.notified().await;
    }
}

#[async_trait]
impl GraphStore for ParkingStore {
    async fn init_schema(&self) -> Result<(), StoreError> {
        self.inner.init_schema().await
    }
    fn capabilities(&self) -> Capabilities {
        // Claimed so `recall` actually takes its vector leg (MemoryStore
        // itself has none); the leg then fails and recall degrades, which
        // is fine — the park is what the test needs.
        match self.park_on {
            ParkPoint::VectorCandidates => self.inner.capabilities() | Capabilities::VECTOR_SEARCH,
            ParkPoint::BlastRadius => self.inner.capabilities(),
        }
    }
    async fn flush(&self, batch: &MutationBatch, token: Option<u64>) -> Result<(), StoreError> {
        self.inner.flush(batch, token).await
    }
    async fn load_session(&self, session: &SessionId) -> Result<GraphSnapshot, StoreError> {
        self.inner.load_session(session).await
    }
    async fn keyword_candidates(
        &self,
        session: &SessionId,
        tokens: &[String],
        limit: usize,
    ) -> Result<Vec<Scored<NodeId>>, StoreError> {
        self.inner.keyword_candidates(session, tokens, limit).await
    }
    async fn vector_candidates(
        &self,
        session: &SessionId,
        embedding: &[f32],
        limit: usize,
    ) -> Result<Vec<Scored<NodeId>>, StoreError> {
        self.inner
            .vector_candidates(session, embedding, limit)
            .await
    }
    async fn vector_candidates_checked(
        &self,
        session: &SessionId,
        embedding: &[f32],
        expected_contract: &EmbeddingContract,
        limit: usize,
    ) -> Result<Vec<Scored<NodeId>>, StoreError> {
        self.park(ParkPoint::VectorCandidates).await;
        self.inner
            .vector_candidates_checked(session, embedding, expected_contract, limit)
            .await
    }
    async fn blast_radius(
        &self,
        session: &SessionId,
        node: NodeId,
        min_edge_age: Duration,
        now: Timestamp,
    ) -> Result<u64, StoreError> {
        self.park(ParkPoint::BlastRadius).await;
        self.inner
            .blast_radius(session, node, min_edge_age, now)
            .await
    }
    async fn interaction_span(
        &self,
        session: &SessionId,
        node: NodeId,
        min_age: Duration,
        now: Timestamp,
    ) -> Result<InteractionSpan, StoreError> {
        self.inner
            .interaction_span(session, node, min_age, now)
            .await
    }
    async fn interaction_span_with_window(
        &self,
        session: &SessionId,
        node: NodeId,
        min_age: Duration,
        now: Timestamp,
        window: Duration,
    ) -> Result<InteractionSpan, StoreError> {
        self.inner
            .interaction_span_with_window(session, node, min_age, now, window)
            .await
    }
    async fn record_canonization(
        &self,
        event: &CanonizationEvent,
        token: Option<u64>,
    ) -> Result<(), StoreError> {
        self.inner.record_canonization(event, token).await
    }
}

fn query(text: &str) -> RecallQuery {
    RecallQuery {
        query: text.into(),
        top_k: 5,
        max_tokens: 500,
        traversal_depth: 0,
    }
}

/// Freeze the last daemon score table for a cold-start read-path test.
/// Joining the owned task before another derive avoids scheduler assumptions
/// and avoids holding any lock across public Memory reads. `close()` accepts
/// the empty handle slot and still drains the writer and flush tasks.
async fn stop_daemon_for_cold_start(mem: &Memory) {
    let task = mem.daemon_handle.lock().take().expect("daemon task");
    task.abort();
    let result = task.await;
    assert!(matches!(result, Err(err) if err.is_cancelled()));
}

//! Write-behind flush task — spec §2.4–§2.5.
//!
//! A tokio task drains the graph's ordered mutation log ([`Graph::drain_log`])
//! into a [`GraphStore`] every `interval` — or earlier, once a pending batch
//! reaches `max_batch` — with bounded retry and a retained-batch fallback so a
//! store outage never drops mutations:
//!
//! * **Loss bound is observable.** [`FlushTask::stats`] reports `lag` (time
//!   since the store last held every mutation: a successful flush, or a poll
//!   that found nothing pending — #16 §3), `depth` (mutations not yet durable:
//!   the in-graph log plus the pending batch — in flight, backed off, or
//!   retained after exhausted retries) and `dead_lettered` (batches dropped
//!   for a deterministic constraint violation). `lag` uses the
//!   tokio clock so it tracks paused time deterministically in tests.
//! * **Bounded attempts.** Every `store.flush` attempt is bounded by
//!   `FLUSH_ATTEMPT_TIMEOUT`: a hung store must not wedge the
//!   loop forever — the timeout maps into the retry path like any `Err`.
//!   The loop's two other store calls get the same guard (#301): the lease
//!   read behind the erased check after a failed flush, and the stats row
//!   write. Each is bounded by `FLUSH_ATTEMPT_TIMEOUT` and polled inside
//!   `CatchUnwindPoll`, so a hung or panicking adapter can neither block
//!   [`FlushTask::stop`] nor kill the task with `pending` in it. A lease read
//!   that panics or times out counts as a read that failed (not erased), so
//!   the batch is handled as after any failed flush; a stats write that
//!   panics or times out is ignored like one that failed.
//! * **Never dropped (except dead letters).** After `retries` retries the
//!   batch is retained in the task's pending buffer and flushes before newly
//!   drained mutations on the next cycle (drained mutations are appended
//!   *after* whatever is already pending, preserving chronological order —
//!   the mod.rs contract). The in-memory graph is the primary tier (spec
//!   §2.1), so the session keeps accepting writes throughout an outage. A
//!   retained batch that exhausted its retries waits out
//!   `RETAINED_BACKOFF` before the next attempt: a permanently failing
//!   store re-enters the retry sequence at most once per hold, not once per
//!   interval tick. The one exception: a batch rejected with a
//!   deterministic constraint violation, or since #301 a value the store
//!   cannot hold, is logged and dropped — never retried, never retained — so
//!   it cannot poison the queue head.
//!   **What a dead letter drops:** the batch is the whole of `pending`, so
//!   mutations retained from an earlier outage go with the write that
//!   violated the constraint, though they alone might have committed, and
//!   the whole batch counts as ONE in `dead_lettered` however many writes it
//!   held (Lean: `Flush.constraint_dead_lettered` and its `exPoison`
//!   example). Splitting it to find the offending mutation is not attempted.
//!   The write intents the batch put are dropped with it, so the loop notes
//!   their receipt ids in the graph (`Graph::note_dead_lettered_intents`),
//!   and a close answers those receipts `close_unflushed`, never
//!   `intent_durable` (#345; Lean: `Drain.shutdown_exactly_one`,
//!   `Drain.closeD_durable_iff`, `Drain.closeD_retry`).
//! * **A permanent error about the store degrades (#301).** A flush the store
//!   refuses with [`StoreError::Permanent`] (an error no replay can fix that
//!   is about the store, not the batch, such as an undefined table; the codes
//!   are in `src/store/error.rs`) is not retried. Before #301 such an error reached
//!   the loop as a retryable `Backend`: it was retried, retained and resent
//!   every `RETAINED_BACKOFF` until the backlog passed `log_max` (Lean:
//!   `Flush.permanent_retried_retained`). Now the session degrades at once,
//!   as below, with the batch still in `pending`, so the next cycle drops it
//!   and `close` reports the session as degraded (Lean:
//!   `Flush.permanent_degrades_classed`, `Flush.store_permanent_degrades_split`).
//!   It is not dead-lettered: every later batch would fail the same way, and
//!   dead-lettering them would lose every write while `close` returned `Ok`
//!   (the model's `exGone` examples). A permanent error about a value in the
//!   batch (a character the encoding cannot hold, a row too big) is the
//!   batch's fault instead: the adapters report it as a
//!   [`StoreError::Constraint`], so it is dead-lettered and the session goes
//!   on (Lean: `Flush.value_rejected_dead_letters`). An erased session's
//!   refusal is handled by the erased arm first, as before.
//! * **A stale write is terminal (#293).** A flush the store refuses with
//!   [`StoreError::StaleWrite`] presented a fencing token the lease has moved
//!   past, so it can never succeed: the loop latches the lease-lost fence and
//!   drops `pending` as on any fenced iteration, rather than retain and re-send
//!   it.
//! * **Degradation.** If the pending depth exceeds `log_max`, or the store
//!   refuses a batch with a permanent error (above), the session degrades to
//!   `durability="none"`: the task logs at ERROR, sets
//!   [`FlushTask::degraded`], and stops all store I/O. The mode is terminal
//!   for the task's lifetime. While degraded the task keeps draining the log
//!   but DROPS each drained batch (spec §2.3 "none = pure RAM") —
//!   post-degrade retention must not grow without bound.
//! * **Read accesses do not build backlog (issue #30).** Access counts are
//!   per-concept state in the graph's dirty set, not log entries. Each cycle
//!   takes them ([`Graph::drain_accesses`]) only while `pending` holds no
//!   undelivered accesses, and at most `log_max / 2` (at least 1, never more
//!   than `log_max`, so a tiny bound still persists accesses while it is
//!   healthy) minus what `pending` already holds; a degraded task takes none.
//!   So through any outage reads add at most one entry per concept to `depth`,
//!   can never by themselves reach `log_max`, and catch up — latest values,
//!   nothing lost — once a flush succeeds. **Consequence for the degrade
//!   bound:** a held access drain can occupy up to half of it, so while reads
//!   are active during an outage, *writes alone* degrade the session at about
//!   half the configured `backend_log_max` (the other half is the access
//!   drain's); with no reads the full bound applies to writes as before.
//!
//! ## Lock discipline (spec §6.4)
//!
//! The graph WRITE lock is held only to drain the log; the READ lock only for
//! `log_len` / `session_id`. No graph lock is ever held across an `.await`.
//!
//! ## Timing model
//!
//! The task wakes on `interval` ticks (the tick-triggered flush) and, in
//! between, polls every `POLL_QUANTUM` so a batch that reaches `max_batch`
//! flushes *early* — before the interval elapses (spec §2.4 "forces an early
//! flush"). The graph is polled, not notified (there is no write channel on
//! [`Graph`]), so `POLL_QUANTUM` is the granularity of the early-flush
//! trigger and of the depth observation.
//!
//! ## Shutdown
//!
//! [`FlushTask::stop`] signals a graceful stop: the loop finishes its current
//! cycle, returns its task-owned `pending` buffer to the front of the graph's
//! mutation log, and exits — so the owner's final `drain_log` + `store.flush`
//! (`Memory::close`) sees every not-yet-durable mutation, retained batches
//! included. A hard [`tokio::task::JoinHandle::abort`] still works but DROPS
//! `pending`; prefer `stop()` whenever durability matters.

use parking_lot::{Mutex, RwLock};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use crate::graph::Graph;
use crate::store::{GraphStore, SessionFlushStats};
use crate::types::{MutationBatch, SessionId, StoreError};

/// How many dirty accesses one drain may take: half of `log_max`, but at
/// least 1 so a bound of 0 or 1 does not starve accesses forever (they would
/// then persist only at close), and never more than `log_max` itself so a bound
/// of 0 (which degrades on any entry) is not pushed over by reads alone. What
/// `pending` already holds counts against it.
fn access_budget(log_max: usize, pending: usize) -> usize {
    (log_max / 2).max(1).min(log_max).saturating_sub(pending)
}

/// Poll cadence for the `max_batch` early-flush trigger and for keeping
/// `depth` fresh between interval ticks (see module docs).
const POLL_QUANTUM: Duration = Duration::from_millis(100);
/// Per-attempt bound on a single `store.flush` call: a hung store
/// must not wedge the flush loop forever. The timeout maps into the existing
/// retry path (same as any `Err`), so the loop still retries → retains →
/// degrades as designed. Mirrors `LOAD_SESSION_TIMEOUT` (load.rs) —
/// same 30s value, same naming convention.
///
/// `pub(crate)`: `Memory::close`'s hand-rolled final flush is one more
/// attempt against the same store and bounds itself with the same
/// constant — one value, one behaviour to reason about.
pub(crate) const FLUSH_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(30);
/// Backoff base for flush retries; doubles per retry.
const BACKOFF_BASE: Duration = Duration::from_millis(100);
/// Cap on a single backoff sleep (retries are bounded by `FlushParams::retries`
/// anyway; the cap keeps a large `retries` config from sleeping for minutes).
const BACKOFF_CAP: Duration = Duration::from_secs(10);
/// Post-retry hold on a retained batch: once `retries` are exhausted the
/// batch waits out this long before the **next** attempt re-enters the retry
/// sequence. Without it a permanently failing store would re-run the whole
/// retry sequence (attempts + warn) on every interval tick. Equal to the
/// per-attempt backoff cap; a documented multiple of the interval would work
/// too — the contract is "at least this long between exhausted-retry
/// sequences", not the exact value.
const RETAINED_BACKOFF: Duration = BACKOFF_CAP;

/// The next retry's backoff: double the last, capped at [`BACKOFF_CAP`].
fn next_backoff(backoff: Duration) -> Duration {
    (backoff * 2).min(BACKOFF_CAP)
}

/// Test-only aliases of the backoff ladder, for `crate::formal_constants_tests`
/// (#291): `formal/LamboProofs/Flush/Retry.lean` hard-codes it in milliseconds.
#[cfg(test)]
pub(crate) mod formal_pins {
    use std::time::Duration;

    pub(crate) const BACKOFF_BASE: Duration = super::BACKOFF_BASE;
    pub(crate) const BACKOFF_CAP: Duration = super::BACKOFF_CAP;
    pub(crate) const RETAINED_BACKOFF: Duration = super::RETAINED_BACKOFF;

    pub(crate) fn next_backoff(backoff: Duration) -> Duration {
        super::next_backoff(backoff)
    }
}

/// How often the loop may republish its stats row without a flush attempt
/// (#11). After an attempt it always publishes.
const STATS_REPUBLISH_INTERVAL: Duration = Duration::from_secs(5);

/// How far the live lag must drift from the published one before a cycle
/// with no flush attempt republishes it (#11). Below a second the
/// row already says "caught up", and rewriting it every poll would turn an
/// idle writer into a steady stream of store writes.
const STATS_REPUBLISH_LAG_DRIFT: Duration = Duration::from_secs(1);

/// Flush tuning. Callers pass `Config::backend_flush_*` values; this task has
/// no `Config` dependency.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlushParams {
    pub interval: Duration,
    pub max_batch: usize,
    pub retries: u32,
    pub log_max: usize,
}

/// Observable durability loss bound (spec §2.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlushStats {
    /// Time since the store was last **caught up** (tokio clock): the drain
    /// the last successful flush made durable, or the last poll that found
    /// nothing pending. 0 at spawn.
    ///
    /// A successful flush counts from its drain, not from its end (#11): a
    /// write that lands while a slow or retried flush runs is not in that
    /// flush, so counting from the end would make the lag younger than the
    /// oldest write still at risk.
    ///
    /// Until #16 §3 this was the time since the last successful flush alone,
    /// so it grew with idle time while nothing was pending: the dogfood rigs
    /// read 13.7 minutes, 12.1 hours and 48 hours with `log_depth` 0 in every
    /// snapshot, a durability bound that looked alarming exactly when there
    /// was nothing to lose. A caught-up store has nothing to lose, so an idle
    /// writer now reads at most one `POLL_QUANTUM`; with mutations pending
    /// (a failing store, a retained batch) it still grows from the last moment
    /// the store held everything, which is the age bound of what a crash
    /// would lose. A degraded session (`durability = "none"`) never counts as
    /// caught up, since it drops what it drains.
    ///
    /// Mutations that are **dropped** rather than flushed are reported by
    /// `dead_lettered` and `degraded`, not by the lag (#11):
    ///
    /// * a dead-lettered batch is cleared from `pending`, so the next poll
    ///   that finds nothing else pending counts the store caught up and the
    ///   lag falls to under one poll although that batch never landed (it
    ///   used to keep growing until the next success);
    /// * a fenced or erased handle stops its loop, so nothing marks it caught
    ///   up again and the lag grows for as long as the handle lives, with
    ///   `depth` 0 because the stop cleared `pending`;
    /// * a degraded session's lag grows for good (above).
    ///
    /// The lag also grows while read accesses (#30) wait to be flushed, since
    /// they are pending too: a poll drains them into `pending`, and they leave
    /// it only with the next interval flush (or a full batch), so under
    /// ordinary read traffic the lag climbs to about the flush interval
    /// between flushes. It exceeds the flush interval when a flush runs past
    /// the next tick (the lag counts from the drain and resets only when the
    /// flush succeeds), or when the store is not taking writes.
    pub lag: Duration,
    /// Mutations not yet durable: in-graph log + pending batch (in flight,
    /// backed off, or retained after exhausted retries).
    pub depth: usize,
    /// Batches dropped as dead letters: a deterministic
    /// constraint violation, or since #301 a value the store cannot hold, is
    /// logged and dropped — never retried, never
    /// retained — so it cannot poison the queue head. Visible in stats by
    /// design ("drop-after-log, visible in stats"). It counts batches, not
    /// writes: a dead letter is the whole pending batch, mutations retained
    /// from an earlier outage included, and adds one (see the module docs).
    pub dead_lettered: u64,
}

#[cfg(test)]
#[derive(Debug)]
struct DrainPause {
    reached: Arc<tokio::sync::Notify>,
    resume: Arc<tokio::sync::Notify>,
    panic_on_resume: bool,
}

/// Lock-light state shared between the running task and the caller's stats
/// handle. `caught_up` is a `Mutex<Instant>` (held for nanoseconds inside
/// `stats`); `started`/`depth`/`degraded`/`dead_lettered` are atomics.
#[derive(Debug)]
struct Shared {
    /// Set by `spawn` (check-and-set): exactly one flush loop may run per task.
    /// Visible to `stats`/`degraded` without races.
    started: AtomicBool,
    caught_up: Mutex<tokio::time::Instant>,
    depth: AtomicUsize,
    degraded: AtomicBool,
    /// Dead-lettered-batch counter (deterministic constraint
    /// violations dropped after logging). Monotonic for the task's lifetime.
    dead_lettered: AtomicU64,
    /// Graceful-stop channel. [`FlushTask::stop`] latches a
    /// permit here; the loop's `biased;` `select!` polls it FIRST and, when it
    /// fires, re-appends `pending` to the front of the graph log and exits.
    stop: Arc<tokio::sync::Notify>,
    replay_wake: Arc<tokio::sync::Notify>,
    /// Test-only, one-shot pause right after a cycle's drain (the guard
    /// dropped, before anything else runs): the loop signals the first
    /// `Notify` and waits on the second, so a test can observe the stats in
    /// the window between the drain and the rest of the cycle.
    #[cfg(test)]
    drain_pause: Mutex<Option<DrainPause>>,
}

impl Shared {
    fn new() -> Self {
        Self {
            // `caught_up` is a placeholder until `spawn` initializes it (the
            // lag contract starts at spawn, not construction — see `spawn`).
            started: AtomicBool::new(false),
            caught_up: Mutex::new(tokio::time::Instant::now()),
            depth: AtomicUsize::new(0),
            degraded: AtomicBool::new(false),
            dead_lettered: AtomicU64::new(0),
            stop: Arc::new(tokio::sync::Notify::new()),
            replay_wake: Arc::new(tokio::sync::Notify::new()),
            #[cfg(test)]
            drain_pause: Mutex::new(None),
        }
    }

    fn stats(&self) -> FlushStats {
        let now = tokio::time::Instant::now();
        FlushStats {
            lag: now.saturating_duration_since(*self.caught_up.lock()),
            depth: self.depth.load(Ordering::Acquire),
            dead_lettered: self.dead_lettered.load(Ordering::Acquire),
        }
    }
}

type StaleWake = Arc<dyn Fn() + Send + Sync>;

/// Write-behind flush task (spec §2.4–§2.5).
///
/// Spawn with [`FlushTask::spawn`]; the returned handle is the only way to stop
/// it (abort). [`FlushTask::stats`] / [`FlushTask::degraded`] are callable from
/// any thread while the task runs.
pub struct FlushTask {
    graph: Arc<RwLock<Graph>>,
    store: Arc<dyn GraphStore>,
    params: FlushParams,
    shared: Arc<Shared>,
    /// Single-writer-lease fence. When the owning [`crate::memory::Memory`]
    /// handle loses its lease (a store outage starved the heartbeat past the TTL
    /// and another writer took the session), the heartbeat latches this `true`,
    /// and so does this loop when the store refuses a flush as stale (#293);
    /// the loop then stops flushing and **drops** its not-yet-durable `pending`
    /// rather than overwriting the new holder's rows. `None` for a task with no
    /// fence armed (every test store, the advisory-default backends).
    fence: Option<Arc<AtomicBool>>,
    /// Monotonic fencing token (GitHub issue #1) this task presents on every
    /// `store.flush`, so the store can reject a stale/missing one after a
    /// takeover. `None` for a task with no lease (every test store, the
    /// advisory-default backends).
    token: Option<u64>,
    /// Called when the store refuses a flush because the session was erased
    /// (#23); see [`FlushTask::with_erased_latch`].
    erased_latch: Option<crate::store::erase::ErasedLatch>,
    stale_wake: Option<StaleWake>,
}

impl FlushTask {
    /// `params` typically come from `Config::backend_flush_*`.
    pub fn new(graph: Arc<RwLock<Graph>>, store: Arc<dyn GraphStore>, params: FlushParams) -> Self {
        Self {
            graph,
            store,
            params,
            shared: Arc::new(Shared::new()),
            fence: None,
            token: None,
            erased_latch: None,
            stale_wake: None,
        }
    }

    /// Arm the single-writer-lease fence: once `fence` is set `true` the
    /// loop stops flushing and drops its pending buffer. `Memory::build` passes
    /// the same `Arc<AtomicBool>` here and to the lease heartbeat, so a lost
    /// lease fences the write-behind path without a channel between the two.
    /// The loop also latches it itself when the store refuses a flush as stale
    /// (#293), so the write gate refuses from then on.
    pub fn with_fence(mut self, fence: Arc<AtomicBool>) -> Self {
        self.fence = Some(fence);
        self
    }

    /// Present `token` on every `store.flush` (GitHub issue #1): the store
    /// rejects a stale/missing fencing token after a takeover, closing the
    /// lease-detection window at the store. `Memory::build` passes the token
    /// it acquired with the lease.
    pub fn with_token(mut self, token: u64) -> Self {
        self.token = Some(token);
        self
    }

    /// Wake the serve watcher after a stale flush first latches the shared fence.
    pub(crate) fn with_stale_wake(mut self, wake: impl Fn() + Send + Sync + 'static) -> Self {
        self.stale_wake = Some(Arc::new(wake));
        self
    }

    /// Call `latch` when the store refuses a flush because the session was
    /// erased (#23), confirmed on the lease row. `Memory::build`
    /// passes one that latches the lease fence, so this loop stops and drops
    /// its tail on its next iteration and the handle refuses reads of the
    /// deleted data at once, rather than one heartbeat later.
    pub fn with_erased_latch(mut self, latch: crate::store::erase::ErasedLatch) -> Self {
        self.erased_latch = Some(latch);
        self
    }

    /// independent `pending` buffer and could persist batches out of order
    /// (drain serialization alone does not order flushes).
    ///
    /// Takes `&self` rather than the pinned `self`: the task clones the
    /// graph/store/shared arcs, so the caller keeps this `FlushTask` as its
    /// stats handle — `spawn(self)` would consume the only path to
    /// [`FlushTask::stats`]. `caught_up` is initialized here (not at
    /// construction), so `stats().lag` counts from spawn even if the task was
    /// built long before it was spawned: it reads 0 at spawn and grows until
    /// the first poll that finds nothing pending (one `POLL_QUANTUM`) or the
    /// first successful flush. The first flush happens one `interval` after
    /// spawn.
    pub fn spawn(&self) -> tokio::task::JoinHandle<()> {
        // Single-loop enforcement: check-and-set the shared `started` flag so a
        // second `spawn` panics before it can start another loop. The flag
        // lives in `Shared` (not task-local) so `stats`/`degraded` observe it
        // race-free.
        self.shared
            .started
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .expect("FlushTask::spawn called twice — exactly one loop may run");
        *self.shared.caught_up.lock() = tokio::time::Instant::now();

        let graph = self.graph.clone();
        let store = self.store.clone();
        let shared = self.shared.clone();
        let params = self.params; // Copy — do not capture `self` into the 'static task
        let fence = self.fence.clone();
        let token = self.token;
        let erased_latch = self.erased_latch.clone();
        let stale_wake = self.stale_wake.clone();
        tokio::spawn(async move {
            FlushLoop {
                graph,
                store,
                params,
                shared,
                fence,
                token,
                erased_latch,
                stale_wake,
                stale: false,
                pending: MutationBatch::default(),
                retry_after: None,
                holds_accesses: false,
                last_published: None,
            }
            .run()
            .await
        })
    }

    /// Current observable durability loss bound (spec §2.4: the bound is
    /// observable, not assumed).
    pub(crate) fn replay_waker(&self) -> Arc<tokio::sync::Notify> {
        self.shared.replay_wake.clone()
    }

    pub(crate) fn count_replay_dead_letter(&self) {
        self.shared.dead_lettered.fetch_add(1, Ordering::AcqRel);
    }

    pub fn stats(&self) -> FlushStats {
        self.shared.stats()
    }

    #[cfg(all(test, feature = "store-memory"))]
    pub(crate) fn pause_next_drain(
        &self,
        reached: Arc<tokio::sync::Notify>,
        resume: Arc<tokio::sync::Notify>,
        panic_on_resume: bool,
    ) {
        *self.shared.drain_pause.lock() = Some(DrainPause {
            reached,
            resume,
            panic_on_resume,
        });
    }

    /// `true` once the pending depth exceeded `log_max`: flushing has stopped
    /// (`durability="none"`). Terminal for the task's lifetime.
    pub fn degraded(&self) -> bool {
        self.shared.degraded.load(Ordering::Acquire)
    }

    /// Ask the flush loop to stop gracefully (`Memory::close`'s shutdown
    /// drain). Returns immediately; the task stops later.
    ///
    /// This is a **signal, not a drain API**: the loop finishes its current
    /// `FlushLoop::cycle` (any in-flight flush and its retry/backoff run to
    /// completion, and so do the lease read and the stats write after it,
    /// each bounded by `FLUSH_ATTEMPT_TIMEOUT` since #301 — a post-retry
    /// `RETAINED_BACKOFF` hold is not waited out),
    /// re-appends whatever is still in its task-owned `pending` buffer to the
    /// FRONT of the graph's mutation log ([`Graph::push_front_log`]), and
    /// exits. The caller then `.await`s the [`tokio::task::JoinHandle`] and
    /// owns the final `drain_log` + `store.flush` itself.
    ///
    /// **Why not `JoinHandle::abort()`:** `pending` is task-owned, so a hard
    /// abort drops every mutation that was drained from the log but is not yet
    /// durable — including a batch RETAINED after exhausted retries, which is
    /// exactly the case where losing it matters most.
    ///
    /// **Why [`tokio::sync::Notify`] and not an `AtomicBool` poll:** the loop's
    /// `select!` already awaits futures, so `notified()` is a native branch
    /// with no `POLL_QUANTUM` coupling. `Notify` also *latches* — a
    /// `notify_one()` during an in-flight `cycle()` stores a permit, so the
    /// stop survives until the next `select!` poll instead of being missed.
    ///
    /// Idempotent: a second call stores no additional permit that matters —
    /// the loop has already broken out.
    pub fn stop(&self) {
        self.shared.stop.notify_one();
    }
}

/// Polls `F` inside [`std::panic::catch_unwind`], turning a panic during any
/// poll into `Err(payload)`. std-only: used to keep a panicking store backend
/// from aborting the flush task (which would stop flushing permanently with
/// `degraded()==false` — silent durability loss). Dropping the future after a
/// caught panic is safe: the backend only ever holds a `&MutationBatch`, so the
/// loop's `pending` buffer cannot have been corrupted.
///
/// The flush loop polls every store call through it: each `store.flush`
/// attempt, and since #301 the lease read behind the erased check and the
/// stats row write ([`guarded`]).
///
/// `pub(crate)`: the canonization loop makes the same argument for the same
/// reason (a panicking store must not stop the loop for the process's
/// lifetime), and one implementation means one behaviour to reason about.
pub(crate) struct CatchUnwindPoll<F>(pub(crate) F);

impl<F: Future> Future for CatchUnwindPoll<F> {
    type Output = Result<F::Output, Box<dyn std::any::Any + Send>>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        // SAFETY: `self` is a pinned `CatchUnwindPoll` and `F` is its only
        // field, so `F` stays in place for as long as the outer pin does. The
        // closure only borrows the field for the poll — it never moves or
        // replaces it — so re-projecting the pin onto `F` is sound.
        let fut = unsafe { self.map_unchecked_mut(|s| &mut s.0) };
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fut.poll(cx))) {
            Ok(poll) => poll.map(Ok),
            Err(payload) => Poll::Ready(Err(payload)),
        }
    }
}

/// Best-effort human-readable message for a panic payload (for logging).
///
/// Takes `&Box<dyn Any + Send>` rather than `&(dyn Any + Send)`: a plain
/// `&boxed` coerces via the reflexive `Unsize` rule and would present the Box
/// itself (not its payload) as the trait object, breaking every downcast.
/// `Box::as_ref` is the explicit deref that reaches the payload.
///
/// `pub(crate)`: the daemon loop's panic containment reports payloads
/// the same way, and one formatter means one behaviour to reason about.
pub(crate) fn panic_message(payload: &Box<dyn std::any::Any + Send>) -> String {
    let payload: &(dyn std::any::Any + Send) = payload.as_ref();
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        format!(
            "non-string panic payload ({})",
            std::any::type_name_of_val(payload)
        )
    }
}

/// Run one of the flush loop's store calls other than `store.flush` under the
/// guard a flush attempt has (#301): bounded by `FLUSH_ATTEMPT_TIMEOUT`, and
/// polled inside [`CatchUnwindPoll`]. `Err` says why the call did not return
/// (a panic, with its payload, or the timeout). Without it a panicking adapter
/// killed the task with `pending` in it and `degraded()` false, and a hung one
/// kept the cycle from ending, so [`FlushTask::stop`] was never served.
async fn guarded<T>(what: &str, call: impl Future<Output = T>) -> Result<T, String> {
    match tokio::time::timeout(FLUSH_ATTEMPT_TIMEOUT, CatchUnwindPoll(call)).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(payload)) => Err(format!("{what} panicked: {}", panic_message(&payload))),
        Err(_elapsed) => Err(format!("{what} timed out after {FLUSH_ATTEMPT_TIMEOUT:?}")),
    }
}

/// Task-owned loop state (moved into the spawned task).
struct FlushLoop {
    graph: Arc<RwLock<Graph>>,
    store: Arc<dyn GraphStore>,
    params: FlushParams,
    shared: Arc<Shared>,
    /// Single-writer-lease fence; see [`FlushTask::with_fence`].
    fence: Option<Arc<AtomicBool>>,
    /// Monotonic fencing token presented on every `store.flush` (GitHub issue
    /// #1); see [`FlushTask::with_token`].
    token: Option<u64>,
    /// See [`FlushTask::with_erased_latch`].
    erased_latch: Option<crate::store::erase::ErasedLatch>,
    stale_wake: Option<StaleWake>,
    /// Latched by a [`StoreError::StaleWrite`] (#293), beside the shared
    /// `fence` when one is armed, so a task with no fence armed stops too.
    stale: bool,
    /// Mutations not yet durable. Retained batches stay at the front; newly
    /// drained mutations are appended in chronological order — never re-sorted
    /// (mod.rs contract). The batch's `mutation_epoch` is a carried watermark:
    /// the max stamp of everything drained this task's lifetime, never reset
    /// when the mutations are consumed, so a flush can never present a stamp
    /// lower than one already presented (a repeated value — e.g. a retained
    /// batch re-sent on retry — is idempotent against the adapters'
    /// MAX/GREATEST upsert).
    pending: MutationBatch,
    /// Earliest time (tokio clock) the next flush attempt may run after a
    /// retained batch exhausted its retries (`RETAINED_BACKOFF`). `None`
    /// when no batch is in the post-retry hold.
    retry_after: Option<tokio::time::Instant>,
    /// `pending` holds read-access updates not yet durable (issue #30). While
    /// it does, no further accesses are drained from the graph: they stay in
    /// its per-concept dirty set, so however long the store is unreachable,
    /// `pending` carries at most one access drain — never a growing backlog
    /// from reads. Cleared whenever `pending` is emptied.
    holds_accesses: bool,
    /// When the stats row was last published, and what it said (#11).
    /// `None` until the first flush attempt.
    last_published: Option<(tokio::time::Instant, SessionFlushStats)>,
}

pub(super) async fn flush_attempt(
    store: &dyn GraphStore,
    batch: &MutationBatch,
    token: Option<u64>,
) -> Result<(), StoreError> {
    let attempt = async {
        match CatchUnwindPoll(async { store.flush(batch, token).await }).await {
            Ok(result) => result,
            Err(payload) => {
                let message = panic_message(&payload);
                tracing::warn!(panic = %message, "BackendFlushPanic: store.flush panicked");
                Err(StoreError::Backend(format!(
                    "store flush panicked: {message}"
                )))
            }
        }
    };
    match tokio::time::timeout(FLUSH_ATTEMPT_TIMEOUT, attempt).await {
        Ok(result) => result,
        Err(_) => Err(StoreError::Backend(format!(
            "store flush timed out after {FLUSH_ATTEMPT_TIMEOUT:?}"
        ))),
    }
}

impl FlushLoop {
    async fn run(mut self) {
        let mut interval = tokio::time::interval(self.params.interval);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // A fresh interval's first tick fires immediately; consume it so the
        // first real flush happens one interval after spawn.
        interval.tick().await;

        // Cloned out of `shared` so the stop branch borrows nothing from
        // `self` — `select!` evaluates every branch's future expression before
        // polling, and `self.shared.stop.notified()` would conflict with the
        // `&mut self` the `cycle` branches need.
        let stop = self.shared.stop.clone();
        let replay_wake = self.shared.replay_wake.clone();

        loop {
            // Single-writer-lease fence. Checked at the top of every
            // iteration, in the stop branch, after each cycle's drain and before
            // each retry of a flush (#293), so once the heartbeat (or a stale
            // write, #293) latches a lost lease no further flush is issued: a
            // fence latched while the loop waits is honoured by the branch that
            // ends the wait, not one pass later. Only an attempt already inside
            // `store.flush` can still run to its end, and the store's token
            // check refuses it. The task-owned `pending` is **dropped**, not
            // requeued: those mutations belong to a session this process no
            // longer owns, and writing them (here OR handing them back for
            // `close`'s final flush) would overwrite the new holder's rows —
            // the exact split-brain the lease exists to prevent.
            //
            // This cooperative latch is belt-and-braces. The HARD guarantee is
            // the store-side monotonic fencing token (GitHub issue #1): every
            // flush carries this holder's token, and the store rejects a
            // stale/missing one. So even in the residual window between a lease
            // expiring and the heartbeat observing the loss — bounded by the
            // lease-detection interval (heartbeat) plus an in-flight cycle
            // already inside `store.flush` (≤ `FLUSH_ATTEMPT_TIMEOUT`, 30s) —
            // a pre-takeover flush cannot overwrite the new holder's rows: it
            // presents a token below the row's current one and is refused with
            // [`StoreError::StaleWrite`]. The window is closed at the store,
            // not by any cooperative timer. (`POLL_QUANTUM`, 100ms, never
            // bounded the in-flight cycle.)
            if self.fenced() {
                self.stop_fenced();
                break;
            }
            // `biased;` is REQUIRED, and the stop branch must be FIRST.
            // An unbiased `select!` polls branches in a random start
            // order, so a concurrently-ready `interval.tick()` could be polled
            // first, consume-and-drop the stored stop permit, and lose the stop
            // forever — `close()`'s `join_handle.await` would then hang. The
            // tick IS concurrently ready whenever an in-flight flush outlasts
            // `interval`, which is the normal slow-flush shutdown case. With
            // `biased;` polling follows written order and a ready stop wins
            // before the tick is ever polled.
            tokio::select! {
                biased;
                _ = stop.notified() => {
                    // #293: a fence latched while the loop waited drops the
                    // tail here too; handing it back would make it `close`'s
                    // final flush to a session this process no longer owns.
                    if self.fenced() {
                        self.stop_fenced();
                    } else {
                        self.requeue_pending();
                    }
                    break;
                }
                _ = interval.tick() => self.cycle(true).await,
                _ = replay_wake.notified() => self.cycle(true).await,
                // Early-flush poll: catch a batch reaching max_batch before the tick.
                _ = tokio::time::sleep(POLL_QUANTUM) => self.cycle(false).await,
            }
        }
    }

    /// The fenced exit: drop `pending` rather than write it or hand it
    /// back, and say so.
    fn stop_fenced(&mut self) {
        let dropped = self.pending.mutations.len();
        self.drop_pending();
        self.refresh_depth();
        tracing::error!(
            dropped,
            "FlushTask fenced: single-writer lease lost; flushing stopped and {dropped} \
             not-yet-durable mutations were dropped rather than overwrite the new holder"
        );
    }

    /// Hand the task-owned `pending` buffer back to the graph log on stop:
    /// everything in it was drained from the log but is not durable,
    /// so it goes back to the FRONT (chronological order preserved) where
    /// `Memory::close`'s final `drain_log` can see and flush it.
    ///
    /// Not a public drain API by design — the task never flushes here; it only
    /// returns custody. The owner does the final `store.flush` with no task
    /// running and no graph lock held.
    fn requeue_pending(&mut self) {
        let pending = std::mem::take(&mut self.pending);
        self.holds_accesses = false;
        if !pending.mutations.is_empty() {
            let count = pending.mutations.len();
            // WRITE lock only for the splice; no I/O, no await under it.
            self.graph.write().push_front_log(pending.mutations);
            tracing::debug!(
                count,
                "FlushTask stopping: returned {count} not-yet-durable mutations to the graph log"
            );
        }
        self.refresh_depth();
    }

    /// One flush cycle: drain the graph log, then flush the pending batch when
    /// this is an interval tick (`tick`) or the batch reached `max_batch`
    /// (whichever first).
    async fn cycle(&mut self, tick: bool) {
        let session = self.graph.read().session_id().clone();
        let attempted = self.drain_and_flush(&session, tick).await;
        // A fenced handle writes nothing more to the session, its flush-stats
        // row included: the row is the new holder's now (#293).
        if self.fenced() {
            return;
        }
        self.publish_stats(&session, attempted).await;
    }

    /// The drain and, when due, the flush of one cycle. `true` when it
    /// attempted a flush (whatever the outcome), `false` when it returned
    /// before one: nothing pending, degraded, over `log_max`, a retained
    /// batch still waiting out its hold, or an early poll with the batch
    /// not yet full. Also `false` after a flush the store refused with a
    /// permanent error, which degrades the session (#301): degraded does no
    /// further store I/O, so its stats row is not written either.
    async fn drain_and_flush(&mut self, session: &SessionId, tick: bool) -> bool {
        // When this cycle's drain took the log (#11). A flush makes
        // durable what was drained, so a successful one means the store held
        // every mutation as of THIS instant, not as of the flush's end: writes
        // that land while a slow or retried flush runs are not in it, and the
        // lag has to keep counting them.
        let drained_at;
        {
            // WRITE lock only for the drain; the guard dies before any I/O.
            let mut graph = self.graph.write();
            // Read under the write lock, so no mutation can land between the
            // stamp and the drain.
            drained_at = tokio::time::Instant::now();
            let drained = graph.drain_log();
            // Carry the epoch watermark forward (issue #17): `drain_log` stamps
            // the batch with the graph's absolute epoch, and this max is the
            // only path that stamp has into a flushed batch — `pending` starts
            // as `MutationBatch::default()` (epoch 0) and is consumed by
            // clearing `mutations` only, so without the carry every routine
            // flush would present epoch 0 and the adapters' MAX/GREATEST upsert
            // would leave the durable watermark untouched forever. The watermark
            // never moves backwards: the graph's epoch is monotonic within the
            // process, so drained stamps never regress, and keeping the stamp
            // across consumption means a later flush presents at least what
            // earlier flushes did. Re-sending a repeated value is safe by the
            // store contract: adapters upsert `sessions.mutation_epoch` with a
            // MAX/GREATEST, so a retained batch retried with the same stamp (or
            // the same watermark arriving twice) is idempotent at the store.
            self.pending.mutation_epoch = self.pending.mutation_epoch.max(drained.mutation_epoch);
            // Issue #29: GC's sweep mark rides the same carry for the same
            // reason — without it every routine flush would present the unset
            // mark and the durable `last_gc_epoch`/`last_gc_at` would never
            // move, so a restart would sweep again. `GcMark::merge` is the
            // field-wise max (the adapters apply the same rule,
            // `GcMark::apply_to_stored`), so the carried value is monotone and
            // a repeat is idempotent — except a re-anchored `last_gc_at`
            // (`last_gc_at_reset`), which replaces the carried and stored time
            // once after a corrected forward clock jump.
            self.pending.gc_mark = self.pending.gc_mark.merge(drained.gc_mark);
            self.pending.mutations.extend(drained.mutations);

            // Issue #30 — read accesses, bounded. They are per-concept state
            // in the graph's dirty set, not log entries, and are taken here at
            // most once per `pending` lifetime: not again until what was taken
            // is durable (or dropped), so a store outage cannot turn steady
            // read traffic into backlog. The budget keeps reads alone from
            // ever filling more than half of `log_max` — the degrade bound is
            // for writes. A degraded session takes none (it drops what it
            // drains; the counts stay correct in RAM).
            if !self.holds_accesses && !self.shared.degraded.load(Ordering::Acquire) {
                let budget = access_budget(self.params.log_max, self.pending.len());
                let accesses = graph.drain_accesses(budget);
                if !accesses.is_empty() {
                    self.holds_accesses = true;
                    self.pending.mutations.extend(accesses);
                }
            }

            // Publish the new depth BEFORE the write lock drops, so the drain
            // and the depth that counts it are one atomic step for anyone who
            // reads both under the graph lock (`Memory::stats`). Refreshing it
            // after the guard died left a window where the log read empty and
            // `depth` still held the previous poll's figure, so
            // `log_depth + flush_depth` under-reported by what was just drained
            // and a dirty session could read as clean. One atomic store under
            // a lock the drain already holds: nothing added to the write path.
            self.shared
                .depth
                .store(self.pending.len() + graph.log_len(), Ordering::Release);
        }

        #[cfg(test)]
        self.pause_after_drain().await;

        // Writes may have landed since the guard dropped; they only add.
        self.refresh_depth();
        // #293: re-check the fence after the drain. It may have latched while
        // the loop waited for this wake-up; the check at the top of the loop
        // ran before that wait, so without this one a due tick (or a full
        // batch on a poll) would still flush. The top of the next iteration
        // drops what was just drained. Nothing below awaits before the flush.
        if self.fenced() {
            return false;
        }
        super::replay_flush::defer_suffix(&self.graph, &mut self.pending);
        self.refresh_depth();
        if self.pending.is_empty() {
            // Nothing drained and nothing held: the store holds every
            // mutation, so the durability lag is zero now (#16 §3). Not for a
            // degraded session, which drops what it drains rather than
            // flushing it.
            if !self.shared.degraded.load(Ordering::Acquire) {
                *self.shared.caught_up.lock() = drained_at;
            }
            return false;
        }
        if self.shared.degraded.load(Ordering::Acquire) {
            // durability="none" (spec §2.3 — "none = pure RAM"): the graph is
            // the only tier, so no further store I/O. DROP the
            // drained batch instead of retaining it — post-degrade retention
            // used to grow without bound for the session's remaining life.
            // Depth is the in-graph log only.
            self.drop_pending();
            self.refresh_depth();
            return false;
        }
        let depth = self.shared.depth.load(Ordering::Acquire);
        if depth > self.params.log_max {
            self.shared.degraded.store(true, Ordering::Release);
            tracing::error!(
                depth,
                log_max = self.params.log_max,
                session = %session,
                "FlushDegraded: mutation backlog {depth} exceeds backend_log_max {}; \
                 durability=\"none\", flushing stopped",
                self.params.log_max,
            );
            return false;
        }

        // Post-retry hold: a batch that exhausted its retries waits out
        // RETAINED_BACKOFF before the next attempt, so a permanently failing
        // store does not re-run the whole retry sequence on every interval
        // tick. New drains keep appending while we wait; the batch flushes
        // whole (order preserved) once the hold elapses.
        if let Some(deadline) = self.retry_after {
            if tokio::time::Instant::now() < deadline {
                return false;
            }
            self.retry_after = None;
        }

        if !tick && self.pending.len() < self.params.max_batch {
            return false; // early-flush poll: batch not full yet, wait for the tick
        }

        let mut result = self.flush_with_retry().await;
        if matches!(result, Err(StoreError::Constraint(_)))
            && super::replay_flush::has_replay(&self.graph, &self.pending)
        {
            result = super::replay_flush::recover(
                &self.graph,
                &mut self.pending,
                self.store.as_ref(),
                self.token,
                self.fence.as_deref(),
                || {
                    self.shared.dead_lettered.fetch_add(1, Ordering::AcqRel);
                },
            )
            .await;
        }
        match result {
            Ok(()) => {
                self.commit_pending();
                self.retry_after = None;
                // Caught up as of the drain, not now: what landed while the
                // flush ran is still in the log and still unbounded by it.
                *self.shared.caught_up.lock() = drained_at;
                // Writes may have landed while we flushed; depth is the log only now.
                self.refresh_depth();
            }
            Err(StoreError::Constraint(code)) => {
                // A deterministic constraint violation can never succeed on
                // replay — retrying it would only poison the queue head
                // (head-of-line blocking). Since #301 a value the store cannot
                // hold arrives here too: the batch's fault, not the store's
                // (`map_write_err` has already logged its statement and the
                // driver's message, which the variant does not carry).
                // Dead-letter the WHOLE
                // batch: warn (constraint + batch summary), drop, count in
                // stats, session continues, never degrade for a dead-lettered
                // batch. "Whole" includes anything retained from an earlier
                // outage, and the count goes up by one, not by the number of
                // writes (module docs, `Flush.constraint_dead_lettered`).
                let batch_len = self.pending.len();
                // #345: the write intents this batch put never reached the
                // store either; a close must not answer them
                // `intent_durable`. Noted under the same graph lock hold as
                // the pin, before `pending` is cleared.
                self.dead_letter_pending();
                self.retry_after = None;
                self.shared.dead_lettered.fetch_add(1, Ordering::AcqRel);
                self.refresh_depth();
                tracing::warn!(
                    constraint = %code,
                    batch_len,
                    depth = self.shared.depth.load(Ordering::Acquire),
                    session = %session,
                    "FlushDeadLettered: the store rejected the batch's data (a constraint \
                     violation or a value it cannot hold); batch of {batch_len} mutations \
                     dropped (dead-letter, drop-after-log), session continues",
                );
            }
            // The fence latched during the ladder, which stopped retrying
            // (#293): the top of the next iteration drops `pending`.
            Err(_) if self.fenced() => {}
            Err(err) if self.erased(session, &err).await => {
                // #23: the session was erased. The latch fences
                // this handle, and the top of the next iteration drops
                // `pending` and stops; nothing is retried against a
                // tombstone.
                tracing::error!(
                    session = %session,
                    error = %err,
                    "FlushTask: the session was erased; fencing this handle now rather than at \
                     its next heartbeat"
                );
            }
            Err(StoreError::StaleWrite(why)) => {
                // #293: terminal. The lease moved to a newer token than this
                // writer's, which it can never catch up with, so a resend can
                // never land. Fence the handle and wake serve now. The
                // next iteration drops `pending` and stops. The batch's
                // content did not cause the refusal.
                self.latch_stale();
                tracing::error!(
                    session = %session,
                    error = %why,
                    "FlushTask: the store refused a flush as stale (this writer's fencing token \
                     is behind the lease's); fencing this handle now rather than retaining and \
                     re-sending the batch"
                );
            }
            Err(StoreError::Permanent(why)) => {
                // #301: a permanent error about the store (a missing table,
                // a revoked privilege). No replay can fix it, so it was not
                // retried, and retaining it would only resend it after every
                // hold until the backlog passed `log_max`. Degrade now, as
                // that path would in the end: no further store I/O, and the
                // batch stays in `pending` for the next cycle's degraded drop.
                // `close` then reports the session as degraded rather than
                // returning `Ok` over writes that never reached the store.
                // Not a dead letter: every later batch would fail the same
                // way and be dropped while the session looked healthy. (A
                // value the store rejects is the batch's fault and arrives as
                // a `Constraint`, above.)
                self.shared.degraded.store(true, Ordering::Release);
                self.retry_after = None;
                tracing::error!(
                    error = %why,
                    batch_len = self.pending.len(),
                    depth = self.shared.depth.load(Ordering::Acquire),
                    session = %session,
                    "FlushDegraded: the store refused the batch with a permanent error ({why}); \
                     not retried, durability=\"none\", flushing stopped; the writes stay in \
                     memory only, and close() will report the session as degraded",
                );
                // Degraded does no further store I/O, its stats row included,
                // as when the backlog degrades it: report no attempt, so
                // `publish_stats` does not write.
                return false;
            }
            Err(err) => {
                // Retries exhausted: RETAIN the batch — it is still in
                // `self.pending`, never dropped, and flushes before new drains
                // on the next cycle. The session keeps working (spec §2.4).
                // Hold the next attempt until the post-retry backoff
                // elapses (see `cycle`'s gate above).
                self.retry_after = Some(tokio::time::Instant::now() + RETAINED_BACKOFF);
                self.refresh_depth();
                tracing::warn!(
                    error = %err,
                    depth = self.shared.depth.load(Ordering::Acquire),
                    session = %session,
                    "BackendFlushFailed: store flush failed after {} retries; batch retained \
                     (never dropped), next attempt in {:?}, session keeps working, \
                     durability is best-effort",
                    self.params.retries,
                    RETAINED_BACKOFF,
                );
            }
        }

        true
    }

    /// Publish the observable flush stats to the shared store, so a
    /// reader in another process (e.g. `serve-web`) can render real
    /// `flush_lag_ms` / `log_depth` instead of `n/a`. Best-effort by design:
    /// publication failure must never perturb the flush path (the local
    /// stats handle is unaffected).
    ///
    /// Always after a flush attempt. Between attempts too (#11),
    /// or the row a reader sees froze at the last attempt: a retained batch
    /// waits out `RETAINED_BACKOFF` with no attempt while its lag grows, and
    /// an idle writer's lag, which #16 §3 made read under one poll, never
    /// reached the row at all. Between attempts the row is rewritten only
    /// when it has drifted from the live figures (a different depth, or a lag
    /// a second or more apart) and at most once per
    /// [`STATS_REPUBLISH_INTERVAL`], so an idle writer stops writing once its
    /// row is right and an outage costs one small upsert every few seconds.
    /// Nothing is published before the first attempt: until then the honest
    /// reading for a reader is `n/a`. Nor between attempts once degraded or
    /// over `log_max` (#11): degraded is terminal and does
    /// no further store I/O, and its lag grows for good, so the drift test
    /// would pass every time and upsert, inline in this loop, against the
    /// store whose failures degraded it.
    ///
    /// The write is [`guarded`] (#301): a panic or a timeout is logged and
    /// otherwise ignored, like a failed write.
    async fn publish_stats(&mut self, session: &SessionId, attempted: bool) {
        let fs = self.shared.stats();
        let session_stats = SessionFlushStats {
            flush_lag_ms: fs.lag.as_millis() as u64,
            log_depth: fs.depth as u64,
        };
        let now = tokio::time::Instant::now();
        if !attempted {
            if self.shared.degraded.load(Ordering::Acquire) || fs.depth > self.params.log_max {
                return;
            }
            let Some((at, published)) = self.last_published else {
                return;
            };
            let drifted = published.log_depth != session_stats.log_depth
                || published.flush_lag_ms.abs_diff(session_stats.flush_lag_ms)
                    >= STATS_REPUBLISH_LAG_DRIFT.as_millis() as u64;
            if !drifted || now.saturating_duration_since(at) < STATS_REPUBLISH_INTERVAL {
                return;
            }
        }
        self.last_published = Some((now, session_stats));
        let write = self.store.write_flush_stats(session, &session_stats);
        match guarded("write_flush_stats", write).await {
            Ok(Ok(())) => {}
            Ok(Err(err)) => tracing::trace!(
                error = %err,
                session = %session,
                "failed to publish flush stats (best-effort)"
            ),
            Err(why) => tracing::warn!(
                error = %why,
                session = %session,
                "FlushStatsWriteFailed: {why}; flush stats not published (best-effort), the \
                 flush loop carries on"
            ),
        }
    }

    /// Attempt `store.flush` with exponential backoff, up to `retries` retries
    /// after the initial attempt (total attempts = `retries` + 1). Every
    /// attempt is bounded by `FLUSH_ATTEMPT_TIMEOUT`: a hung
    /// store must not wedge the loop forever — the timeout maps into this
    /// retry path exactly like any other `Err` (retry → retain → degrade).
    /// A [`StoreError::Constraint`] is deterministic and surfaces
    /// immediately with NO backoff: the caller dead-letters the batch. So do
    /// a [`StoreError::StaleWrite`] (#293: the caller fences) and a
    /// [`StoreError::Permanent`] (#301: the caller degrades).
    async fn flush_with_retry(&mut self) -> Result<(), StoreError> {
        let mut retries_used: u32 = 0;
        let mut backoff = BACKOFF_BASE;
        loop {
            super::replay_flush::stamp_attempt(&self.graph, &mut self.pending);
            let result = flush_attempt(self.store.as_ref(), &self.pending, self.token).await;
            match result {
                Ok(()) => return Ok(()),
                Err(err) => {
                    if !err.is_retryable() {
                        // A deterministic constraint violation — no
                        // backoff, no retry; the caller dead-letters it. A
                        // stale write likewise: the caller fences (#293). A
                        // permanent error likewise: the caller degrades
                        // (#301).
                        return Err(err);
                    }
                    if retries_used >= self.params.retries {
                        return Err(err);
                    }
                    retries_used += 1;
                    tracing::debug!(
                        error = %err,
                        attempt = retries_used,
                        max_retries = self.params.retries,
                        backoff_ms = backoff.as_millis(),
                        "store flush failed; retrying with exponential backoff"
                    );
                    tokio::time::sleep(backoff).await;
                    // Writes that landed during the backoff are now part of depth.
                    self.refresh_depth();
                    // #293: no further attempt once the fence has latched.
                    if self.fenced() {
                        return Err(err);
                    }
                    backoff = next_backoff(backoff);
                }
            }
        }
    }

    /// `true` (after calling the latch) when `err` refused the flush because
    /// the session was erased (#23). `false`, without reading the
    /// store, for a task with no latch armed.
    ///
    /// The lease read is [`guarded`] (#301). A read that panics or times out
    /// is a read that failed, so the answer is `false` (not erased), as for
    /// a read that returned an error: the batch then takes the stale-write or
    /// retain arm, never lost with the task and never blocking a stop.
    async fn erased(&self, session: &SessionId, err: &StoreError) -> bool {
        let Some(latch) = &self.erased_latch else {
            return false;
        };
        let read = crate::store::erase::refused_as_erased(self.store.as_ref(), session, err);
        match guarded("read_lease", read).await {
            Ok(true) => {}
            Ok(false) => return false,
            Err(why) => {
                tracing::warn!(
                    error = %why,
                    session = %session,
                    "FlushLeaseReadFailed: {why}; treating the session as not erased, so the \
                     batch is handled as after any failed flush"
                );
                return false;
            }
        }
        latch();
        true
    }

    /// `true` once the single-writer lease has been lost: the shared
    /// fence latched, or this loop saw a stale write (#293).
    fn fenced(&self) -> bool {
        self.stale
            || self
                .fence
                .as_ref()
                .is_some_and(|f| f.load(Ordering::Acquire))
    }

    /// Latch the flush loop and its shared write fence after a stale refusal.
    fn latch_stale(&mut self) {
        self.stale = true;
        // Only the transition that sets the flag may wake the watcher here.
        // An in-serve erase can have latched it quietly while the store call
        // was in flight. Its own announcement follows the erase response.
        if let Some(fence) = &self.fence
            && !fence.swap(true, Ordering::AcqRel)
            && let Some(wake) = &self.stale_wake
        {
            wake();
        }
    }

    /// Empty `pending` (flushed, dead-lettered, dropped while degraded or
    /// fenced). The epoch watermark is deliberately kept (see `pending`), and
    /// the access gate reopens: whatever `pending` held is no longer owed.
    fn clear_pending(&mut self) {
        self.pending.mutations.clear();
        self.holds_accesses = false;
    }

    /// The store committed `pending` (#60): tell the graph which writes are
    /// durable now, then clear it. The graph's unflushed set is cleared only
    /// here, after the commit was acknowledged, so a concept is never absent
    /// from both the database and that set. A brief write lock, no I/O.
    fn commit_pending(&mut self) {
        super::replay_flush::committed(&self.graph, &self.pending);
        self.clear_pending();
    }

    /// `pending` is dropped without reaching the store (a degraded session, a
    /// lost lease; a dead letter goes through [`Self::dead_letter_pending`],
    /// which does this too): keep what it touched marked as not
    /// durable in the graph (#60), then clear it. A later successful stamp
    /// must not count these writes as committed.
    fn drop_pending(&mut self) {
        if !self.pending.mutations.is_empty() {
            super::replay_flush::discarded(&self.graph, &self.pending.mutations, false);
        }
        self.clear_pending();
    }

    /// `pending` is dead-lettered: [`Self::drop_pending`], and in the same
    /// graph write lock hold the write intents it put are noted as never
    /// durable (`Graph::note_dead_lettered_intents`, #345).
    fn dead_letter_pending(&mut self) {
        if !self.pending.mutations.is_empty() {
            super::replay_flush::discarded(&self.graph, &self.pending.mutations, true);
        }
        self.clear_pending();
    }

    /// Test hook: see `Shared::drain_pause`. The guard is taken and dropped in
    /// its own statement, never held across the `.await`.
    #[cfg(test)]
    async fn pause_after_drain(&self) {
        let pause = self.shared.drain_pause.lock().take();
        if let Some(pause) = pause {
            pause.reached.notify_one();
            pause.resume.notified().await;
            assert!(
                !pause.panic_on_resume,
                "injected flush-task panic after drain"
            );
        }
    }

    /// depth = pending batch + in-graph log (everything not yet durable).
    fn refresh_depth(&self) {
        let depth = self.pending.len() + self.graph.read().log_len();
        self.shared.depth.store(depth, Ordering::Release);
    }
}

#[cfg(all(test, feature = "store-memory"))]
mod tests {
    use super::*;
    use crate::store::memory::MemoryStore;
    use crate::store::Capabilities;
    use crate::test_util::{capture_logs, quiet_logs};
    use crate::types::{
        AgentId, CanonizationEvent, CanonizationStatus, Concept, ConceptType, GraphSnapshot,
        Interaction, InteractionSpan, NodeId, Scored, SessionId,
    };
    use async_trait::async_trait;
    use chrono::{DateTime, TimeZone, Utc};
    use std::future::Future;
    use uuid::Uuid;

    fn ts(minutes: i64) -> DateTime<Utc> {
        let base = Utc.timestamp_opt(1_752_000_000, 0).unwrap();
        base + chrono::Duration::minutes(minutes)
    }

    fn sid() -> SessionId {
        SessionId::from("flush-test-session")
    }

    fn interaction(id: u64, prev: Option<NodeId>, at_min: i64) -> Interaction {
        Interaction {
            event_time: None,
            id: NodeId(Uuid::from_u64_pair(1, id)),
            session_id: sid(),
            agent_id: AgentId::from("agent-a"),
            prompt_text: Some(format!("prompt {id}")),
            previous_id: prev,
            created_at: ts(at_min),
        }
    }

    fn concept(id: u64, origin: NodeId, content: &str) -> Concept {
        Concept {
            id: NodeId(Uuid::from_u64_pair(2, id)),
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

    fn new_graph() -> Arc<RwLock<Graph>> {
        Arc::new(RwLock::new(Graph::new(sid())))
    }

    /// First interaction: 1 mutation. Every concept: 2 mutations
    /// (UpsertNode + Derives UpsertEdge).
    fn add_interaction(g: &Arc<RwLock<Graph>>, id: u64, prev: Option<NodeId>) -> NodeId {
        let i = interaction(id, prev, 0);
        let nid = i.id;
        g.write().insert_interaction(i).unwrap();
        nid
    }

    fn add_concept(g: &Arc<RwLock<Graph>>, id: u64, origin: NodeId) -> NodeId {
        let c = concept(id, origin, &format!("concept {id}"));
        let cid = c.id;
        g.write().insert_concept(c, origin).unwrap();
        cid
    }

    /// Yield until the task has been polled past its spawn-time first tick so
    /// its interval/backoff timers are armed at the paused-clock origin.
    async fn let_task_arm() {
        tokio::task::yield_now().await;
    }

    /// Poll the runtime until `cond` (with a bounded number of yields).
    ///
    /// The condition must be **initially false** — `tokio::time::advance` fires
    /// timers but only runs the woken task once the test yields, so a condition
    /// that is already true in the pre-poll state would return before the flush
    /// task has done its work.
    async fn wait_until(mut cond: impl FnMut() -> bool) {
        for _ in 0..1_000 {
            if cond() {
                return;
            }
            tokio::task::yield_now().await;
        }
        panic!("condition not met within 1000 yields");
    }

    /// Like [`wait_until`] for async conditions (e.g. store contents).
    async fn wait_until_async<F, Fut>(mut cond: F)
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = bool>,
    {
        for _ in 0..1_000 {
            if cond().await {
                return;
            }
            tokio::task::yield_now().await;
        }
        panic!("condition not met within 1000 yields");
    }

    fn params(interval: Duration, max_batch: usize, retries: u32, log_max: usize) -> FlushParams {
        FlushParams {
            interval,
            max_batch,
            retries,
            log_max,
        }
    }

    /// What [`FlakyStore`]'s `read_lease` or `write_flush_stats` does (#301):
    /// the two store calls the flush loop makes outside `store.flush`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Aux {
        /// Delegate to the inner store.
        Answer,
        /// Unwind inside the call.
        Panic,
        /// Never return.
        Hang,
    }

    /// `GraphStore` mock: fails the first `fail_next(n)` flush calls (or
    /// `fail_forever`), then delegates to an inner store. Records flush-call
    /// count and per-call batch sizes for assertions. `read_lease` and
    /// `write_flush_stats` delegate, or panic or hang (`set_aux`).
    struct FlakyStore {
        inner: Arc<dyn GraphStore>,
        flush_calls: AtomicUsize,
        fail_remaining: AtomicUsize,
        fail_always: AtomicBool,
        batch_sizes: Mutex<Vec<usize>>,
        /// `write_flush_stats` calls, whatever their outcome.
        stats_writes: AtomicUsize,
        /// `read_lease` calls, whatever their outcome.
        lease_reads: AtomicUsize,
        lease_aux: Mutex<Aux>,
        stats_aux: Mutex<Aux>,
    }

    impl FlakyStore {
        fn new(inner: Arc<dyn GraphStore>) -> Self {
            Self {
                inner,
                flush_calls: AtomicUsize::new(0),
                fail_remaining: AtomicUsize::new(0),
                fail_always: AtomicBool::new(false),
                batch_sizes: Mutex::new(Vec::new()),
                stats_writes: AtomicUsize::new(0),
                lease_reads: AtomicUsize::new(0),
                lease_aux: Mutex::new(Aux::Answer),
                stats_aux: Mutex::new(Aux::Answer),
            }
        }

        fn stats_writes(&self) -> usize {
            self.stats_writes.load(Ordering::SeqCst)
        }

        fn lease_reads(&self) -> usize {
            self.lease_reads.load(Ordering::SeqCst)
        }

        /// How later `read_lease` and `write_flush_stats` calls behave.
        fn set_aux(&self, lease: Aux, stats: Aux) {
            *self.lease_aux.lock() = lease;
            *self.stats_aux.lock() = stats;
        }

        fn fail_next(&self, n: usize) {
            self.fail_remaining.store(n, Ordering::SeqCst);
        }

        fn fail_forever(&self) {
            self.fail_always.store(true, Ordering::SeqCst);
        }

        /// End a `fail_forever` outage: later flushes reach the inner store.
        fn recover(&self) {
            self.fail_always.store(false, Ordering::SeqCst);
            self.fail_remaining.store(0, Ordering::SeqCst);
        }

        fn flush_calls(&self) -> usize {
            self.flush_calls.load(Ordering::SeqCst)
        }

        fn batch_sizes(&self) -> Vec<usize> {
            self.batch_sizes.lock().clone()
        }

        fn should_fail(&self) -> bool {
            if self.fail_always.load(Ordering::SeqCst) {
                return true;
            }
            self.fail_remaining
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                    (n > 0).then(|| n - 1)
                })
                .is_ok()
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
            self.flush_calls.fetch_add(1, Ordering::SeqCst);
            self.batch_sizes.lock().push(batch.len());
            if self.should_fail() {
                Err(StoreError::Backend(
                    "simulated flush failure (FlakyStore)".into(),
                ))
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
            expected_contract: &crate::types::EmbeddingContract,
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
            now: DateTime<Utc>,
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
            now: DateTime<Utc>,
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
            now: DateTime<Utc>,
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

        // The published stats row reaches the inner store whether or not the
        // flushes fail, as it does on a real store whose flush is refused.
        async fn write_flush_stats(
            &self,
            session: &SessionId,
            stats: &SessionFlushStats,
        ) -> Result<(), StoreError> {
            self.stats_writes.fetch_add(1, Ordering::SeqCst);
            let aux = *self.stats_aux.lock();
            match aux {
                Aux::Answer => self.inner.write_flush_stats(session, stats).await,
                Aux::Panic => panic!("simulated write_flush_stats panic (FlakyStore)"),
                Aux::Hang => std::future::pending().await,
            }
        }

        async fn read_lease(
            &self,
            session: &SessionId,
        ) -> Result<Option<crate::store::lease::LeaseInfo>, StoreError> {
            self.lease_reads.fetch_add(1, Ordering::SeqCst);
            let aux = *self.lease_aux.lock();
            match aux {
                Aux::Answer => self.inner.read_lease(session).await,
                Aux::Panic => panic!("simulated read_lease panic (FlakyStore)"),
                Aux::Hang => std::future::pending().await,
            }
        }

        async fn read_flush_stats(
            &self,
            session: &SessionId,
        ) -> Result<Option<SessionFlushStats>, StoreError> {
            self.inner.read_flush_stats(session).await
        }
    }

    /// `GraphStore` mock: PANICS (does not return `Err`) on the first
    /// `panic_next(n)` flush calls (or `panic_forever`), then delegates to an
    /// inner store. Mirrors [`FlakyStore`]'s call/batch bookkeeping but
    /// exercises the `catch_unwind` containment path: a raw panic must not
    /// abort the spawned flush loop.
    struct PanicStore {
        inner: Arc<dyn GraphStore>,
        flush_calls: AtomicUsize,
        panic_remaining: AtomicUsize,
        panic_always: AtomicBool,
        batch_sizes: Mutex<Vec<usize>>,
    }

    impl PanicStore {
        fn new(inner: Arc<dyn GraphStore>) -> Self {
            Self {
                inner,
                flush_calls: AtomicUsize::new(0),
                panic_remaining: AtomicUsize::new(0),
                panic_always: AtomicBool::new(false),
                batch_sizes: Mutex::new(Vec::new()),
            }
        }

        fn panic_next(&self, n: usize) {
            self.panic_remaining.store(n, Ordering::SeqCst);
        }

        fn panic_forever(&self) {
            self.panic_always.store(true, Ordering::SeqCst);
        }

        fn flush_calls(&self) -> usize {
            self.flush_calls.load(Ordering::SeqCst)
        }

        fn batch_sizes(&self) -> Vec<usize> {
            self.batch_sizes.lock().clone()
        }

        fn should_panic(&self) -> bool {
            if self.panic_always.load(Ordering::SeqCst) {
                return true;
            }
            self.panic_remaining
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                    (n > 0).then(|| n - 1)
                })
                .is_ok()
        }
    }

    #[async_trait]
    impl GraphStore for PanicStore {
        async fn init_schema(&self) -> Result<(), StoreError> {
            self.inner.init_schema().await
        }

        fn capabilities(&self) -> Capabilities {
            self.inner.capabilities()
        }

        async fn flush(&self, batch: &MutationBatch, token: Option<u64>) -> Result<(), StoreError> {
            self.flush_calls.fetch_add(1, Ordering::SeqCst);
            self.batch_sizes.lock().push(batch.len());
            if self.should_panic() {
                panic!("simulated flush panic (PanicStore)");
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
            expected_contract: &crate::types::EmbeddingContract,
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
            now: DateTime<Utc>,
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
            now: DateTime<Utc>,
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
            now: DateTime<Utc>,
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

    /// `GraphStore` mock: its flush HANGS (never resolves) for the first
    /// `hang_next(n)` calls, then delegates to an inner store. A harness
    /// that mirrors the `HangingStore` (load.rs) for the flush path:
    /// a hung flush must be bounded by `FLUSH_ATTEMPT_TIMEOUT`, never wedge
    /// the loop.
    struct HungStore {
        inner: Arc<dyn GraphStore>,
        flush_calls: AtomicUsize,
        hang_remaining: AtomicUsize,
        hang_always: AtomicBool,
        batch_sizes: Mutex<Vec<usize>>,
    }

    impl HungStore {
        fn new(inner: Arc<dyn GraphStore>) -> Self {
            Self {
                inner,
                flush_calls: AtomicUsize::new(0),
                hang_remaining: AtomicUsize::new(0),
                hang_always: AtomicBool::new(false),
                batch_sizes: Mutex::new(Vec::new()),
            }
        }

        fn hang_next(&self, n: usize) {
            self.hang_remaining.store(n, Ordering::SeqCst);
        }

        fn flush_calls(&self) -> usize {
            self.flush_calls.load(Ordering::SeqCst)
        }

        fn batch_sizes(&self) -> Vec<usize> {
            self.batch_sizes.lock().clone()
        }

        fn should_hang(&self) -> bool {
            if self.hang_always.load(Ordering::SeqCst) {
                return true;
            }
            self.hang_remaining
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                    (n > 0).then(|| n - 1)
                })
                .is_ok()
        }
    }

    #[async_trait]
    impl GraphStore for HungStore {
        async fn init_schema(&self) -> Result<(), StoreError> {
            self.inner.init_schema().await
        }

        fn capabilities(&self) -> Capabilities {
            self.inner.capabilities()
        }

        async fn flush(&self, batch: &MutationBatch, token: Option<u64>) -> Result<(), StoreError> {
            self.flush_calls.fetch_add(1, Ordering::SeqCst);
            self.batch_sizes.lock().push(batch.len());
            if self.should_hang() {
                // Never resolve — the flush-loop attempt timeout must bound
                // this; the pending future is dropped on timeout.
                std::future::pending().await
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
            expected_contract: &crate::types::EmbeddingContract,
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
            now: DateTime<Utc>,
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
            now: DateTime<Utc>,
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
            now: DateTime<Utc>,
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

    /// `GraphStore` mock: flush ALWAYS fails, by default with a deterministic
    /// constraint violation; [`ConstraintStore::refusing`] picks
    /// the error. Records call/batch bookkeeping like [`FlakyStore`].
    struct ConstraintStore {
        inner: Arc<dyn GraphStore>,
        flush_calls: AtomicUsize,
        batch_sizes: Mutex<Vec<usize>>,
        /// Which attempts to refuse, indexed from the first call.
        refuses: fn(usize) -> bool,
        /// The error every refused flush returns.
        refusal: Box<dyn Fn() -> StoreError + Send + Sync>,
        /// `write_flush_stats` calls (they succeed and store nothing).
        stats_writes: AtomicUsize,
    }

    impl ConstraintStore {
        fn new(inner: Arc<dyn GraphStore>) -> Self {
            Self {
                inner,
                flush_calls: AtomicUsize::new(0),
                batch_sizes: Mutex::new(Vec::new()),
                refuses: |_| true,
                refusal: Box::new(|| StoreError::Constraint("23505".into())),
                stats_writes: AtomicUsize::new(0),
            }
        }

        /// Refuse every flush with `refusal()` instead (#301).
        fn refusing(
            inner: Arc<dyn GraphStore>,
            refusal: impl Fn() -> StoreError + Send + Sync + 'static,
        ) -> Self {
            Self {
                refusal: Box::new(refusal),
                ..Self::new(inner)
            }
        }

        fn only_first(inner: Arc<dyn GraphStore>) -> Self {
            Self {
                refuses: |call| call == 0,
                ..Self::new(inner)
            }
        }

        fn flush_calls(&self) -> usize {
            self.flush_calls.load(Ordering::SeqCst)
        }
    }
    #[async_trait]
    impl GraphStore for ConstraintStore {
        async fn init_schema(&self) -> Result<(), StoreError> {
            self.inner.init_schema().await
        }

        fn capabilities(&self) -> Capabilities {
            self.inner.capabilities()
        }

        async fn flush(
            &self,
            batch: &MutationBatch,
            _token: Option<u64>,
        ) -> Result<(), StoreError> {
            let call = self.flush_calls.fetch_add(1, Ordering::SeqCst);
            self.batch_sizes.lock().push(batch.len());
            if !(self.refuses)(call) {
                return self.inner.flush(batch, _token).await;
            }
            Err((self.refusal)())
        }

        async fn write_flush_stats(
            &self,
            _session: &SessionId,
            _stats: &SessionFlushStats,
        ) -> Result<(), StoreError> {
            self.stats_writes.fetch_add(1, Ordering::SeqCst);
            Ok(())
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
            expected_contract: &crate::types::EmbeddingContract,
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
            now: DateTime<Utc>,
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
            now: DateTime<Utc>,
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
            now: DateTime<Utc>,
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

    #[tokio::test(start_paused = true)]
    async fn flushes_on_interval_tick() {
        let store: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 3, 1_000),
        );
        let _handle = task.spawn();
        let_task_arm().await;

        assert_eq!(task.stats().depth, 0);

        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid); // 3 mutations total
        assert_eq!(graph.read().log_len(), 3);

        // First poll drains the log into the pending batch (still below max_batch).
        tokio::time::advance(Duration::from_millis(100)).await;
        wait_until(|| graph.read().log_len() == 0).await;
        assert_eq!(task.stats().depth, 3);
        assert!(
            store.load_session(&sid()).await.is_err(),
            "nothing flushed yet"
        );
        assert_eq!(
            graph.read().unflushed_len(),
            1,
            "#60: drained is not durable; the concept stays unflushed"
        );

        // Interval tick delivers the batch.
        tokio::time::advance(Duration::from_millis(900)).await;
        wait_until(|| task.stats().depth == 0).await;
        assert_eq!(
            graph.read().unflushed_len(),
            0,
            "#60: the committed batch cleared the unflushed set"
        );

        let snap = store.load_session(&sid()).await.unwrap();
        assert_eq!(snap.interactions.len(), 1);
        assert_eq!(snap.concepts.len(), 1);
        assert_eq!(snap.edges.len(), 1); // Derives edge
        assert_eq!(task.stats().depth, 0);
        assert!(
            task.stats().lag < Duration::from_millis(50),
            "lag reset after success"
        );
        assert!(!task.degraded());
    }

    /// The drain and the depth that counts it are one step for a reader that
    /// takes the graph lock (as `Memory::stats` does): paused right after the
    /// drain, before the cycle's own refresh, the log reads empty and
    /// `depth` must already hold the drained mutations. It used to hold the
    /// previous poll's figure there, so `log_depth + flush_depth` read 0 for a
    /// session with 3 mutations not yet durable.
    #[tokio::test(start_paused = true)]
    async fn depth_counts_a_drain_before_the_graph_lock_drops() {
        let store: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store,
            params(Duration::from_secs(3_600), 100, 3, 1_000),
        );
        let reached = Arc::new(tokio::sync::Notify::new());
        let resume = Arc::new(tokio::sync::Notify::new());
        let _handle = task.spawn();
        let_task_arm().await;
        // What `Memory::stats` reports: the log length and the flush depth,
        // both read under one graph read lock.
        let observe = || {
            let g = graph.read();
            let fs = task.stats();
            (g.log_len(), fs.depth)
        };
        assert_eq!(observe(), (0, 0));

        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid); // 3 mutations, after the last refresh
        let (log, depth) = observe();
        assert_eq!(log, 3);
        assert!(log + depth >= 3 && log.max(depth) == 3, "{log} + {depth}");

        task.pause_next_drain(reached.clone(), resume.clone(), false);
        tokio::time::advance(POLL_QUANTUM).await;
        reached.notified().await;
        let (log, depth) = observe();
        assert_eq!(log, 0, "the poll drained the log into pending");
        assert_eq!(
            depth, 3,
            "the drained mutations are counted before the graph lock drops"
        );

        resume.notify_one();
        wait_until(|| task.stats().depth == 3 && graph.read().log_len() == 0).await;
        let (log, depth) = observe();
        assert_eq!((log, depth), (0, 3), "early poll: below max_batch, held");
    }

    /// The writer's `FlushTask` publishes its flush stats into the
    /// shared store after each completed flush cycle, so a reader in another
    /// process can render real `flush_lag_ms` / `log_depth` instead of `n/a`.
    #[tokio::test(start_paused = true)]
    async fn writer_publishes_flush_stats_into_shared_store() {
        let store: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 3, 1_000),
        );
        let handle = task.spawn();
        let_task_arm().await;

        // Nothing flushed yet → nothing published → honest `None` (n/a).
        assert_eq!(store.read_flush_stats(&sid()).await.unwrap(), None);

        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid); // 3 mutations total
        tokio::time::advance(Duration::from_millis(100)).await;
        wait_until(|| graph.read().log_len() == 0).await;

        // Interval tick flushes; the loop publishes the resulting stats.
        tokio::time::advance(Duration::from_millis(900)).await;
        wait_until(|| task.stats().depth == 0).await;

        let published = store
            .read_flush_stats(&sid())
            .await
            .unwrap()
            .expect("writer published flush stats into the shared store");
        assert_eq!(
            published.log_depth, 0,
            "depth is the in-graph log after a clean flush"
        );
        assert!(
            published.flush_lag_ms < 100,
            "lag reset just after a successful flush: {published:?}"
        );

        handle.abort();
    }

    /// Once the single-writer-lease fence is latched, the loop stops
    /// flushing and DROPS its not-yet-durable `pending` rather than write it —
    /// so a handle that lost its lease cannot overwrite the new holder's rows.
    ///
    /// #293: `max_batch` equals the three mutations, so the poll that wakes
    /// the loop after the fence latched would flush them early if the fence
    /// were checked only at the top of the loop, before the wait. It is
    /// re-checked after the drain, so nothing reaches the store. Mirrors
    /// `Flush.fence_before_due_tick_fixed` (before the fix,
    /// `Flush.flush_after_fence_latched` and its `max_batch = 3` example).
    #[tokio::test(start_paused = true)]
    async fn a_fenced_loop_stops_flushing_and_drops_pending() {
        let store: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let graph = new_graph();
        let fence = Arc::new(AtomicBool::new(false));
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 3, 3, 1_000),
        )
        .with_fence(fence.clone());
        let handle = task.spawn();
        let_task_arm().await;

        // Three not-yet-durable mutations sit in the graph log: a full batch.
        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid); // 3 mutations total
        assert_eq!(graph.read().log_len(), 3);

        // Lose the lease while the loop waits, BEFORE any flush.
        fence.store(true, Ordering::Release);

        // One POLL_QUANTUM later the loop wakes and drains into `pending`; the
        // fence re-check after the drain stops the cycle before its early
        // flush, and the loop drops `pending` and breaks. Drive to completion.
        tokio::time::advance(Duration::from_millis(100)).await;
        handle.await.expect("fenced loop exits");

        assert_eq!(task.stats().depth, 0, "pending dropped, log drained");
        assert!(
            store.load_session(&sid()).await.is_err(),
            "a fenced loop must NEVER flush — the new holder owns the session now"
        );
        assert!(!task.degraded(), "fenced is not the same as degraded");
    }

    /// #293: a `StaleWrite` is terminal for the flush loop. The store refused
    /// the flush because the lease moved on to a newer token, which this
    /// writer's token can never catch up with, so the loop latches the
    /// lease-lost fence and drops `pending` exactly as the fence does. It is
    /// not retained and re-sent every `RETAINED_BACKOFF` until the heartbeat
    /// notices (which, before the heartbeat fix, it never did after a re-take).
    ///
    /// Mirrors `Flush.stale_write_never_resent` and
    /// `Flush.stale_write_dropped_fixed` (before the fix,
    /// `Flush.stale_write_retained`).
    #[tokio::test(start_paused = true)]
    async fn a_stale_write_fences_the_loop_and_is_never_resent() {
        let inner = Arc::new(MemoryStore::new());
        let ttl = Duration::from_secs(45);
        let a = crate::store::lease::LeaseHolder::for_this_process(&AgentId::from("agent-a"));
        let b = crate::store::lease::LeaseHolder::for_this_process(&AgentId::from("agent-b"));
        let crate::store::lease::LeaseOutcome::Acquired(mine) =
            inner.acquire_lease(&sid(), &a, ttl).await.unwrap()
        else {
            panic!("agent-a takes the lease first");
        };
        // The lease moves on: released (or overridden), then taken by b at a
        // newer token.
        inner.release_lease(&sid(), &a).await.unwrap();
        assert!(inner
            .acquire_lease(&sid(), &b, ttl)
            .await
            .unwrap()
            .is_acquired());

        let flaky = Arc::new(FlakyStore::new(inner.clone()));
        let store: Arc<dyn GraphStore> = flaky.clone();
        let graph = new_graph();
        let fence = Arc::new(AtomicBool::new(false));
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 3, 1_000),
        )
        .with_fence(fence.clone())
        .with_token(mine.token);
        let handle = task.spawn();
        let_task_arm().await;

        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid);

        // The first tick flushes with agent-a's token, and the store refuses it.
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| flaky.flush_calls() == 1).await;

        // Long past `RETAINED_BACKOFF`: nothing is ever sent again.
        for _ in 0..30 {
            tokio::time::advance(Duration::from_secs(1)).await;
            for _ in 0..20 {
                tokio::task::yield_now().await;
            }
        }
        assert_eq!(
            flaky.flush_calls(),
            1,
            "a stale write must never be re-sent: the token cannot catch up"
        );
        assert!(
            fence.load(Ordering::Acquire),
            "a stale write latches the lease-lost fence, so the handle refuses writes too"
        );
        assert!(
            handle.is_finished(),
            "the loop stops, as on any fenced iteration"
        );
        assert_eq!(task.stats().depth, 0, "pending dropped, not retained");
        assert_eq!(
            task.stats().dead_lettered,
            0,
            "a fenced drop, not a dead letter"
        );
        assert!(!task.degraded(), "fenced is not the same as degraded");
        assert!(
            inner.load_session(&sid()).await.is_err(),
            "nothing of agent-a's reached the store"
        );
    }

    /// #293: a stop that ends the wait after the fence latched drops the
    /// tail rather than hand it back to the graph log for `close`'s final
    /// flush, which would be the write to a session this process no longer
    /// owns. Mirrors `Flush.stop_drops_fenced` (before the fix,
    /// `Flush.stop_requeues`).
    #[tokio::test(start_paused = true)]
    async fn a_stop_after_the_fence_drops_the_tail() {
        let flaky = Arc::new(FlakyStore::new(Arc::new(MemoryStore::new())));
        flaky.fail_forever();
        let store: Arc<dyn GraphStore> = flaky.clone();
        let graph = new_graph();
        let fence = Arc::new(AtomicBool::new(false));
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 0, 1_000),
        )
        .with_fence(fence.clone());
        let handle = task.spawn();
        let_task_arm().await;

        // A batch fails and is retained in `pending`.
        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid);
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| flaky.flush_calls() == 1).await;
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
        assert_eq!(task.stats().depth, 3, "the batch is retained");

        // The fence latches while the loop waits, and a stop arrives with it.
        fence.store(true, Ordering::Release);
        task.stop();
        handle.await.expect("the loop exits");

        assert_eq!(
            graph.read().log_len(),
            0,
            "a fenced tail is dropped, not handed back for close's final flush"
        );
        assert_eq!(task.stats().depth, 0);
        assert_eq!(flaky.flush_calls(), 1, "nothing flushed after the fence");
    }

    /// #293: a fence latched during a retry's backoff sleep ends the ladder:
    /// no further attempt is issued once the fence is latched. The Lean model
    /// latches the fence only between wake-ups, so this is the Rust side of
    /// `Flush.no_flush_after_fence_fixed` inside one ladder.
    #[tokio::test(start_paused = true)]
    async fn a_fence_latched_during_a_backoff_ends_the_ladder() {
        let flaky = Arc::new(FlakyStore::new(Arc::new(MemoryStore::new())));
        flaky.fail_forever();
        let store: Arc<dyn GraphStore> = flaky.clone();
        let graph = new_graph();
        let fence = Arc::new(AtomicBool::new(false));
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 5, 1_000),
        )
        .with_fence(fence.clone());
        let handle = task.spawn();
        let_task_arm().await;

        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid);
        // The first attempt fails; the ladder sleeps `BACKOFF_BASE`.
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| flaky.flush_calls() == 1).await;

        // The fence latches during the backoff.
        fence.store(true, Ordering::Release);
        for _ in 0..20 {
            tokio::time::advance(Duration::from_secs(1)).await;
            for _ in 0..20 {
                tokio::task::yield_now().await;
            }
        }
        assert_eq!(
            flaky.flush_calls(),
            1,
            "no attempt is issued once the fence is latched"
        );
        assert!(handle.is_finished(), "the fenced loop stops");
        assert_eq!(task.stats().depth, 0, "and drops its tail");
    }

    #[tokio::test(start_paused = true)]
    async fn max_batch_forces_early_flush() {
        let store: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 3, 0, 1_000),
        );
        let _handle = task.spawn();
        let_task_arm().await;

        // 3 mutations == max_batch; flushed at the first poll, well before the 1s tick.
        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid);
        tokio::time::advance(Duration::from_millis(100)).await;
        wait_until_async(|| async { store.load_session(&sid()).await.is_ok() }).await;

        let snap = store.load_session(&sid()).await.unwrap();
        assert_eq!(snap.interactions.len(), 1);
        assert_eq!(snap.concepts.len(), 1);
        assert_eq!(task.stats().depth, 0);

        // A burst larger than max_batch is delivered whole — max_batch is a
        // trigger, not a cap.
        let _iid2 = add_interaction(&graph, 2, Some(iid)); // UpsertNode + Temporal edge
        add_concept(&graph, 2, _iid2); // UpsertNode + Derives edge
        assert_eq!(graph.read().log_len(), 4);
        tokio::time::advance(Duration::from_millis(100)).await;
        wait_until_async(|| async {
            store.load_session(&sid()).await.is_ok()
                && store.load_session(&sid()).await.unwrap().interactions.len() == 2
        })
        .await;

        let snap = store.load_session(&sid()).await.unwrap();
        assert_eq!(snap.interactions.len(), 2);
        assert_eq!(snap.concepts.len(), 2);
        assert_eq!(snap.edges.len(), 3); // Derives x2 + Temporal
    }

    #[tokio::test(start_paused = true)]
    async fn failing_then_recovering_store_keeps_session_alive() {
        let inner: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let store = Arc::new(FlakyStore::new(inner));
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 3, 1_000),
        );
        let _handle = task.spawn();
        let_task_arm().await;

        store.fail_next(3);
        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid); // 3 mutations

        // Tick: first attempt fails; backoff 100ms begins.
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| store.flush_calls() >= 1).await;
        assert_eq!(store.flush_calls(), 1);
        assert_eq!(task.stats().depth, 3);
        assert!(
            store.load_session(&sid()).await.is_err(),
            "nothing landed yet"
        );

        // Session uninterrupted: the graph accepts writes while the store is down.
        let _iid2 = add_interaction(&graph, 2, Some(iid));
        assert_eq!(graph.read().log_len(), 2);
        assert!(!task.degraded());

        // Backoff retries: 100ms, 200ms, 400ms; attempts 2 and 3 fail, attempt 4 lands.
        tokio::time::advance(Duration::from_millis(100)).await;
        wait_until(|| store.flush_calls() >= 2).await;
        assert_eq!(store.flush_calls(), 2);
        // depth = retained batch (3) + writes during the outage (2).
        assert_eq!(task.stats().depth, 5);

        tokio::time::advance(Duration::from_millis(200)).await;
        wait_until(|| store.flush_calls() >= 3).await;
        assert_eq!(store.flush_calls(), 3);

        tokio::time::advance(Duration::from_millis(400)).await;
        wait_until(|| store.flush_calls() >= 4).await;
        assert_eq!(store.flush_calls(), 4);

        // Original batch landed; only the outage-period writes remain pending.
        let snap = store.load_session(&sid()).await.unwrap();
        assert_eq!(snap.interactions.len(), 1);
        assert_eq!(snap.concepts.len(), 1);
        assert_eq!(task.stats().depth, 2);
        // The success made durable what the tick drained 700 ms ago, and the
        // outage-period writes landed after that drain, so the lag counts
        // from the drain (#11). This asserted a reset to zero
        // before, which under-reported the age of those two pending writes.
        assert_eq!(task.stats().lag, Duration::from_millis(700));

        // Next tick catches the session up completely.
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| task.stats().depth == 0).await;
        let snap = store.load_session(&sid()).await.unwrap();
        assert_eq!(snap.interactions.len(), 2);
        assert_eq!(snap.concepts.len(), 1);
        assert_eq!(snap.edges.len(), 2); // Derives + Temporal
        assert_eq!(store.batch_sizes(), vec![3, 3, 3, 3, 2]);
    }

    #[tokio::test(start_paused = true)]
    async fn degrades_past_log_max_and_stops_flushing() {
        let (logs, _guard) = capture_logs(tracing::Level::WARN);

        let inner: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let store = Arc::new(FlakyStore::new(inner));
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 1, 4),
        );
        let _handle = task.spawn();
        let_task_arm().await;

        store.fail_forever();
        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid); // 3 mutations

        // Tick: attempt 1 fails, one retry scheduled.
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| store.flush_calls() >= 1).await;
        assert_eq!(store.flush_calls(), 1);
        assert!(!task.degraded());

        // Retry fails too; retries exhausted -> batch retained, warning raised.
        tokio::time::advance(Duration::from_millis(100)).await;
        wait_until(|| store.flush_calls() >= 2).await;
        assert_eq!(store.flush_calls(), 2);
        assert_eq!(task.stats().depth, 3);
        assert!(!task.degraded());

        // More writes push pending past log_max=4: degrade, stop flushing.
        add_concept(&graph, 2, iid); // 2 more mutations -> pending 5
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| task.degraded()).await;
        assert!(task.degraded());
        assert_eq!(store.flush_calls(), 2, "no flush attempt once degraded");

        // Post-degrade the drained batch is DROPPED (spec §2.3
        // "none = pure RAM") — pending is cleared every cycle, so depth
        // tracks the in-graph log only (which drains to zero). The old
        // contract retained every mutation for the session's remaining life
        // (unbounded RAM growth).
        tokio::time::advance(Duration::from_millis(100)).await;
        wait_until(|| task.stats().depth == 0).await;
        assert_eq!(task.stats().depth, 0, "pending cleared post-degrade");
        assert_eq!(graph.read().log_len(), 0, "log drained post-degrade");

        // Still degrading, still no I/O; new writes drain and drop every
        // cycle — depth never accumulates the backlog.
        add_concept(&graph, 3, iid);
        tokio::time::advance(Duration::from_secs(1)).await;
        assert_eq!(store.flush_calls(), 2);
        wait_until(|| task.stats().depth == 0).await;
        assert_eq!(task.stats().depth, 0);
        assert!(task.degraded());

        let out = logs.contents();
        assert!(out.contains("BackendFlushFailed"), "warn missing: {out}");
        assert!(out.contains("FlushDegraded"), "error missing: {out}");
        assert!(out.contains("ERROR"), "error level missing: {out}");
    }

    #[tokio::test(start_paused = true)]
    async fn stats_depth_and_lag_across_success_and_failure() {
        // This test reaches the shared BackendFlushFailed warn; keep its
        // callsite from registering `never` (see `test_util::quiet_logs`).
        let _callsites = quiet_logs();

        let inner: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let store = Arc::new(FlakyStore::new(inner));
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 1, 1_000),
        );
        let _handle = task.spawn();
        let_task_arm().await;

        assert_eq!(
            task.stats(),
            FlushStats {
                lag: Duration::ZERO,
                depth: 0,
                dead_lettered: 0,
            }
        );

        store.fail_next(2);
        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid); // 3 mutations

        // Poll drains the log; depth visible, lag grows with virtual time.
        tokio::time::advance(Duration::from_millis(100)).await;
        wait_until(|| task.stats().depth == 3).await;
        assert_eq!(task.stats().lag, Duration::from_millis(100));

        // Tick: attempt 1 fails (no success yet).
        tokio::time::advance(Duration::from_millis(900)).await;
        wait_until(|| store.flush_calls() >= 1).await;
        assert_eq!(task.stats().lag, Duration::from_secs(1));
        assert_eq!(task.stats().depth, 3);

        // Retry fails; batch retained.
        tokio::time::advance(Duration::from_millis(100)).await;
        wait_until(|| store.flush_calls() >= 2).await;
        assert_eq!(task.stats().lag, Duration::from_millis(1_100));
        assert_eq!(task.stats().depth, 3);

        // New writes while the batch is retained: depth = log + retained.
        add_concept(&graph, 2, iid); // 2 more mutations
        tokio::time::advance(Duration::from_millis(100)).await;
        wait_until(|| task.stats().depth == 5).await;
        assert_eq!(task.stats().depth, 5);
        assert_eq!(task.stats().lag, Duration::from_millis(1_200));

        // Store recovers: the retained batch held for RETAINED_BACKOFF (the
        // next tick after retry_after elapses re-enters the sequence and
        // lands the whole pending batch); lag resets.
        tokio::time::advance(Duration::from_secs(10)).await;
        wait_until(|| store.flush_calls() >= 3).await;
        wait_until(|| task.stats().depth == 0).await;
        assert_eq!(task.stats().depth, 0);
        assert!(
            task.stats().lag < Duration::from_millis(50),
            "lag reset after success"
        );

        let snap = store.load_session(&sid()).await.unwrap();
        assert_eq!(snap.interactions.len(), 1);
        assert_eq!(snap.concepts.len(), 2);
        assert_eq!(snap.edges.len(), 2); // Derives x2

        // Idle: depth stays 0, and so does the lag beyond one poll — the
        // store is caught up, so there is nothing for it to bound (#16 §3;
        // this asserted 500 ms of idle lag before).
        tokio::time::advance(Duration::from_millis(500)).await;
        assert_eq!(task.stats().depth, 0);
        wait_until(|| task.stats().lag <= POLL_QUANTUM).await;
    }

    /// **#16 §3: an idle writer's lag stays within one poll.** `flush_lag_ms`
    /// was "time since the last successful flush", which grows with idle
    /// time while nothing is pending: the dogfood rigs read 13.7 minutes,
    /// 12.1 hours and 48 hours with `log_depth` 0 in every one of 5,915
    /// snapshots, so the durability bound looked alarming exactly when there
    /// was nothing to lose. Lag is now the time since the store was last
    /// caught up, and a poll that finds nothing pending is caught up.
    #[tokio::test(start_paused = true)]
    async fn an_idle_writers_lag_stays_within_one_poll() {
        let store: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 1, 1_000),
        );
        let _handle = task.spawn();
        let_task_arm().await;

        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid);
        tokio::time::advance(Duration::from_secs(1)).await;
        // The tick flushes the three mutations; lag resets on that success.
        wait_until(|| task.stats().lag < Duration::from_millis(50)).await;

        // An hour of idle time, a poll at a time as the loop sees it.
        for _ in 0..36_000 {
            tokio::time::advance(POLL_QUANTUM).await;
            tokio::task::yield_now().await;
        }
        let stats = task.stats();
        assert_eq!(stats.depth, 0);
        assert!(
            stats.lag <= POLL_QUANTUM,
            "nothing is pending, so the store is caught up and the lag is at most one poll, \
             not an hour: {stats:?}"
        );
    }

    /// **#11: the lag bounds the age of what a crash would lose,
    /// even across a slow or retried flush.** A flush makes durable what was
    /// drained when it started, not what landed while it ran. The store was
    /// marked caught up at the flush's END, so a write landing during a
    /// retried flush was already older than the lag reported once the store
    /// then stopped taking writes.
    #[tokio::test(start_paused = true)]
    async fn the_lag_covers_a_write_that_landed_during_a_retried_flush() {
        let _callsites = quiet_logs();

        let inner: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let store = Arc::new(FlakyStore::new(inner));
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 1, 1_000),
        );
        let _handle = task.spawn();
        let_task_arm().await;

        // Batch A, drained by the 100 ms poll and flushed at the 1 s tick,
        // whose first attempt fails: the retry runs BACKOFF_BASE later.
        store.fail_next(1);
        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid);
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| store.flush_calls() >= 1).await;

        // Write B lands while the retry is backing off: not in that flush.
        tokio::time::advance(BACKOFF_BASE / 2).await;
        add_concept(&graph, 2, iid);
        let b_landed = tokio::time::Instant::now();
        tokio::time::advance(BACKOFF_BASE / 2).await;
        wait_until(|| store.flush_calls() >= 2).await;

        // The store stops taking writes, so B is what a crash would lose.
        store.fail_forever();
        tokio::time::advance(Duration::from_millis(900)).await;
        wait_until(|| store.flush_calls() >= 3).await;
        tokio::time::advance(BACKOFF_BASE).await;
        wait_until(|| store.flush_calls() >= 4).await;
        tokio::time::advance(Duration::from_secs(3)).await;
        tokio::task::yield_now().await;
        let stats = task.stats();
        assert_eq!(stats.depth, 2, "B is pending: {stats:?}");
        let b_age = b_landed.elapsed();
        assert!(
            stats.lag >= b_age,
            "lag {:?} must bound B's age {b_age:?}: the retried flush made durable what was \
             drained when the tick fired, not what landed while it backed off",
            stats.lag
        );
    }

    /// **#11: the published stats row keeps up between flush
    /// attempts.** A reader in another process (`serve-web`, `lambo stats`)
    /// sees only the row the writer publishes, and the row was published
    /// only after a flush attempt. A retained batch waits out
    /// `RETAINED_BACKOFF` with no attempt, so the row stayed frozen at the
    /// lag of the last failure while the real lag grew ten seconds, and an
    /// idle writer's corrected lag (#16 §3) never reached the row at all.
    #[tokio::test(start_paused = true)]
    async fn the_published_stats_row_keeps_up_while_a_retained_batch_waits() {
        let _callsites = quiet_logs();

        let inner: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let store = Arc::new(FlakyStore::new(inner));
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 1, 1_000),
        );
        let _handle = task.spawn();
        let_task_arm().await;

        store.fail_forever();
        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid); // 3 mutations
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| store.flush_calls() >= 1).await;
        tokio::time::advance(BACKOFF_BASE).await;
        wait_until(|| store.flush_calls() >= 2).await; // retained

        // Most of the RETAINED_BACKOFF hold, a poll at a time.
        for _ in 0..80 {
            tokio::time::advance(POLL_QUANTUM).await;
            tokio::task::yield_now().await;
        }
        assert_eq!(store.flush_calls(), 2, "no attempt during the hold");
        let live = task.stats();
        let published = store
            .read_flush_stats(&sid())
            .await
            .unwrap()
            .expect("the failed attempt published a row");
        assert_eq!(published.log_depth, 3);
        let gap = live.lag.as_millis() as u64 - published.flush_lag_ms;
        assert!(
            gap <= STATS_REPUBLISH_INTERVAL.as_millis() as u64,
            "the row a reader sees ({} ms) must not trail the live lag ({:?}) by more than \
             one republish interval",
            published.flush_lag_ms,
            live.lag
        );

        // The store recovers; once caught up, an idle writer's row reads
        // what the writer itself reads.
        store.recover();
        for _ in 0..200 {
            tokio::time::advance(POLL_QUANTUM).await;
            tokio::task::yield_now().await;
        }
        assert_eq!(task.stats().depth, 0);
        let published = store.read_flush_stats(&sid()).await.unwrap().unwrap();
        assert_eq!(published.log_depth, 0);
        assert!(
            published.flush_lag_ms <= POLL_QUANTUM.as_millis() as u64,
            "{published:?}"
        );
    }

    /// **#11: a degraded session does not republish its
    /// stats row between attempts.** Degraded (`durability = "none"`) is
    /// terminal and makes no further store I/O, but its lag grows for good,
    /// so the between-attempts republish found the row drifted every time and
    /// upserted it every [`STATS_REPUBLISH_INTERVAL`], inline in the flush
    /// loop, against the store whose failures degraded it.
    #[tokio::test(start_paused = true)]
    async fn a_degraded_session_does_not_republish_its_stats_row() {
        let _callsites = quiet_logs();

        let inner: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let store = Arc::new(FlakyStore::new(inner));
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 1, 4),
        );
        let _handle = task.spawn();
        let_task_arm().await;

        store.fail_forever();
        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid); // 3 mutations
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| store.flush_calls() >= 1).await;
        tokio::time::advance(BACKOFF_BASE).await;
        wait_until(|| store.flush_calls() >= 2).await; // retained
        add_concept(&graph, 2, iid); // past log_max = 4
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| task.degraded()).await;

        // Let the degrade cycle publish what it publishes, then count.
        for _ in 0..10 {
            tokio::time::advance(POLL_QUANTUM).await;
            tokio::task::yield_now().await;
        }
        let before = store.stats_writes();
        // Several republish intervals, a poll at a time.
        let polls = 4 * STATS_REPUBLISH_INTERVAL.as_millis() / POLL_QUANTUM.as_millis();
        for _ in 0..polls {
            tokio::time::advance(POLL_QUANTUM).await;
            tokio::task::yield_now().await;
        }
        assert!(task.degraded());
        assert_eq!(store.flush_calls(), 2, "no flush attempt once degraded");
        assert_eq!(
            store.stats_writes(),
            before,
            "a degraded session rewrote its stats row between attempts"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn retained_batch_and_new_drains_flush_together_in_order() {
        // This test reaches the shared BackendFlushFailed warn; keep its
        // callsite from registering `never` (see `test_util::quiet_logs`).
        let _callsites = quiet_logs();

        let inner: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let store = Arc::new(FlakyStore::new(inner));
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 1, 1_000),
        );
        let _handle = task.spawn();
        let_task_arm().await;

        store.fail_next(2); // attempts 1 and 2 fail -> batch retained
        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid); // 3 mutations

        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| store.flush_calls() >= 1).await; // attempt 1 fails
        tokio::time::advance(Duration::from_millis(100)).await;
        wait_until(|| store.flush_calls() >= 2).await; // retry fails -> retained
        assert_eq!(task.stats().depth, 3);

        // New writes land while the batch is retained.
        let _iid2 = add_interaction(&graph, 2, Some(iid)); // 2 mutations
        assert_eq!(graph.read().log_len(), 2);

        // After the post-retry hold elapses, the next tick re-enters the
        // sequence: drained(2) appended AFTER retained(3) -> one ordered batch
        // of 5. (11s from the retain point: 10s hold + 1s to the next tick.)
        tokio::time::advance(Duration::from_secs(11)).await;
        wait_until(|| task.stats().depth == 0).await;
        assert_eq!(store.batch_sizes(), vec![3, 3, 5]);

        let snap = store.load_session(&sid()).await.unwrap();
        assert_eq!(snap.interactions.len(), 2);
        assert_eq!(snap.concepts.len(), 1);
        assert_eq!(snap.edges.len(), 2); // Derives + Temporal
        assert_eq!(task.stats().depth, 0);
    }

    /// Issue #30: read traffic during a store outage must neither grow the
    /// not-yet-durable backlog nor degrade the session, and no count is lost
    /// once the store comes back.
    ///
    /// 20 concepts, every one read once a second for 200 seconds of outage,
    /// against `log_max = 100`. Reads used to append one log entry per touched
    /// concept per apply: 4,000 entries, degraded after five seconds. Now the
    /// counts live in the graph's per-concept dirty set and `pending` holds at
    /// most one access drain, so depth never exceeds the concept count.
    #[tokio::test(start_paused = true)]
    async fn read_traffic_during_an_outage_neither_grows_the_backlog_nor_degrades() {
        let _callsites = quiet_logs();
        let inner: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let store = Arc::new(FlakyStore::new(inner));
        let graph = new_graph();
        let iid = add_interaction(&graph, 1, None);
        let ids: Vec<NodeId> = (1..=20).map(|k| add_concept(&graph, k, iid)).collect();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 10_000, 1, 100),
        );
        let _handle = task.spawn();
        let_task_arm().await;
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| store.flush_calls() >= 1).await;
        wait_until(|| task.stats().depth == 0).await;

        store.fail_forever();
        let reads = 200;
        let mut max_depth = 0;
        for round in 0..reads {
            let batch: Vec<_> = ids.iter().map(|&id| (id, 1, ts(round))).collect();
            graph.write().record_accesses(&batch);
            tokio::time::advance(Duration::from_secs(1)).await;
            for _ in 0..20 {
                tokio::task::yield_now().await;
            }
            let depth = task.stats().depth;
            max_depth = max_depth.max(depth);
            assert!(
                depth <= ids.len(),
                "round {round}: reads grew the backlog to {depth}"
            );
            assert!(
                !task.degraded(),
                "round {round}: reads alone degraded the session"
            );
            assert!(graph.read().pending_accesses() <= ids.len());
        }
        assert!(
            store.flush_calls() > 2,
            "the outage was real: attempts kept failing"
        );
        assert_eq!(max_depth, ids.len(), "one access drain was held, no more");

        // Recovery: the held drain lands, the dirty set follows, nothing lost.
        store.recover();
        for _ in 0..30 {
            tokio::time::advance(Duration::from_secs(1)).await;
            for _ in 0..20 {
                tokio::task::yield_now().await;
            }
        }
        assert_eq!(task.stats().depth, 0);
        assert_eq!(graph.read().pending_accesses(), 0);
        assert!(!task.degraded());
        let snap = store.load_session(&sid()).await.unwrap();
        assert_eq!(snap.concepts.len(), ids.len());
        for c in &snap.concepts {
            assert_eq!(
                (c.access_count, c.last_accessed),
                (reads as i32, Some(ts(reads - 1))),
                "{}: every read counted once the store recovered",
                c.content
            );
        }
    }

    /// Issue #30: an access drain never takes more than half of `log_max`, so
    /// reads alone cannot push a healthy session to the degrade bound even
    /// with more touched concepts than the bound; the rest drain on later
    /// cycles, one held drain at a time.
    #[tokio::test(start_paused = true)]
    async fn an_access_drain_is_capped_at_half_the_log_bound() {
        /// Flush sizes of the access traffic for 30 freshly read concepts.
        async fn access_flushes(log_max: usize) -> Vec<usize> {
            let store = Arc::new(FlakyStore::new(Arc::new(MemoryStore::new())));
            let graph = new_graph();
            let iid = add_interaction(&graph, 1, None);
            let ids: Vec<NodeId> = (1..=30).map(|k| add_concept(&graph, k, iid)).collect();
            // Make the graph durable directly, so the task starts with an empty
            // log whatever `log_max` is.
            let seed = graph.write().drain_log();
            store.inner.flush(&seed, None).await.unwrap();
            let task = FlushTask::new(
                graph.clone(),
                store.clone(),
                params(Duration::from_secs(1), 10_000, 1, log_max),
            );
            let handle = task.spawn();
            let_task_arm().await;
            let batch: Vec<_> = ids.iter().map(|&id| (id, 1, ts(1))).collect();
            graph.write().record_accesses(&batch);
            for _ in 0..4 {
                tokio::time::advance(Duration::from_secs(1)).await;
                for _ in 0..20 {
                    tokio::task::yield_now().await;
                }
            }
            assert_eq!(graph.read().pending_accesses(), 0);
            assert_eq!(task.stats().depth, 0);
            assert!(!task.degraded());
            handle.abort();
            store.batch_sizes()
        }

        assert_eq!(access_flushes(200).await, [30], "budget 100: one drain");
        assert_eq!(access_flushes(40).await, [20, 10], "budget 20: two flushes");
    }

    #[test]
    fn access_budget_is_half_the_bound_but_never_zero_when_healthy() {
        assert_eq!(access_budget(200, 0), 100);
        assert_eq!(access_budget(200, 30), 70);
        assert_eq!(access_budget(200, 150), 0, "writes hold more than half");
        assert_eq!(access_budget(3, 0), 1);
        assert_eq!(access_budget(2, 0), 1);
        assert_eq!(
            access_budget(1, 0),
            1,
            "a bound of 1 used to mean 0 forever"
        );
        assert_eq!(access_budget(1, 1), 0);
        assert_eq!(access_budget(0, 0), 0, "a bound of 0 degrades on any entry");
    }

    /// Issue #30 (remediation r2): with `log_max = 1` the half is 0, which
    /// used to starve accesses until close. They now drain one at a time.
    #[tokio::test(start_paused = true)]
    async fn a_tiny_log_bound_still_persists_accesses() {
        let store = Arc::new(FlakyStore::new(Arc::new(MemoryStore::new())));
        let graph = new_graph();
        let iid = add_interaction(&graph, 1, None);
        let ids: Vec<NodeId> = (1..=3).map(|k| add_concept(&graph, k, iid)).collect();
        let seed = graph.write().drain_log();
        store.inner.flush(&seed, None).await.unwrap();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 10_000, 1, 1),
        );
        let handle = task.spawn();
        let_task_arm().await;
        let batch: Vec<_> = ids.iter().map(|&id| (id, 1, ts(1))).collect();
        graph.write().record_accesses(&batch);
        for _ in 0..8 {
            tokio::time::advance(Duration::from_secs(1)).await;
            for _ in 0..20 {
                tokio::task::yield_now().await;
            }
        }
        assert_eq!(graph.read().pending_accesses(), 0);
        assert_eq!(store.batch_sizes(), [1, 1, 1]);
        assert!(!task.degraded());
        handle.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn retained_batch_does_not_retry_every_tick() {
        // After retries are exhausted the retained batch holds for
        // RETAINED_BACKOFF (10s) before the next attempt — a permanently
        // failing store must not re-run the whole retry sequence (attempts +
        // warn) on every interval tick. Attempts stay flat while the hold is
        // active; exactly one new attempt happens once it elapses.
        // This test reaches the shared BackendFlushFailed warn; keep its
        // callsite from registering `never` (see `test_util::quiet_logs`).
        let _callsites = quiet_logs();

        let inner: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let store = Arc::new(FlakyStore::new(inner));
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 1, 1_000),
        );
        let _handle = task.spawn();
        let_task_arm().await;

        store.fail_forever();
        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid); // 3 mutations

        // Tick: attempt 1 fails; the retry at +100ms fails too -> retries
        // exhausted, batch retained, hold armed (retry_after = 1.1s + 10s).
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| store.flush_calls() >= 1).await;
        tokio::time::advance(Duration::from_millis(100)).await;
        wait_until(|| store.flush_calls() >= 2).await;
        assert_eq!(store.flush_calls(), 2);
        assert_eq!(task.stats().depth, 3, "retained batch still pending");

        // Interval ticks keep firing, but attempts stay flat while the hold
        // is active (ticks at 2.0 .. 11.0 are all before retry_after 11.1).
        tokio::time::advance(Duration::from_secs(3)).await; // -> 4.1
        assert_eq!(store.flush_calls(), 2, "no attempt while in the hold");
        assert_eq!(task.stats().depth, 3, "batch retained through the hold");

        tokio::time::advance(Duration::from_secs(6)).await; // -> 10.1
        assert_eq!(
            store.flush_calls(),
            2,
            "still flat just before the hold elapses"
        );

        // The hold elapses at 11.1; the tick at 12.1 re-enters the retry
        // sequence with exactly one new attempt, then arms a fresh hold.
        tokio::time::advance(Duration::from_secs(2)).await; // -> 12.1
        wait_until(|| store.flush_calls() >= 3).await;
        assert_eq!(
            store.flush_calls(),
            3,
            "exactly one new attempt after the hold"
        );
        assert_eq!(
            task.stats().depth,
            3,
            "still retained (store still failing)"
        );

        // The new hold keeps attempts flat again.
        tokio::time::advance(Duration::from_secs(1)).await; // -> 13.1
        assert_eq!(store.flush_calls(), 3, "flat again during the second hold");
        assert_eq!(task.stats().depth, 3);
        assert!(!task.degraded(), "below log_max: degrade must not trigger");
    }

    #[tokio::test(start_paused = true)]
    async fn panicking_backend_is_contained_batch_retained_then_lands() {
        let (logs, _guard) = capture_logs(tracing::Level::WARN);

        let inner: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let store = Arc::new(PanicStore::new(inner));
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 1, 1_000),
        );
        let handle = task.spawn();
        let_task_arm().await;

        store.panic_next(2);
        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid); // 3 mutations

        // Tick: attempt 1 panics (caught) -> backoff 100ms begins. The spawned
        // loop must survive: an uncontained panic would abort it, finishing
        // the JoinHandle with `degraded()==false`.
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| store.flush_calls() >= 1).await;
        assert_eq!(store.flush_calls(), 1);
        assert!(!handle.is_finished(), "flush loop aborted on backend panic");
        assert!(!task.degraded());
        assert_eq!(task.stats().depth, 3);
        assert!(
            store.load_session(&sid()).await.is_err(),
            "nothing landed yet"
        );

        // Retry panics too; retries exhausted -> batch RETAINED (never dropped).
        tokio::time::advance(Duration::from_millis(100)).await;
        wait_until(|| store.flush_calls() >= 2).await;
        assert_eq!(store.flush_calls(), 2);
        assert!(!handle.is_finished(), "flush loop aborted on backend panic");
        assert!(!task.degraded());
        assert_eq!(task.stats().depth, 3, "retained batch still pending");

        // Store stops panicking: once the post-retry hold elapses, the
        // next tick lands the retained batch whole.
        tokio::time::advance(Duration::from_secs(11)).await;
        wait_until(|| task.stats().depth == 0).await;
        assert!(!handle.is_finished());
        assert_eq!(store.batch_sizes(), vec![3, 3, 3]);
        let snap = store.load_session(&sid()).await.unwrap();
        assert_eq!(snap.interactions.len(), 1);
        assert_eq!(snap.concepts.len(), 1);
        assert_eq!(snap.edges.len(), 1); // Derives edge
        assert!(
            task.stats().lag < Duration::from_millis(50),
            "lag reset after success"
        );

        // Each caught panic logged its payload via the BackendFlushPanic warn.
        let out = logs.contents();
        assert_eq!(
            out.matches("BackendFlushPanic").count(),
            2,
            "warn missing: {out}"
        );
        assert!(
            out.contains("simulated flush panic (PanicStore)"),
            "panic payload missing: {out}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn repeated_panics_lead_to_degrade_past_log_max() {
        let (logs, _guard) = capture_logs(tracing::Level::WARN);

        let inner: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let store = Arc::new(PanicStore::new(inner));
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 1, 4),
        );
        let handle = task.spawn();
        let_task_arm().await;

        store.panic_forever();
        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid); // 3 mutations

        // Panicking attempts exhaust retries; batch retained below log_max.
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| store.flush_calls() >= 1).await;
        tokio::time::advance(Duration::from_millis(100)).await;
        wait_until(|| store.flush_calls() >= 2).await;
        assert_eq!(task.stats().depth, 3);
        assert!(!task.degraded());
        assert!(!handle.is_finished());

        // More writes push pending past log_max=4 -> designed degrade path
        // (same as a failing backend): durability="none", I/O stops.
        add_concept(&graph, 2, iid); // 2 more mutations -> pending 5
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| task.degraded()).await;
        assert!(task.degraded());
        // Post-degrade the drained batch is dropped — depth tracks
        // the in-graph log only (drains to zero), never the retained backlog.
        tokio::time::advance(Duration::from_millis(100)).await;
        wait_until(|| task.stats().depth == 0).await;
        assert_eq!(task.stats().depth, 0, "pending cleared post-degrade");
        assert_eq!(store.flush_calls(), 2, "no flush attempt once degraded");
        assert!(!handle.is_finished(), "degrade must not abort the loop");

        // Every caught panic logged BackendFlushPanic; degrade logged too.
        let out = logs.contents();
        assert_eq!(
            out.matches("BackendFlushPanic").count(),
            2,
            "warn missing: {out}"
        );
        assert!(
            out.contains("simulated flush panic (PanicStore)"),
            "panic payload missing: {out}"
        );
        assert!(out.contains("FlushDegraded"), "error missing: {out}");
    }

    #[tokio::test(start_paused = true)]
    async fn hung_store_flush_times_out_never_wedges_the_loop() {
        // A store whose flush NEVER resolves must not wedge the
        // flush loop. The per-attempt FLUSH_ATTEMPT_TIMEOUT ends the attempt;
        // the timeout maps into the existing retry path (backoff → retry →
        // retain), the session keeps working, and the loop never dies, never
        // degrades. Reaches the shared BackendFlushFailed warn; keep its
        // callsite from registering `never`.
        let _callsites = quiet_logs();

        let inner: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let store = Arc::new(HungStore::new(inner));
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 1, 1_000),
        );
        let handle = task.spawn();
        let_task_arm().await;

        store.hang_next(2); // attempts 1 and 2 hang; attempt 3 delegates
        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid); // 3 mutations

        // Tick at 1.0: attempt 1 hangs. The timeout (not the store) ends the
        // attempt; the loop stays alive and un-degraded.
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| store.flush_calls() >= 1).await;
        assert_eq!(store.flush_calls(), 1);
        assert!(!handle.is_finished(), "flush loop wedged on a hung store");
        assert!(!task.degraded());
        assert_eq!(task.stats().depth, 3);

        // Attempt 1 times out at 1s + FLUSH_ATTEMPT_TIMEOUT; backoff
        // (BACKOFF_BASE) then attempt 2 hangs the same way. Advance past the
        // deadline in small steps: the paused-clock harness has a small,
        // deterministic scheduling lag between a timer's deadline and the
        // flush task observing it, so a single exact advance is not enough.
        tokio::time::advance(FLUSH_ATTEMPT_TIMEOUT).await;
        for _ in 0..30 {
            if store.flush_calls() >= 2 {
                break;
            }
            tokio::time::advance(Duration::from_millis(100)).await;
        }
        assert_eq!(store.flush_calls(), 2);
        assert!(!handle.is_finished(), "flush loop wedged on a hung store");
        assert!(!task.degraded());

        // Attempt 2 times out; retries exhausted -> batch RETAINED (never
        // dropped), post-retry hold armed. Still no degrade, loop alive.
        tokio::time::advance(FLUSH_ATTEMPT_TIMEOUT).await;
        tokio::time::advance(Duration::from_secs(1)).await; // absorb lag; retain settles
        assert_eq!(
            store.flush_calls(),
            2,
            "hold armed: no attempt during the hold"
        );
        assert_eq!(task.stats().depth, 3, "retained batch still pending");
        assert!(!handle.is_finished());
        assert!(!task.degraded());

        // The session keeps accepting writes while the store is hung.
        let _iid2 = add_interaction(&graph, 2, Some(iid)); // 2 more mutations
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| task.stats().depth == 5).await;
        assert_eq!(task.stats().depth, 5);
        assert!(!task.degraded());

        // Hold elapses; the next tick re-enters the sequence and the
        // recovered store lands the whole pending batch in order.
        tokio::time::advance(Duration::from_secs(11)).await;
        wait_until(|| task.stats().depth == 0).await;
        assert_eq!(store.batch_sizes(), vec![3, 3, 5]);
        let snap = store.load_session(&sid()).await.unwrap();
        assert_eq!(snap.interactions.len(), 2);
        assert_eq!(snap.concepts.len(), 1);
        assert_eq!(snap.edges.len(), 2); // Derives + Temporal
        assert!(!handle.is_finished());
        assert!(!task.degraded());
    }

    /// A flush task for the #301 tests over `flaky`, whose flushes all fail:
    /// one retry, the erased latch armed as `Memory::build` arms it (it sets
    /// `erased`), and three mutations written. Returns the task, its handle
    /// and the flag the latch sets.
    async fn failing_task_with_three_writes(
        flaky: &Arc<FlakyStore>,
        graph: &Arc<RwLock<Graph>>,
    ) -> (FlushTask, tokio::task::JoinHandle<()>, Arc<AtomicBool>) {
        flaky.fail_forever();
        let erased = Arc::new(AtomicBool::new(false));
        let latch: crate::store::erase::ErasedLatch = {
            let erased = erased.clone();
            Arc::new(move || erased.store(true, Ordering::SeqCst))
        };
        let store: Arc<dyn GraphStore> = flaky.clone();
        let task = FlushTask::new(
            graph.clone(),
            store,
            params(Duration::from_secs(1), 100, 1, 1_000),
        )
        .with_erased_latch(latch);
        let handle = task.spawn();
        let_task_arm().await;
        let iid = add_interaction(graph, 1, None);
        add_concept(graph, 1, iid); // 3 mutations
        (task, handle, erased)
    }

    /// Drive the first tick's ladder: attempt 1 fails at 1s, the retry fails
    /// at 1.1s, and the loop goes on to `erased()` and `publish_stats`.
    async fn run_the_failing_ladder(flaky: &FlakyStore) {
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| flaky.flush_calls() >= 1).await;
        tokio::time::advance(Duration::from_millis(100)).await;
        wait_until(|| flaky.flush_calls() >= 2).await;
    }

    /// #301: the lease read behind `erased()` panics after a failed flush.
    /// Before the fix the panic unwound out of the flush task, which died
    /// holding the batch: `degraded()` stayed false, nothing was counted, and
    /// `close` only logged the join error and found an empty log. The read
    /// now runs under `CatchUnwindPoll` and a panic counts as a failed read
    /// (not erased), so the batch is retained as after any failed flush and
    /// lands once the store recovers.
    ///
    /// Mirrors `Flush.no_silent_loss_guarded` (before the fix,
    /// `Flush.lease_panic_loses`).
    #[tokio::test(start_paused = true)]
    async fn a_panicking_lease_read_retains_the_batch() {
        let _callsites = quiet_logs();
        let inner: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let flaky = Arc::new(FlakyStore::new(inner.clone()));
        flaky.set_aux(Aux::Panic, Aux::Answer);
        let graph = new_graph();
        let (task, handle, erased) = failing_task_with_three_writes(&flaky, &graph).await;

        run_the_failing_ladder(&flaky).await;
        wait_until(|| flaky.lease_reads() >= 1).await;
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
        assert!(
            !handle.is_finished(),
            "a panicking lease read must not kill the flush task"
        );
        assert!(
            !erased.load(Ordering::SeqCst),
            "a read that failed is not an erasure"
        );
        assert_eq!(task.stats().depth, 3, "the batch is retained");
        assert!(!task.degraded());

        // The store recovers: once the post-retry hold has passed, the
        // retained batch lands whole.
        flaky.recover();
        flaky.set_aux(Aux::Answer, Aux::Answer);
        tokio::time::advance(Duration::from_secs(11)).await;
        wait_until(|| task.stats().depth == 0).await;
        let snap = inner.load_session(&sid()).await.unwrap();
        assert_eq!(snap.interactions.len(), 1);
        assert_eq!(snap.concepts.len(), 1);
        assert!(!handle.is_finished());
    }

    /// #301: `write_flush_stats` panics after a failed flush. Before the fix
    /// the task died holding the retained batch, so the stop that `close`
    /// sends could not hand it back and it was lost. The write now runs
    /// under `CatchUnwindPoll`, a panic is ignored like a failed write, and
    /// the stop returns the batch to the graph log for `close`'s final flush.
    ///
    /// Mirrors `Flush.stopped_accounted_guarded` (before the fix,
    /// `Flush.stats_panic_loses`).
    #[tokio::test(start_paused = true)]
    async fn a_panicking_stats_write_keeps_the_retained_batch() {
        let _callsites = quiet_logs();
        let flaky = Arc::new(FlakyStore::new(Arc::new(MemoryStore::new())));
        flaky.set_aux(Aux::Answer, Aux::Panic);
        let graph = new_graph();
        let (task, handle, _erased) = failing_task_with_three_writes(&flaky, &graph).await;

        run_the_failing_ladder(&flaky).await;
        wait_until(|| flaky.stats_writes() >= 1).await;
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
        assert!(
            !handle.is_finished(),
            "a panicking stats write must not kill the flush task"
        );
        assert_eq!(task.stats().depth, 3, "the batch is retained");

        task.stop();
        handle.await.expect("the loop stops cleanly");
        assert_eq!(
            graph.read().log_len(),
            3,
            "the stop hands the retained batch back for close's final flush"
        );
    }

    /// #301: the lease read behind `erased()` never returns. Before the fix
    /// the cycle never ended, so the stop was never served and `close`'s join
    /// waited for good. The read is now bounded by `FLUSH_ATTEMPT_TIMEOUT`;
    /// a timeout counts as a failed read, the batch is retained, and the stop
    /// hands it back.
    ///
    /// Mirrors `Flush.stop_exits_guarded` (before the fix,
    /// `Flush.lease_hang_blocks_stop`).
    #[tokio::test(start_paused = true)]
    async fn a_hanging_lease_read_does_not_block_stop() {
        let _callsites = quiet_logs();
        let flaky = Arc::new(FlakyStore::new(Arc::new(MemoryStore::new())));
        flaky.set_aux(Aux::Hang, Aux::Answer);
        let graph = new_graph();
        let (task, handle, erased) = failing_task_with_three_writes(&flaky, &graph).await;

        run_the_failing_ladder(&flaky).await;
        wait_until(|| flaky.lease_reads() >= 1).await;

        task.stop();
        let joined = tokio::time::timeout(2 * FLUSH_ATTEMPT_TIMEOUT, handle).await;
        assert!(joined.is_ok(), "a hanging lease read must not block stop()");
        joined.unwrap().expect("the loop stops cleanly");
        assert!(
            !erased.load(Ordering::SeqCst),
            "a timeout is not an erasure"
        );
        assert_eq!(
            graph.read().log_len(),
            3,
            "the stop hands the retained batch back for close's final flush"
        );
    }

    /// #301: `write_flush_stats` never returns after a failed flush. Before
    /// the fix this blocked `stop()` the same way; now it is bounded by
    /// `FLUSH_ATTEMPT_TIMEOUT` and the stop hands the retained batch back.
    ///
    /// Mirrors `Flush.stop_exits_guarded`.
    #[tokio::test(start_paused = true)]
    async fn a_hanging_stats_write_does_not_block_stop() {
        let _callsites = quiet_logs();
        let flaky = Arc::new(FlakyStore::new(Arc::new(MemoryStore::new())));
        flaky.set_aux(Aux::Answer, Aux::Hang);
        let graph = new_graph();
        let (task, handle, _erased) = failing_task_with_three_writes(&flaky, &graph).await;

        run_the_failing_ladder(&flaky).await;
        wait_until(|| flaky.stats_writes() >= 1).await;

        task.stop();
        let joined = tokio::time::timeout(2 * FLUSH_ATTEMPT_TIMEOUT, handle).await;
        assert!(
            joined.is_ok(),
            "a hanging stats write must not block stop()"
        );
        joined.unwrap().expect("the loop stops cleanly");
        assert_eq!(graph.read().log_len(), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn constraint_violation_dead_letters_the_batch() {
        // A deterministic constraint violation is dead-lettered
        // — logged and dropped (visible in stats), NOT retried, NOT retained,
        // NOT degraded. The session continues and the next batch flushes
        // fresh (no head-of-line poisoning).
        let (logs, _guard) = capture_logs(tracing::Level::WARN);

        let inner: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let store = Arc::new(ConstraintStore::new(inner));
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 3, 1_000),
        );
        let handle = task.spawn();
        let_task_arm().await;

        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid); // 3 mutations

        // Tick: the constraint surfaces with NO backoff (retries=3 are
        // configured but must not be consumed) and the batch is dropped.
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| task.stats().dead_lettered == 1).await;
        assert_eq!(store.flush_calls(), 1, "constraint must not be retried");
        assert_eq!(task.stats().dead_lettered, 1);
        assert_eq!(task.stats().depth, 0, "dead-lettered batch cleared");
        assert!(!task.degraded(), "dead-letter must not degrade the session");
        assert!(!handle.is_finished());

        // Session continues: the next write flushes (and fails) fresh — the
        // dead letter did not poison the queue.
        add_interaction(&graph, 2, Some(iid)); // 2 mutations
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| task.stats().dead_lettered == 2).await;
        assert_eq!(store.flush_calls(), 2);
        assert_eq!(task.stats().depth, 0);
        assert!(!task.degraded());

        let out = logs.contents();
        assert!(out.contains("FlushDeadLettered"), "warn missing: {out}");
        assert!(out.contains("23505"), "constraint code missing: {out}");
    }

    /// A store that refuses every flush with the SQL error `code`, mapped
    /// the way the adapters map a write's error (`map_write_err`).
    #[cfg(any(
        feature = "store-cockroach",
        feature = "store-postgres",
        feature = "store-sqlite"
    ))]
    fn sql_refusing_store(code: &'static str) -> Arc<ConstraintStore> {
        let inner: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        Arc::new(ConstraintStore::refusing(inner, move || {
            crate::store::map_write_err(crate::store::error::fake_db_error(code), |m| {
                format!("upsert concept: {m}")
            })
        }))
    }

    /// Advance the paused clock in small steps for `total`, yielding after
    /// each, so a retry ladder's backoff sleeps all get the chance to run.
    async fn advance_in_steps(total: Duration) {
        let step = Duration::from_millis(50);
        let mut done = Duration::ZERO;
        while done < total {
            tokio::time::advance(step).await;
            for _ in 0..20 {
                tokio::task::yield_now().await;
            }
            done += step;
        }
    }

    /// #301: a store that refuses the batch with a permanent SQL error that is
    /// not a constraint violation (SQLSTATE 42P01, undefined table), as the
    /// adapters map it, is called once: no retry, no retained resend. The
    /// session degrades at once, the batch is not dead-lettered, and the next
    /// cycle drops what it drains with no store call. Lean:
    /// `Flush.permanent_degrades_classed`, `Flush.permanent_never_resent_classed`
    /// (the old behaviour, retried then retained: `Flush.permanent_retried_retained`).
    #[cfg(any(
        feature = "store-cockroach",
        feature = "store-postgres",
        feature = "store-sqlite"
    ))]
    #[tokio::test(start_paused = true)]
    async fn a_permanent_sql_error_degrades_without_a_retry() {
        let (logs, _guard) = capture_logs(tracing::Level::WARN);
        let store = sql_refusing_store("42P01");
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 3, 1_000),
        );
        let handle = task.spawn();
        let_task_arm().await;

        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid); // 3 mutations

        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| store.flush_calls() >= 1).await;
        // Room for the whole ladder (100 + 200 + 400 ms) and a retained
        // resend after RETAINED_BACKOFF, had either happened.
        advance_in_steps(RETAINED_BACKOFF + Duration::from_secs(2)).await;
        assert_eq!(
            store.flush_calls(),
            1,
            "a permanent error must not be retried"
        );
        assert!(task.degraded(), "a permanent error degrades the session");
        assert_eq!(task.stats().dead_lettered, 0, "not a dead letter");
        assert!(!handle.is_finished());

        // Degraded: later writes are drained and dropped, never sent.
        add_interaction(&graph, 2, Some(iid));
        advance_in_steps(Duration::from_secs(2)).await;
        assert_eq!(store.flush_calls(), 1, "no store call once degraded");
        assert_eq!(
            task.stats().depth,
            0,
            "a degraded session drops what it drains"
        );

        let out = logs.contents();
        assert!(out.contains("FlushDegraded"), "error missing: {out}");
        assert!(out.contains("42P01"), "code missing: {out}");
        assert!(
            !out.contains("BackendFlushFailed"),
            "retained as a failure: {out}"
        );
    }

    /// #301, the loop's arm on every build (the test above needs a sqlx
    /// adapter for `map_write_err`): a [`StoreError::Permanent`] costs one
    /// call and degrades the session; the batch is dropped as degraded on the
    /// next cycle, not dead-lettered and never resent. Lean:
    /// `Flush.permanent_one_call`, `Flush.permanent_degrades_classed`,
    /// `Flush.permanent_never_resent_classed`.
    #[tokio::test(start_paused = true)]
    async fn a_permanent_store_error_degrades_the_session() {
        let _quiet = quiet_logs();
        let inner: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let store = Arc::new(ConstraintStore::refusing(inner, || {
            StoreError::Permanent("upsert concept: no such table: concepts (code 1)".into())
        }));
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 3, 1_000),
        );
        let _handle = task.spawn();
        let_task_arm().await;

        let iid = add_interaction(&graph, 1, None);
        let lost = add_concept(&graph, 1, iid);
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| task.degraded()).await;
        assert_eq!(store.flush_calls(), 1);
        assert_eq!(task.stats().depth, 3, "held for the degraded drop");
        tokio::task::yield_now().await;
        assert_eq!(
            store.stats_writes.load(Ordering::SeqCst),
            0,
            "a degraded session writes no stats row, as on the log_max path"
        );

        advance_in_steps(RETAINED_BACKOFF + Duration::from_secs(2)).await;
        assert_eq!(store.flush_calls(), 1, "never resent");
        assert_eq!(task.stats().depth, 0, "dropped as degraded");
        assert_eq!(task.stats().dead_lettered, 0, "not a dead letter");
        assert!(
            graph.read().is_unflushed(&lost),
            "a degrade-dropped concept is not durable"
        );
    }

    /// #301: a permanent SQL error about a value the batch holds (SQLSTATE
    /// 22001, a string too long for its column), as the adapters map it,
    /// is a dead letter: one call, the batch dropped and counted once, the
    /// session not degraded; the next batch is sent as usual. Lean:
    /// `Flush.value_rejected_dead_letters`.
    #[cfg(any(
        feature = "store-cockroach",
        feature = "store-postgres",
        feature = "store-sqlite"
    ))]
    #[tokio::test(start_paused = true)]
    async fn a_rejected_value_is_dead_lettered_and_the_session_goes_on() {
        let (logs, _guard) = capture_logs(tracing::Level::WARN);
        // Not 22021: the tests' stand-in error is read by its code's shape,
        // and 22021's low byte is SQLITE_BUSY's (real errors go by type).
        let store = sql_refusing_store("22001");
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 3, 1_000),
        );
        let _handle = task.spawn();
        let_task_arm().await;

        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid); // 3 mutations
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| task.stats().dead_lettered == 1).await;
        advance_in_steps(Duration::from_secs(2)).await;
        assert_eq!(
            store.flush_calls(),
            1,
            "a rejected value must not be retried"
        );
        assert_eq!(task.stats().dead_lettered, 1);
        assert_eq!(task.stats().depth, 0, "the batch is dropped");
        assert!(!task.degraded(), "a rejected value does not degrade");

        // The session goes on: the next batch is sent.
        add_interaction(&graph, 2, Some(iid));
        advance_in_steps(Duration::from_secs(2)).await;
        assert_eq!(store.flush_calls(), 2, "the next batch is sent");
        assert_eq!(task.stats().dead_lettered, 2);
        assert!(!task.degraded());

        let out = logs.contents();
        assert!(out.contains("FlushDeadLettered"), "warn missing: {out}");
        assert!(out.contains("22001"), "code missing: {out}");
        assert!(!out.contains("FlushDegraded"), "degraded: {out}");
    }

    /// #301 control: a transient SQL error (SQLSTATE 40001, serialization
    /// failure), mapped the same way, keeps the retry-then-retain path: every
    /// retry is used, the batch is retained, nothing degrades or dead-letters.
    /// Lean: `Flush.transient_retryable_fixed`, `Flush.via_fixed_agrees`,
    /// `Flush.exhausted_retained`.
    #[cfg(any(
        feature = "store-cockroach",
        feature = "store-postgres",
        feature = "store-sqlite"
    ))]
    #[tokio::test(start_paused = true)]
    async fn a_transient_sql_error_is_still_retried_then_retained() {
        let _quiet = quiet_logs();
        let store = sql_refusing_store("40001");
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 3, 1_000),
        );
        let _handle = task.spawn();
        let_task_arm().await;

        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid); // 3 mutations

        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| store.flush_calls() >= 1).await;
        advance_in_steps(Duration::from_secs(2)).await;
        assert_eq!(store.flush_calls(), 4, "1 attempt + 3 retries");
        assert_eq!(task.stats().depth, 3, "the batch is retained");
        assert_eq!(task.stats().dead_lettered, 0);
        assert!(!task.degraded());
    }

    /// #60: a dead-lettered concept never reached the store, so a later
    /// successful flush, whose stamp is higher, must not count it as
    /// durable. The holder's derive would otherwise find it in neither the
    /// database nor the unflushed set.
    #[tokio::test(start_paused = true)]
    async fn a_dead_lettered_concept_stays_unflushed_after_a_later_commit() {
        let _quiet = quiet_logs();
        let inner: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let store = Arc::new(ConstraintStore::only_first(inner));
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 3, 1_000),
        );
        let _handle = task.spawn();
        let_task_arm().await;

        let iid = add_interaction(&graph, 1, None);
        let lost = add_concept(&graph, 1, iid);
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| task.stats().dead_lettered == 1).await;

        let kept = add_concept(&graph, 2, iid);
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| !graph.read().is_unflushed(&kept)).await;
        assert_eq!(store.flush_calls(), 2);
        assert!(
            graph.read().is_unflushed(&lost),
            "a dead-lettered concept was counted as durable"
        );
    }

    /// #60, the degrade site: a degraded session drops what it
    /// drains, so those concepts never reach the store and must stay in the
    /// unflushed set even past a later successful stamp (the stand-in here
    /// for any later commit, such as a builder relabel's).
    #[tokio::test(start_paused = true)]
    async fn a_degrade_dropped_concept_stays_unflushed_past_a_later_stamp() {
        let _quiet = quiet_logs();
        let inner: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let store = Arc::new(FlakyStore::new(inner));
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 1, 4),
        );
        let _handle = task.spawn();
        let_task_arm().await;

        // As in `degrades_past_log_max_and_stops_flushing`: a retained batch
        // plus later writes pass log_max = 4, and the next cycle drops them.
        store.fail_forever();
        let iid = add_interaction(&graph, 1, None);
        let retained = add_concept(&graph, 1, iid); // 3 mutations
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| store.flush_calls() >= 1).await;
        tokio::time::advance(Duration::from_millis(100)).await;
        wait_until(|| store.flush_calls() >= 2).await;
        let pushed = add_concept(&graph, 2, iid); // pending 5 > 4
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| task.degraded()).await;
        tokio::time::advance(Duration::from_millis(100)).await;
        wait_until(|| task.stats().depth == 0).await;

        let dropped = add_concept(&graph, 3, iid);
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| graph.read().log_len() == 0).await;

        let later = graph.read().epoch();
        graph.write().mark_durable_through(later);
        for id in [retained, pushed, dropped] {
            assert!(
                graph.read().is_unflushed(&id),
                "a concept dropped while degraded was counted as durable"
            );
        }
    }

    /// #60, the fence site: a holder that lost its lease drops its
    /// pending batch, so those concepts must stay in the unflushed set even
    /// past a later successful stamp.
    #[tokio::test(start_paused = true)]
    async fn a_fence_dropped_concept_stays_unflushed_past_a_later_stamp() {
        let _quiet = quiet_logs();
        let store: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let graph = new_graph();
        let fence = Arc::new(AtomicBool::new(false));
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 3, 1_000),
        )
        .with_fence(fence.clone());
        let handle = task.spawn();
        let_task_arm().await;

        let iid = add_interaction(&graph, 1, None);
        let dropped = add_concept(&graph, 1, iid);
        fence.store(true, Ordering::Release);
        tokio::time::advance(Duration::from_millis(100)).await;
        handle.await.expect("fenced loop exits");
        assert_eq!(graph.read().log_len(), 0, "the fenced loop drained");

        let later = graph.read().epoch();
        graph.write().mark_durable_through(later);
        assert!(
            graph.read().is_unflushed(&dropped),
            "a concept dropped by the fence was counted as durable"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn transient_failures_keep_the_retain_path_untouched() {
        // Contrast: transient (Backend) failures keep the EXISTING
        // retain path — retried, then retained — and never touch
        // `dead_lettered`. Only constraint violations dead-letter.
        let _callsites = quiet_logs();

        let inner: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let store = Arc::new(FlakyStore::new(inner));
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 1, 1_000),
        );
        let _handle = task.spawn();
        let_task_arm().await;

        store.fail_forever();
        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid); // 3 mutations

        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| store.flush_calls() >= 1).await;
        tokio::time::advance(Duration::from_millis(100)).await;
        wait_until(|| store.flush_calls() >= 2).await;
        assert_eq!(task.stats().depth, 3, "transient failure retains the batch");
        assert_eq!(
            task.stats().dead_lettered,
            0,
            "transient failure is not a dead letter"
        );
        assert!(!task.degraded());
    }

    /// Issue #17: the flush LOOP — not a hand-stamped batch — must carry
    /// `drain_log`'s `mutation_epoch` stamp into the batches it flushes, so
    /// the store's durable watermark advances with routine write-behind
    /// flushes and a restarted writer resumes it. Fails on a loop that drops
    /// the stamp in `cycle`: every flushed batch then carries epoch 0 and the
    /// adapters' MAX/GREATEST upsert leaves the store watermark untouched
    /// forever — the exactly-steady-state graceful close this workstream
    /// targets. The watermark claim is the honest one from the `Graph::epoch`
    /// docs: never behind the count of durable mutations (RAM-local bumps may
    /// run it ahead; none occur in this test).
    #[tokio::test(start_paused = true)]
    async fn flush_loop_carries_the_epoch_stamp_and_a_restart_resumes_it() {
        // FlakyStore with no failures armed is a pass-through that counts
        // flush calls, so the idle-cycle assertion below can observe them.
        let store = Arc::new(FlakyStore::new(Arc::new(MemoryStore::new())));
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 3, 1_000),
        );
        let _handle = task.spawn();
        let_task_arm().await;

        // First interaction (1 mutation) + concept (2) = 3 mutations, drained
        // at graph epoch 3 (no RAM-local bumps).
        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid);
        let stamped = graph.read().epoch();
        assert_eq!(stamped, 3);

        // Interval tick: the loop drains and flushes; the store watermark
        // advances to the drain stamp instead of staying at 0.
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until_async(|| async { store.load_session(&sid()).await.is_ok() }).await;
        let after_first = store.load_session(&sid()).await.unwrap().mutation_epoch;
        assert_eq!(
            after_first, stamped,
            "the loop flush must carry the drain stamp"
        );

        // Second flush after the first pending batch was consumed: the
        // watermark advances again, never moving backwards.
        let _iid2 = add_interaction(&graph, 2, Some(iid)); // 2 more mutations
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until_async(|| async {
            matches!(store.load_session(&sid()).await, Ok(s) if s.interactions.len() == 2)
        })
        .await;
        let after_second = store.load_session(&sid()).await.unwrap().mutation_epoch;
        assert!(
            after_second > after_first,
            "the watermark advances across pending consumption"
        );

        // Idle cycles (empty drain, pending consumed) flush nothing, so they
        // can neither re-send nor lower the watermark.
        let calls = store.flush_calls();
        tokio::time::advance(Duration::from_secs(2)).await;
        assert_eq!(
            store.flush_calls(),
            calls,
            "an empty-drain cycle with a consumed pending flushes nothing"
        );
        assert_eq!(
            store.load_session(&sid()).await.unwrap().mutation_epoch,
            after_second,
            "the watermark cannot regress"
        );

        // Restart: a fresh writer's pre-load epoch is 0. Resuming from the
        // loaded snapshot must land strictly above that pre-restart 0, at
        // exactly the watermark the loop flushed.
        let snapshot = store.load_session(&sid()).await.unwrap();
        assert_eq!(snapshot.mutation_epoch, after_second);
        let restarted = Graph::from_snapshot(snapshot).unwrap();
        assert!(
            restarted.epoch() > 0,
            "the restart must not reset the epoch to the pre-restart 0"
        );
        assert_eq!(restarted.epoch(), after_second);
    }

    /// Issue #17: the epoch stamp must survive the pending-consumption path —
    /// a batch retained by failed flushes, carried across cycles whose drains
    /// are empty, then flushed by the post-retry hold re-entry. The
    /// second flush of this test happens after only empty drains, and the
    /// watermark it lands equals the stamp of the ORIGINAL drain — not 0, not
    /// lowered. Fails on a loop that drops the stamp.
    #[tokio::test(start_paused = true)]
    async fn flush_loop_keeps_the_epoch_stamp_across_retained_pending_and_empty_drains() {
        // Reaches the shared BackendFlushFailed warn; keep its callsite from
        // registering `never` (see `test_util::quiet_logs`).
        let _callsites = quiet_logs();

        let inner: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
        let store = Arc::new(FlakyStore::new(inner));
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 1, 1_000),
        );
        let _handle = task.spawn();
        let_task_arm().await;

        store.fail_next(2); // attempts 1 and 2 fail -> batch retained
        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid); // 3 mutations, drain stamp = epoch 3
        let stamped = graph.read().epoch();
        assert_eq!(stamped, 3);

        // Tick: attempt 1 fails; the backoff retry fails too -> retained (the
        // stamp rides in pending; the store is still untouched).
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until(|| store.flush_calls() >= 1).await;
        tokio::time::advance(Duration::from_millis(100)).await;
        wait_until(|| store.flush_calls() >= 2).await;
        assert_eq!(task.stats().depth, 3, "batch retained");
        assert!(
            store.load_session(&sid()).await.is_err(),
            "nothing durable yet"
        );

        // Empty-drain cycles while the post-retry hold elapses: no new
        // writes, the loop keeps cycling, no flush attempts fire.
        tokio::time::advance(Duration::from_secs(3)).await;
        assert_eq!(store.flush_calls(), 2, "no attempts during the hold");

        // Hold elapsed: the next tick re-enters the sequence and lands the
        // retained batch — a flush whose preceding drains were all empty.
        tokio::time::advance(Duration::from_secs(9)).await;
        wait_until(|| task.stats().depth == 0).await;
        assert_eq!(store.flush_calls(), 3);

        // The flush-after-empty-drains carried the ORIGINAL drain stamp: the
        // store watermark equals it (unchanged by the retention journey),
        // never 0, never lowered.
        let snap = store.load_session(&sid()).await.unwrap();
        assert_eq!(
            snap.mutation_epoch, stamped,
            "the stamp survived retention and the empty-drain cycles"
        );
        assert!(snap.mutation_epoch > 0);
    }

    /// Issue #29: GC's sweep mark rides the flush loop exactly like the epoch
    /// stamp. Recording a sweep is not a mutation, so it lands with the next
    /// flushed batch; the store keeps the field-wise max; a restarted writer
    /// resumes it. Fails on a loop that drops `gc_mark` in `cycle` (the store
    /// would keep the unset mark and a restart would sweep again — the
    /// restart defect #29 fixes).
    #[tokio::test(start_paused = true)]
    async fn flush_loop_carries_the_gc_mark_and_a_restart_resumes_it() {
        use chrono::TimeZone;
        let store = Arc::new(FlakyStore::new(Arc::new(MemoryStore::new())));
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 3, 1_000),
        );
        let _handle = task.spawn();
        let_task_arm().await;

        let swept_at = chrono::Utc.with_ymd_and_hms(2026, 10, 7, 9, 0, 0).unwrap();
        let iid = add_interaction(&graph, 1, None);
        add_concept(&graph, 1, iid);
        let epoch = graph.read().epoch();
        graph.write().record_gc_sweep(epoch, swept_at);
        assert_eq!(
            graph.read().epoch(),
            epoch,
            "recording a sweep is not a mutation"
        );

        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until_async(|| async { store.load_session(&sid()).await.is_ok() }).await;
        let stored = store.load_session(&sid()).await.unwrap().gc_mark;
        assert_eq!(
            stored.last_gc_epoch, epoch,
            "the loop flush carries the mark"
        );
        assert_eq!(stored.last_gc_at, Some(swept_at));

        // A later write flushes the same mark again (the carry is never
        // reset); the store value cannot regress.
        let _ = add_interaction(&graph, 2, Some(iid));
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until_async(|| async {
            matches!(store.load_session(&sid()).await, Ok(s) if s.interactions.len() == 2)
        })
        .await;
        let snapshot = store.load_session(&sid()).await.unwrap();
        assert_eq!(snapshot.gc_mark, stored);

        let restarted = Graph::from_snapshot(snapshot).unwrap();
        assert_eq!(restarted.gc_mark(), stored, "a restart resumes the mark");

        // Issue #29 item 3: a re-anchor after a forward clock jump is the one
        // regression of `last_gc_at` the carry and the store accept. It lands
        // with the next write and survives a restart; the epoch does not move.
        let corrected = swept_at - chrono::Duration::days(1);
        graph.write().reanchor_gc_clock(corrected);
        let tail = graph.read().temporal_chain().last().copied();
        let _ = add_interaction(&graph, 3, tail);
        tokio::time::advance(Duration::from_secs(1)).await;
        wait_until_async(|| async {
            matches!(store.load_session(&sid()).await, Ok(s) if s.interactions.len() == 3)
        })
        .await;
        let snapshot = store.load_session(&sid()).await.unwrap();
        assert_eq!(snapshot.gc_mark.last_gc_at, Some(corrected));
        assert_eq!(snapshot.gc_mark.last_gc_epoch, epoch);
        assert!(
            !snapshot.gc_mark.last_gc_at_reset,
            "stored marks carry no flag"
        );
        let restarted = Graph::from_snapshot(snapshot).unwrap();
        assert_eq!(restarted.gc_mark().last_gc_at, Some(corrected));
    }

    /// Issue #29 review: a SECOND wall-clock jump in one process must persist
    /// its correction too. jump → sweep → correct → re-anchor → flush, twice,
    /// in one writer: the store holds the corrected time both times. Pre-fix
    /// the pending mark kept its flag and the first jump's future time, the
    /// second re-anchor fell to a max-merge, and the second future time
    /// stayed in the store (so a restart would not time-sweep until real time
    /// caught up).
    #[tokio::test(start_paused = true)]
    async fn a_second_reanchor_in_one_process_is_persisted() {
        use chrono::TimeZone;
        let store = Arc::new(FlakyStore::new(Arc::new(MemoryStore::new())));
        let graph = new_graph();
        let task = FlushTask::new(
            graph.clone(),
            store.clone(),
            params(Duration::from_secs(1), 100, 3, 1_000),
        );
        let _handle = task.spawn();
        let_task_arm().await;

        let base = chrono::Utc.with_ymd_and_hms(2026, 10, 7, 9, 0, 0).unwrap();
        let mut tail = Some(add_interaction(&graph, 1, None));
        let mut n = 1u64;
        let mut flush_one = |graph: &Arc<RwLock<Graph>>, tail: &mut Option<NodeId>| {
            n += 1;
            *tail = Some(add_interaction(graph, n, *tail));
            n
        };
        for (round, (future, corrected)) in [
            (base + chrono::Duration::days(400), base),
            (
                base + chrono::Duration::days(900),
                base + chrono::Duration::days(1),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            // The clock jumped forward and a sweep stamped the future time.
            let epoch = graph.read().epoch();
            graph.write().record_gc_sweep(epoch, future);
            let want = flush_one(&graph, &mut tail) as usize;
            tokio::time::advance(Duration::from_secs(1)).await;
            wait_until_async(|| async {
                matches!(store.load_session(&sid()).await, Ok(s) if s.interactions.len() == want)
            })
            .await;
            assert_eq!(
                store.load_session(&sid()).await.unwrap().gc_mark.last_gc_at,
                Some(future),
                "round {round}: the future sweep time lands"
            );

            // The clock was corrected and the daemon re-anchored.
            graph.write().reanchor_gc_clock(corrected);
            let want = flush_one(&graph, &mut tail) as usize;
            tokio::time::advance(Duration::from_secs(1)).await;
            wait_until_async(|| async {
                matches!(store.load_session(&sid()).await, Ok(s) if s.interactions.len() == want)
            })
            .await;
            let stored = store.load_session(&sid()).await.unwrap().gc_mark;
            assert_eq!(
                stored.last_gc_at,
                Some(corrected),
                "round {round}: the re-anchor persists"
            );
            assert!(!stored.last_gc_at_reset, "stored marks carry no flag");
            assert!(stored.last_gc_epoch > 0, "the epoch stays monotone");
        }
    }
    #[tokio::test]
    async fn replay_recovery_rejected_ordinary_prefix_leaves_replay_owed() {
        let graph = new_graph();
        add_interaction(&graph, 1, None);
        let completion = Arc::new(crate::store::replay_flush::Completion::default());
        let finished = Arc::new(AtomicBool::new(false));
        let result = finished.clone();
        completion.on_finish(Box::new(move |outcome| {
            assert!(outcome.is_none());
            result.store(true, Ordering::SeqCst);
        }));
        let mut batch = {
            let mut g = graph.write();
            let start = crate::store::replay_flush::Checkpoint::capture(&g);
            g.consume_replayed_write(
                "replay".into(),
                crate::types::WriteIntentOutcome {
                    tag: "failed".into(),
                    summary: "invalid input".into(),
                    consumed_at: chrono::Utc::now(),
                },
                start,
                completion,
            );
            g.drain_log()
        };
        let store = ConstraintStore::only_first(Arc::new(MemoryStore::new()));
        let mut dead_letters = 0;
        crate::store::replay_flush::recover(&graph, &mut batch, &store, None, None, || {
            dead_letters += 1
        })
        .await
        .unwrap();
        assert!(batch.is_empty());
        assert!(graph.read().replay_flush.deferred());
        assert!(finished.load(Ordering::SeqCst));
        assert_eq!(dead_letters, 1);
        assert_eq!(store.flush_calls(), 1);
    }

    #[tokio::test]
    async fn ordinary_tail_rejection_keeps_the_writer_open_after_replay_commits() {
        use crate::store::replay_flush::{defer_suffix, recover, Checkpoint, Completion};
        use crate::types::WriteIntentOutcome;

        let graph = new_graph();
        let start = Checkpoint::capture(&graph.read());
        let replayed = add_interaction(&graph, 1, None);
        let completion = Arc::new(Completion::default());
        graph.write().consume_replayed_write(
            "replay".into(),
            WriteIntentOutcome {
                tag: "applied_after_restart".into(),
                summary: String::new(),
                consumed_at: Utc::now(),
            },
            start,
            completion.clone(),
        );
        let replay_len = graph.read().log_len();
        let ordinary = add_interaction(&graph, 2, Some(replayed));
        let mut batch = graph.write().drain_log();
        let ordinary_len = batch.len() - replay_len;

        let fresh_graph = graph.clone();
        completion.on_finish(Box::new(move |outcome| {
            assert!(outcome.is_some());
            // This runs after the final replay span commits and before the
            // ordinary tail attempt. A fresh writer can now stage a write.
            fresh_graph.read().ensure_replay_writable().unwrap();
            add_interaction(&fresh_graph, 3, Some(ordinary));
        }));
        let store = ConstraintStore {
            refuses: |call| call > 0,
            ..ConstraintStore::new(Arc::new(MemoryStore::new()))
        };

        let result = recover(&graph, &mut batch, &store, None, None, || {
            panic!("ordinary dead letters are handled by the caller")
        })
        .await;
        assert!(matches!(result, Err(StoreError::Constraint(_))));
        assert_eq!(store.flush_calls(), 2);
        assert_eq!(
            batch.len(),
            ordinary_len,
            "only the uncommitted tail remains"
        );
        let mut fresh = graph.write().drain_log();
        let fresh_len = fresh.len();
        assert!(fresh_len > 0, "the fresh write reached the mutation log");
        defer_suffix(&graph, &mut fresh);
        assert_eq!(
            fresh.len(),
            fresh_len,
            "the new ordinary write remains flushable"
        );
        graph.read().ensure_replay_writable().unwrap();
    }

    #[test]
    fn discarded_replay_latches_unsafe_but_ordinary_discard_does_not() {
        let graph = new_graph();
        add_interaction(&graph, 1, None);
        let ordinary = graph.write().drain_log();
        crate::store::replay_flush::discarded(&graph, &ordinary.mutations, false);
        assert!(!graph.read().replay_flush.deferred());
        let replay = {
            let mut graph = graph.write();
            let start = crate::store::replay_flush::Checkpoint::capture(&graph);
            graph.consume_replayed_write(
                "owed".into(),
                crate::types::WriteIntentOutcome {
                    tag: "applied".into(),
                    summary: String::new(),
                    consumed_at: Utc::now(),
                },
                start,
                Arc::new(crate::store::replay_flush::Completion::default()),
            );
            graph.drain_log()
        };
        crate::store::replay_flush::discarded(&graph, &replay.mutations, false);
        let graph = graph.read();
        assert!(graph.replay_flush.deferred());
        assert!(!graph.replay_flush.has_pending_groups());
    }
}

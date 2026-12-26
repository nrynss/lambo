//! The on-demand attach's bounds and bookkeeping (#32 PR 6 review): who a
//! request is, what it carries while it is routed, the attach's timeouts,
//! the negative cache, the fair share of on-demand places per credential
//! and the eviction victim it allows, and the single-flight guard that
//! always answers the requests waiting on an attach.
//!
//! The attach itself (`SessionRegistry::get_or_attach` and
//! `attach_on_demand`) is in the parent module; this one holds the pieces it
//! is built from.
//!
//! # Order of an on-demand attach (review H1)
//!
//! 1. The router asks [`SessionRegistry::get_or_attach`](super::SessionRegistry::get_or_attach).
//!    A cached negative answer (absent, erased, failed) is given at once.
//!    With [`unplaced_cap`] attaches already waiting for their probe, the
//!    request gets 503 `Retry-After` and starts nothing (review L-b).
//! 2. The attach task waits for any release of the session's lease this
//!    process left with the store ([`PendingReleases`], #313 and #395),
//!    holding nothing meanwhile. Then it takes a permit and probes the session's
//!    lease row: erased, absent without `create`, or held by another live
//!    writer each end the attach **here, before anything is evicted**.
//! 3. Only then is a place reserved under the slots' lock: a free one, or
//!    one an eviction frees ([`choose_victim`], within the credential's
//!    share). With none, 503 `Retry-After`.
//! 4. The victim is detached, then the session is acquired and admitted.
//!
//! The whole attach is bounded by [`ATTACH_TIMEOUT`], the probe by
//! [`PROBE_TIMEOUT`], and a request waiting on an attach by [`ATTACH_WAIT`]
//! (review M2).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use tokio::time::Instant;

use super::{AttachOutcome, SessionRegistry, Slot};
use crate::mcp::serve::activity::InFlight;
use crate::mcp::serve::session::AttachedSession;

/// The longest one on-demand attach may take, from its permit wait to its
/// admission (#32 PR 6 review M2). A store that hangs (a locked database, a
/// network partition) would otherwise hold an attach permit, the only one on
/// SQLite, for as long as it hangs, and every attach behind it would queue
/// forever. Past this the attach is abandoned: the lease it may have taken
/// is released (holder-scoped), its slot is removed, and the requests
/// waiting on it get 503 with `Retry-After` ([`ATTACH_BUSY_RETRY`]); the
/// next request tries again, and its attach waits until the store has
/// answered that release ([`PendingReleases`], #313). A minute is far above
/// a normal load (seconds for thousands of concepts) and far below a
/// client's patience. The pinned background retry is bounded by it too.
///
/// It is also how long a lease release may stay unanswered before
/// [`LeaseReleases::issue_release`] says so at ERROR (#395): a session whose
/// release is pending has by then refused a whole attach.
pub(in crate::mcp::serve) const ATTACH_TIMEOUT: Duration = Duration::from_secs(60);

/// The longest the existence probe (one lease-row read) may take inside an
/// attach; past it the attach answers 503 like any store it cannot reach.
pub(in crate::mcp::serve) const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// The longest a request waits for an attach in flight (#32 PR 6 review
/// M2). Past it the request gets 503 with [`ATTACH_BUSY_RETRY`], so an HTTP
/// connection is never held for a whole [`ATTACH_TIMEOUT`]; the attach goes
/// on, and a retry joins it or finds the session live.
pub(in crate::mcp::serve) const ATTACH_WAIT: Duration = Duration::from_secs(15);

/// The `Retry-After` of a request that gave up waiting on an attach, or
/// whose attach timed out.
pub(in crate::mcp::serve) const ATTACH_BUSY_RETRY: Duration = Duration::from_secs(5);

/// How long an on-demand session must have been idle before an attach may
/// evict it (#32 PR 6 review M1 and M4). A routed request holds the
/// session's [`InFlight`] for as long as its handler runs, but an MCP tool
/// call is dispatched by rmcp's session task a moment after the handler
/// has answered, and only then enters `call_tool`'s own guard. The floor
/// covers that hand-off, and it stops one credential from churning sessions
/// that are between calls.
pub(in crate::mcp::serve) const EVICT_MIN_IDLE: Duration = Duration::from_secs(2);

/// How long a negative attach outcome (absent, erased, failed) is answered
/// from memory before the store is asked again (#32 PR 6 review M3).
pub(in crate::mcp::serve) const NEGATIVE_TTL: Duration = Duration::from_secs(30);

/// How many negative outcomes are remembered at most; the oldest goes first.
pub(in crate::mcp::serve) const NEGATIVE_CACHE_MAX: usize = 1024;

/// How many on-demand attaches may wait before their existence probe, per
/// `max_attached` place (#32 PR 6 Sonnet review L-b). An attach that has
/// not probed yet takes no place under `max_attached` (review H1), so
/// without a bound of its own a flood of distinct absent ids would each add
/// an `Attaching` slot and a task queued on the attach permits, bounded
/// only by the credential's request rate. Past the bound a request is
/// answered 503 with [`ATTACH_BUSY_RETRY`] and starts nothing.
pub(super) const UNPLACED_PER_PLACE: usize = 2;

/// The most on-demand attaches that may wait unplaced at once:
/// [`UNPLACED_PER_PLACE`] × `max_attached`, at least 1.
pub(super) fn unplaced_cap(max_attached: usize) -> usize {
    max_attached.saturating_mul(UNPLACED_PER_PLACE).max(1)
}

/// Who is asking for a session: the credential the request authenticated
/// as, and whether that credential may create a session.
#[derive(Clone, Copy, Debug)]
pub(in crate::mcp::serve) struct Requester<'a> {
    /// The credential's name. An on-demand session is attributed to the
    /// credential whose request attached it, for the fair share.
    pub(in crate::mcp::serve) credential: &'a str,
    /// The credential's `create` capability.
    pub(in crate::mcp::serve) create: bool,
}

/// What the router gets for a session: the answer, and, when the session is
/// live, the request's hold on it.
pub(in crate::mcp::serve) struct Routed {
    /// The answer.
    pub(in crate::mcp::serve) lookup: super::Lookup,
    /// Taken under the slots' lock when the session was found live (review
    /// M1), so no eviction or idle detach can take the session between the
    /// routing and the handler. The router holds it until the session's
    /// MCP service has answered.
    pub(in crate::mcp::serve) in_flight: Option<InFlight>,
}

impl Routed {
    /// An answer with no hold on a session.
    pub(super) fn answer(lookup: super::Lookup) -> Self {
        Self {
            lookup,
            in_flight: None,
        }
    }
}

/// A remembered negative outcome of an on-demand attach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Negative {
    /// The session does not exist, as an attach without `create` found. A
    /// request whose credential has `create` ignores it.
    Absent,
    /// The session is erased (#23).
    Erased,
    /// The attach failed in a way a retry will not fix by itself.
    Failed,
}

/// A bounded, expiring map of negative attach outcomes by session id (#32
/// PR 6 review M3). Held-elsewhere and transient errors are never kept:
/// those are retried by the next request. An entry is dropped when its
/// session attaches.
#[derive(Default)]
pub(super) struct NegativeCache {
    entries: HashMap<String, (Negative, Instant)>,
}

impl NegativeCache {
    /// The remembered outcome for `id` that applies to a request with
    /// `create`, if one is still fresh. An `Absent` entry never applies to
    /// a request that may create the session.
    pub(super) fn get(&mut self, id: &str, create: bool) -> Option<Negative> {
        let now = Instant::now();
        let (negative, at) = *self.entries.get(id)?;
        if now.saturating_duration_since(at) >= NEGATIVE_TTL {
            self.entries.remove(id);
            return None;
        }
        match negative {
            Negative::Absent if create => None,
            other => Some(other),
        }
    }

    /// Remember `negative` for `id`, dropping expired entries and then, at
    /// [`NEGATIVE_CACHE_MAX`], the oldest.
    pub(super) fn put(&mut self, id: &str, negative: Negative) {
        let now = Instant::now();
        if self.entries.len() >= NEGATIVE_CACHE_MAX && !self.entries.contains_key(id) {
            self.entries
                .retain(|_, (_, at)| now.saturating_duration_since(*at) < NEGATIVE_TTL);
            if self.entries.len() >= NEGATIVE_CACHE_MAX
                && let Some(oldest) = self
                    .entries
                    .iter()
                    .min_by_key(|(_, (_, at))| *at)
                    .map(|(id, _)| id.clone())
            {
                self.entries.remove(&oldest);
            }
        }
        self.entries.insert(id.to_string(), (negative, now));
    }

    /// Forget `id` (it attached).
    pub(super) fn forget(&mut self, id: &str) {
        self.entries.remove(id);
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Each credential's share of the on-demand places (#32 PR 6 review M4):
/// `places` divided evenly among the credentials whose scope reaches past
/// the pinned sessions, rounded down, and at least 1. PR 5's rule for
/// `--max-sessions` (`http_guards::credential_share`), for the same reason:
/// rounded down, the shares never add up to more than the places, so every
/// credential can always reach its share by eviction, whatever the others
/// hold.
///
/// The share bounds only eviction. A free place goes to whoever asks, so an
/// idle credential's share is used rather than wasted; at the cap, a
/// credential at or over its share may evict only its own sessions, and one
/// under it may also evict a session of a credential over its share
/// ([`choose_victim`]).
pub(super) fn place_share(places: usize, credentials: usize) -> usize {
    crate::mcp::serve::http_guards::credential_share(places, credentials)
}

/// The session an attach by `requester` may evict to make room, among
/// `slots`' live on-demand sessions (never a pinned one, never one with a
/// call in flight or used within `min_idle`): the least recently used of
/// the requester's own, or, while the requester holds less than `share`, of
/// any credential holding more than its share. `owners` attributes each
/// on-demand session to the credential whose request attached it; a
/// session several credentials use counts against that one only.
pub(super) fn choose_victim(
    slots: &HashMap<String, Slot>,
    owners: &HashMap<String, String>,
    pinned: impl Fn(&str) -> bool,
    requester: &str,
    share: usize,
    min_idle: Duration,
) -> Option<(String, Arc<AttachedSession>)> {
    let held = held_by(slots, owners, &pinned);
    let mine = held.get(requester).copied().unwrap_or(0);
    let now = Instant::now();
    slots
        .iter()
        .filter(|(id, _)| !pinned(id))
        .filter_map(|(id, slot)| match slot {
            Slot::Live(session) => session
                .activity
                .idle_at(now)
                .filter(|idle| *idle >= min_idle)
                .map(|idle| (idle, id, session)),
            _ => None,
        })
        .filter(|(_, id, _)| {
            let owner = owners.get(id.as_str()).map(String::as_str).unwrap_or("");
            owner == requester || (mine < share && held.get(owner).copied().unwrap_or(0) > share)
        })
        // Longest idle first; the id breaks a tie, so the choice is stable.
        .max_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(a.1)))
        .map(|(_, id, session)| (id.clone(), Arc::clone(session)))
}

/// How many on-demand places each credential holds: every on-demand slot
/// that holds or is about to hold a `Memory` (live, detaching, or attaching
/// with its place reserved), by the credential that attached it.
pub(super) fn held_by(
    slots: &HashMap<String, Slot>,
    owners: &HashMap<String, String>,
    pinned: impl Fn(&str) -> bool,
) -> HashMap<String, usize> {
    let mut held: HashMap<String, usize> = HashMap::new();
    for (id, slot) in slots {
        if pinned(id) || !takes_a_place(slot) {
            continue;
        }
        let owner = owners.get(id).cloned().unwrap_or_default();
        *held.entry(owner).or_default() += 1;
    }
    held
}

/// Whether an on-demand slot counts against `max_attached`: it holds a
/// `Memory`, or is about to (an attach that has reserved its place), or is
/// still giving one up (a detach in flight, or an erase, #32 PR 7: an
/// erased session's handle is closed only after the claim). An attach
/// that has not yet passed its existence probe takes no place.
///
/// An `Erasing` slot of an id that was not attached holds no `Memory`, but
/// counts all the same for the few store round trips its erase takes:
/// over-counting for that long only refuses an attach, never lets one past
/// the cap.
pub(super) fn takes_a_place(slot: &Slot) -> bool {
    matches!(
        slot,
        Slot::Live(_) | Slot::Detaching | Slot::Erasing | Slot::Attaching { placed: true, .. }
    )
}

/// The lease releases this process has issued and the store has not answered
/// yet, by session (#313, #395).
///
/// Every release is by holder, and every handle this process attaches to a
/// session has the same holder. The row a release was meant for and the row
/// a later attach of the same session holds are the same row under the same
/// holder (a same-holder acquire is a refresh and keeps the token), so
/// nothing in the row tells the store which of the two a release is for. A
/// release that lands after the next attach has been granted the lease takes
/// that attach's lease: its next heartbeat finds the row released and fences
/// a healthy handle. So while a release of a session is pending here, this
/// process does not ask the store for that session's lease:
///
/// - **every** release goes through [`LeaseReleases::issue_release`]: an
///   abandoned attach's (`SessionRegistry::release_abandoned`, #313), a
///   failed erase's (`registry/erase.rs`), and each handle's own, which the
///   handle issues through the [`LeaseReleaser`](crate::memory::LeaseReleaser)
///   the registry put on its builder: the last step of its close, the release
///   after a close that was abandoned, and the one after a failed startup
///   load (#395);
/// - pending is from [`PendingReleases::begin`], which runs while whatever
///   issues the release still owns the session's slot (an attach's
///   `Attaching`, a detach's `Detaching`, an erase's `Erasing`), so before
///   that slot can be given up, until the store's `release_lease` call has
///   returned (the [`PendingRelease`] is dropped);
/// - the store call runs on a task of its own and is never dropped by its
///   caller: a close's deadline, `ATTACH_TIMEOUT`, `LEASE_RELEASE_GRACE`, a
///   second signal and a panic of the caller each end only the wait for the
///   answer;
/// - the store's answer ends the pending release, `Ok` or `Err`. **An `Err`
///   that is the connection's and not the statement's is a gap that is left**
///   (PostgreSQL, CockroachDB): the connection is gone, but the server may
///   still be running the `UPDATE`, for up to its `statement_timeout` (20 s),
///   and one that commits after the next attach was granted the lease takes
///   that lease. SQLite has no such gap: the statement runs in this process,
///   and its answer is final;
/// - it is a count, not a flag: two releases of one session can be pending at
///   once (a failed load's own, and `release_abandoned`'s for the attach that
///   was cut off while it waited for that one), and the session is free when
///   both are answered;
/// - there is no timer that gives up. A pending release does not expire with
///   the lease row: the row's expiry says nothing about a statement still in
///   flight. A session whose release the store never answers is not attached
///   by this process again (503); see [`LeaseReleases::issue_release`] for
///   the line that says so;
/// - an on-demand attach waits for [`PendingReleases::settled`] before it
///   takes an attach permit or a place, a pinned retry is pushed back while
///   [`PendingReleases::pending`], and `SessionRegistry::acquire` waits
///   again as a backstop. The wait refuses no other session's attach, but
///   the waiting attach is in its slot, unplaced, and counts toward
///   [`unplaced_cap`]: enough sessions waiting at once use that cap up, and
///   the first request for another session then gets 503 until one of them
///   stops waiting.
///
/// The model is `gated` in `formal/LamboProofs/Registry/Step.lean`:
/// `gated_release_no_handle` (a session with a pending release has no
/// handle in its slot) and `gated_release_spares_handles`, and the late
/// releases of #395 are `formal/LamboProofs/Registry/Late.lean`.
///
/// Locked after the slots' lock, never before.
#[derive(Default)]
pub(super) struct PendingReleases {
    counts: parking_lot::Mutex<HashMap<String, usize>>,
    /// Woken whenever a count goes down.
    settled: tokio::sync::Notify,
}

impl PendingReleases {
    /// Open a pending release of `id`. Synchronous, so [`Flight::end`] can
    /// call it under the slots' lock, before it removes the slot.
    pub(super) fn begin(self: &Arc<Self>, id: &str) -> PendingRelease {
        *self.counts.lock().entry(id.to_string()).or_default() += 1;
        PendingRelease {
            releases: Arc::clone(self),
            id: id.to_string(),
        }
    }

    /// How many releases of `id` are pending.
    pub(super) fn count(&self, id: &str) -> usize {
        self.counts.lock().get(id).copied().unwrap_or(0)
    }

    /// Whether a release of `id` is pending.
    pub(super) fn pending(&self, id: &str) -> bool {
        self.count(id) > 0
    }

    /// Resolve once no release of `id` is pending.
    pub(super) async fn settled(&self, id: &str) {
        loop {
            // Registered before the count is read, so a release that ends
            // between the read and the wait still wakes this.
            let settled = self.settled.notified();
            tokio::pin!(settled);
            settled.as_mut().enable();
            if !self.pending(id) {
                return;
            }
            settled.await;
        }
    }
}

/// One pending release ([`PendingReleases`]), held by whatever runs the
/// store call until that call has returned. Dropping it ends the release:
/// the count goes down and the attaches waiting for the session are woken.
pub(super) struct PendingRelease {
    releases: Arc<PendingReleases>,
    id: String,
}

impl Drop for PendingRelease {
    fn drop(&mut self) {
        {
            let mut counts = self.releases.counts.lock();
            if let Some(count) = counts.get_mut(&self.id) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    counts.remove(&self.id);
                }
            }
        }
        self.releases.settled.notify_waiters();
    }
}

/// What a release is issued for: it picks the lines that report the store's
/// answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReleaseOf {
    /// An attach that was given up (`SessionRegistry::release_abandoned`).
    /// Its task always logs the answer: the caller may have stopped waiting.
    AbandonedAttach,
    /// An attached session whose erase failed (`registry/erase.rs`).
    FailedErase,
    /// A handle's own, through its [`LeaseReleaser`](crate::memory::LeaseReleaser):
    /// its close, the release after an abandoned close, or a failed load.
    Handle,
}

impl ReleaseOf {
    /// What the caller was, in a line about an answer it did not wait for.
    fn caller(self) -> &'static str {
        match self {
            Self::AbandonedAttach => "an abandoned attach",
            Self::FailedErase => "a failed erase",
            Self::Handle => "a session close or a failed attach",
        }
    }
}

/// The tasks the process shutdown joins (`SessionRegistry::join_detaches`),
/// behind an `Arc` of their own so [`LeaseReleases`] can track a release's
/// store call without holding the registry.
pub(super) type TrackedTasks = Arc<parking_lot::Mutex<Vec<tokio::task::JoinHandle<()>>>>;

/// Keep `task` in `tasks` for the shutdown to join.
pub(super) fn track_in(tasks: &TrackedTasks, task: tokio::task::JoinHandle<()>) {
    let mut tasks = tasks.lock();
    tasks.retain(|task| !task.is_finished());
    tasks.push(task);
}

/// The one place this process issues a lease release from
/// ([`LeaseReleases::issue_release`], #395), and the hook it puts on every
/// builder so that a handle's own releases are issued here too.
///
/// It holds the pending count and the task list and nothing else: neither
/// the registry nor any `Memory`. A `Memory` keeps an `Arc` of it for its
/// whole life, and the registry keeps every live `Memory`, so an `Arc` of
/// the registry in here would be a cycle.
pub(super) struct LeaseReleases {
    pending: Arc<PendingReleases>,
    tasks: TrackedTasks,
}

impl LeaseReleases {
    pub(super) fn new(pending: Arc<PendingReleases>, tasks: TrackedTasks) -> Self {
        Self { pending, tasks }
    }

    /// Issue `store.release_lease(session, holder)`; the return is the
    /// store's answer, for whoever cares to wait for it.
    ///
    /// When this returns, the release is pending ([`PendingReleases`]; from
    /// `pending` when the caller opened it earlier, under the slots' lock)
    /// and its store call is on a tracked task. So a caller that still owns
    /// the session's slot when it calls this has the release counted before
    /// the slot can be given up, and no `await` lies between the two.
    /// Dropping the receiver drops the wait: the task goes on until the
    /// store has answered and only then ends the pending release. Nothing
    /// aborts the task; the process shutdown joins it for as long as its own
    /// bound allows (`join_tracked_tasks`) and then exits, which drops it with the
    /// runtime: the lease then lapses at its TTL.
    ///
    /// A release the store has not answered after [`ATTACH_TIMEOUT`] gets
    /// one line at ERROR, once, naming the session and what to do. The line
    /// is per release, so a session with two of them pending gets two. Until
    /// the answers come the session is not attached by this process.
    ///
    /// An `Err` is an answer. On PostgreSQL and CockroachDB one that says the
    /// connection failed does not say that the statement did; see
    /// [`PendingReleases`] for what that leaves open.
    ///
    /// Needs a Tokio runtime, as every caller has: each is an `async fn`
    /// being polled.
    pub(super) fn issue_release(
        &self,
        store: Arc<dyn crate::store::GraphStore>,
        session: crate::types::SessionId,
        holder: crate::store::lease::LeaseHolder,
        pending: Option<PendingRelease>,
        of: ReleaseOf,
    ) -> tokio::sync::oneshot::Receiver<Result<(), crate::types::StoreError>> {
        let pending = pending.unwrap_or_else(|| self.pending.begin(session.as_str()));
        let (answer, answered) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let call = store.release_lease(&session, &holder);
            tokio::pin!(call);
            let released = match tokio::time::timeout(ATTACH_TIMEOUT, call.as_mut()).await {
                Ok(released) => released,
                Err(_) => {
                    tracing::error!(
                        session = %session,
                        waited_secs = ATTACH_TIMEOUT.as_secs(),
                        lease_ttl_secs = crate::store::lease::LEASE_TTL.as_secs(),
                        "lambo serve: the store has not answered the release of this session's \
                         lease. Requests for this session get 503 until it does: this serve \
                         does not attach the session again while the release is in flight, \
                         because a release that landed afterwards would take the new attach's \
                         lease. Other sessions do not wait for this release, but a call that \
                         needs the same store connection does, and a SQLite store has only one. \
                         If the store's connection is dead the answer never comes: restart this \
                         serve. The session can then be attached once its lease has lapsed \
                         (lease_ttl_secs after its last renewal)"
                    );
                    // Still not dropped: there is no timer that gives up.
                    call.await
                }
            };
            // The store has answered: the release is no longer pending.
            // Before the caller is woken, so it finds the gate open, unless
            // another release of the session is still with the store.
            let releases = Arc::clone(&pending.releases);
            drop(pending);
            let then = if releases.pending(session.as_str()) {
                "attaches of the session wait for another release the store has not answered yet"
            } else {
                "the session can be attached again"
            };
            match of {
                // Logged here and not by the caller, which may have stopped
                // waiting.
                ReleaseOf::AbandonedAttach => {
                    match &released {
                        Ok(()) => tracing::info!(
                            session = %session,
                            "lambo serve: an attach was abandoned (shutdown or timeout); its \
                             lease, if it took one, is released"
                        ),
                        Err(e) => tracing::warn!(
                            session = %session,
                            error = %e,
                            "lambo serve: an attach was abandoned (shutdown or timeout) and its \
                             lease could not be released; it will lapse at TTL"
                        ),
                    }
                    let _ = answer.send(released);
                }
                // The caller reports the answer it hears. One it stopped
                // waiting for is reported here: the last of them is when
                // the session can be attached again.
                ReleaseOf::FailedErase | ReleaseOf::Handle => {
                    if let Err(unheard) = answer.send(released) {
                        match unheard {
                            Ok(()) => tracing::info!(
                                session = %session,
                                after = of.caller(),
                                "lambo serve: the store answered a lease release its caller had \
                                 stopped waiting for; the lease is released, and {then}"
                            ),
                            Err(e) => tracing::warn!(
                                session = %session,
                                after = of.caller(),
                                error = %e,
                                "lambo serve: the store answered a lease release its caller had \
                                 stopped waiting for with an error; the lease, if it is still \
                                 this serve's, lapses at TTL, and {then}"
                            ),
                        }
                    }
                }
            }
        });
        track_in(&self.tasks, task);
        answered
    }
}

impl crate::memory::LeaseReleaser for LeaseReleases {
    fn release(
        &self,
        store: Arc<dyn crate::store::GraphStore>,
        session: &crate::types::SessionId,
        holder: &crate::store::lease::LeaseHolder,
    ) -> crate::memory::LeaseReleaseAnswer {
        // Issued now, before the future below is ever polled.
        let answered = self.issue_release(
            store,
            session.clone(),
            holder.clone(),
            None,
            ReleaseOf::Handle,
        );
        Box::pin(async move {
            answered.await.unwrap_or_else(|_| {
                Err(crate::types::StoreError::Other(anyhow::anyhow!(
                    "the release of the lease ended without an answer from the store"
                )))
            })
        })
    }
}

/// One on-demand attach in flight, as its task holds it (#32 PR 6 review
/// L1). [`Flight::finish`] removes the slot of an attach that did not end
/// live, records a negative outcome, and wakes every request waiting on it.
/// Dropped without finishing (the task panicked or was aborted), it does
/// the same with [`AttachOutcome::Failed`], so the slot never stays
/// `Attaching` and keeps no place, and no waiter is left without an answer.
pub(super) struct Flight {
    registry: Arc<SessionRegistry>,
    id: String,
    create: bool,
    tx: Option<tokio::sync::watch::Sender<Option<AttachOutcome>>>,
}

impl Flight {
    pub(super) fn new(
        registry: Arc<SessionRegistry>,
        id: String,
        create: bool,
        tx: tokio::sync::watch::Sender<Option<AttachOutcome>>,
    ) -> Self {
        Self {
            registry,
            id,
            create,
            tx: Some(tx),
        }
    }

    /// The session being attached.
    pub(super) fn id(&self) -> &str {
        &self.id
    }

    /// Whether the attach may create the session.
    pub(super) fn create(&self) -> bool {
        self.create
    }

    /// Whether this flight's `done` is the one in `slot` (its own attach,
    /// not a later one for the same id).
    pub(super) fn owns(&self, slot: Option<&Slot>) -> bool {
        match (slot, &self.tx) {
            (Some(Slot::Attaching { done, .. }), Some(tx)) => done.same_channel(&tx.subscribe()),
            _ => false,
        }
    }

    /// End the flight with `outcome`. Its caller has issued whatever
    /// release the attach needed (`SessionRegistry::release_abandoned`)
    /// while the flight still owned its slot, so none is opened here.
    pub(super) fn finish(mut self, outcome: AttachOutcome) {
        self.end(outcome, false);
    }

    /// End the flight with `outcome`. When `release` is set and the slot was
    /// still the flight's own `Attaching` one, which is now removed, the
    /// return is the pending release of the lease the attach may have taken
    /// (#313), for the caller to hand to `release_abandoned`: it is opened
    /// under the slots' lock, before the slot is removed, so no later attach
    /// of the session can start without finding it.
    ///
    /// A `Failed` outcome is remembered (the negative cache) only while the
    /// flight still owns its `Attaching` slot (#32 PR 6 Sonnet review L-a).
    /// The drop guard synthesises `Failed` for any flight that ends without
    /// an outcome, including one that panicked after `admit` had already
    /// made the session live: caching it then would refuse a healthy
    /// session for `NEGATIVE_TTL` once it detaches. When the drop guard
    /// finds the slot live, the attach did succeed, and its waiters are
    /// told so.
    fn end(&mut self, outcome: AttachOutcome, release: bool) -> Option<PendingRelease> {
        let tx = self.tx.take()?;
        let (pending, outcome) = {
            let mut slots = self.registry.slots.lock();
            let mine = matches!(
                slots.get(&self.id),
                Some(Slot::Attaching { done, .. }) if done.same_channel(&tx.subscribe())
            );
            let outcome = match outcome {
                AttachOutcome::Failed if matches!(slots.get(&self.id), Some(Slot::Live(_))) => {
                    AttachOutcome::Attached
                }
                other => other,
            };
            let mut pending = None;
            if outcome != AttachOutcome::Attached && mine {
                if release {
                    pending = Some(self.registry.begin_release(&self.id));
                }
                slots.remove(&self.id);
                self.registry.owners.lock().remove(&self.id);
            }
            let mut negative = self.registry.negative.lock();
            match &outcome {
                AttachOutcome::Attached => negative.forget(&self.id),
                AttachOutcome::Absent if !self.create => negative.put(&self.id, Negative::Absent),
                AttachOutcome::Erased => negative.put(&self.id, Negative::Erased),
                AttachOutcome::Failed if mine => negative.put(&self.id, Negative::Failed),
                AttachOutcome::Absent | AttachOutcome::Busy { .. } | AttachOutcome::Failed => {}
            }
            (pending, outcome)
        };
        // Nobody waiting is fine: the outcome is in the slot already. Sent
        // before, and whatever becomes of, the release: the requests waiting
        // on the flight do not wait for the store.
        let _ = tx.send(Some(outcome));
        pending
    }
}

impl Drop for Flight {
    fn drop(&mut self) {
        if self.tx.is_some() {
            tracing::error!(
                session = %self.id,
                "lambo serve: an on-demand attach ended without an outcome (a panic or an \
                 abort); answering 503 and clearing its slot, unless it is already live"
            );
            // An attach that died while its slot was still `Attaching` may
            // have taken the lease; release it by holder, in the background
            // (a drop cannot wait), tracked so the shutdown joins it. The
            // release is pending from before the slot is removed (#313), so
            // an attach that starts before the task has run still waits for
            // it. A session it already admitted is live and keeps its lease.
            // With no runtime to run the release on, none is issued and
            // none is pending: the lease, if taken, lapses at TTL or is
            // refreshed by this process's next attach.
            let release = tokio::runtime::Handle::try_current().is_ok();
            if let Some(pending) = self.end(AttachOutcome::Failed, release) {
                let registry = Arc::clone(&self.registry);
                let id = self.id.clone();
                let task = tokio::spawn(async move {
                    registry.release_abandoned(&id, Some(pending)).await;
                });
                self.registry.track(task);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn the_negative_cache_expires_skips_absent_for_create_and_is_bounded() {
        let mut cache = NegativeCache::default();
        cache.put("gone", Negative::Erased);
        cache.put("nobody", Negative::Absent);
        assert_eq!(cache.get("gone", true), Some(Negative::Erased));
        assert_eq!(cache.get("nobody", false), Some(Negative::Absent));
        assert_eq!(cache.get("nobody", true), None, "create ignores absent");
        assert_eq!(
            cache.get("nobody", false),
            Some(Negative::Absent),
            "and does not clear it for the others"
        );
        tokio::time::advance(NEGATIVE_TTL).await;
        assert_eq!(cache.get("gone", false), None, "expired");
        cache.forget("nobody");
        assert_eq!(cache.get("nobody", false), None);

        for i in 0..NEGATIVE_CACHE_MAX + 10 {
            cache.put(&format!("s{i}"), Negative::Failed);
            tokio::time::advance(Duration::from_millis(1)).await;
        }
        assert_eq!(cache.len(), NEGATIVE_CACHE_MAX, "bounded");
        assert_eq!(cache.get("s0", false), None, "the oldest went first");
        assert_eq!(
            cache.get(&format!("s{}", NEGATIVE_CACHE_MAX + 9), false),
            Some(Negative::Failed)
        );
    }

    /// #395: a release is counted when it is issued, before its task has
    /// run and before its answer is asked for. Its caller may give the
    /// session's slot up right after, and the next attach reads the count.
    ///
    /// Asserted with no `await` between: on this one-thread runtime the
    /// release's task cannot have run.
    ///
    /// Mutation: open the mark inside the task and both counts are short.
    #[cfg(feature = "store-memory")]
    #[tokio::test]
    async fn a_release_is_counted_when_it_is_issued() {
        use crate::memory::LeaseReleaser;
        use crate::store::lease::LeaseHolder;
        use crate::types::{AgentId, SessionId};
        let store: Arc<dyn crate::store::GraphStore> = Arc::new(crate::store::MemoryStore::new());
        let pending = Arc::new(PendingReleases::default());
        let releases = LeaseReleases::new(Arc::clone(&pending), TrackedTasks::default());
        let session = SessionId::new("counted");
        let holder = LeaseHolder::for_this_process(&AgentId::new("agent-a"));

        let issued = releases.issue_release(
            Arc::clone(&store),
            session.clone(),
            holder.clone(),
            None,
            ReleaseOf::FailedErase,
        );
        assert_eq!(pending.count("counted"), 1, "an erase's");
        let hooked = releases.release(store, &session, &holder);
        assert_eq!(pending.count("counted"), 2, "and a handle's own");

        issued.await.expect("an answer").expect("released");
        hooked.await.expect("released");
        assert_eq!(pending.count("counted"), 0, "until the store has answered");
    }

    #[test]
    fn the_unplaced_cap_is_twice_max_attached_and_at_least_one() {
        assert_eq!(unplaced_cap(16), 32);
        assert_eq!(unplaced_cap(1), 2);
        assert_eq!(unplaced_cap(0), 1);
        assert_eq!(unplaced_cap(usize::MAX), usize::MAX);
    }

    #[test]
    fn the_place_share_is_pr5s_rule() {
        assert_eq!(place_share(15, 1), 15);
        assert_eq!(place_share(15, 2), 7);
        assert_eq!(place_share(15, 4), 3);
        assert_eq!(place_share(2, 5), 1, "at least one");
        assert_eq!(place_share(0, 3), 1);
    }
}

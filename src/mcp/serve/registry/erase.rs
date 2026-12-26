//! Erasing a session from a running serve (#32 PR 7, design §6.3): the
//! deferred #23 surface, in the process that holds the session.
//!
//! [`SessionRegistry::erase`] is the one entry point; the admin route
//! (`super::super::admin`) authorizes the caller and checks the confirm
//! before it is reached, so nothing here sees an unauthorized request.
//!
//! # An attached session: fence, quiesce, then erase as the holder
//!
//! 1. The slot becomes [`Slot::Erasing`], claimed while every attach
//!    permit is held (#32 PR 7 review H1), so no attach is between its
//!    acquire and its admission: new requests get 503 (#32 PR 7 review L3)
//!    and no attach or background retry starts for the id. An on-demand
//!    attach in flight (`Slot::Attaching`) is answered 503, like a detach,
//!    and so is an erase that waited [`ERASE_PERMIT_WAIT`] for the permits
//!    without getting them (an attach of another session still in flight).
//! 2. The session's lease watcher is stopped, so the fence below is not
//!    booked as a lost lease and does not spawn a detach.
//! 3. The handle is fenced **in this process only**
//!    ([`Memory::fence_for_erase`]): every read and write of it is refused
//!    with the #23 erased error from here, and its close will neither flush
//!    nor release the lease. The lease row is untouched, so it stays this
//!    process's and no other writer can acquire the session.
//! 4. Its MCP sessions end (the detach's stage 1), it is closed (stages 3
//!    and 4: the write pipeline quiesced, the writers gate drained, every
//!    background task aborted **and joined**, the in-RAM tail discarded),
//!    its watcher stopped (5) and its endpoint released (6). A close
//!    abandoned before its fenced branch (a write holding the writers gate
//!    past `CLOSE_FLUSH_GRACE`, or a second signal) has joined nothing, so
//!    the tasks are then stopped and joined without the gate
//!    (`Memory::stop_tasks_for_erase`, #32 PR 7 review M1).
//! 5. `store.erase_session(id, mem.lease_holder())`: the #23 gate admits
//!    the eraser's own live lease, the transaction deletes every row and
//!    writes the tombstone, and the recall tier (#18) sweeps the index.
//! 6. The slot becomes [`Slot::Erased`].
//!
//! Why the fence and the close come **before** the erase, where design
//! §6.3 erases first and fences after the commit: both keep the design's
//! point (no lease gap, the lease is never released), and this order also
//! guarantees nothing of the session is running while the erase runs. A
//! flush that committed just before the erase cannot then mirror into the
//! recall index after the erase swept it, and no write-queue worker,
//! intent replay (#11) or image intent (#22) is mid-job. The store's
//! fence (`store::erase::check_fence`) is then a second line, not the only
//! one: a straggler from this handle meets the tombstone and is refused.
//! The recall cache (#14), the access dirty set (#30) and the graph's
//! vectors (#8) are per-`Memory` and go with the handle, which nothing
//! holds once the request ends. The `--ledger` file is not scrubbed (#23
//! user decision).
//!
//! The cost of that order: an erase that fails before its commit (a store
//! error) has already discarded the RAM tail, which the caller was deleting
//! anyway. The lease is then released, holder-scoped, and a pinned session
//! goes back to [`Slot::HeldElsewhere`], so the retry loop serves it again
//! from what is durable.
//!
//! # A session that is not attached
//!
//! The store erase runs with the CLI's eraser identity. The slot was
//! claimed under every attach permit, so no background attach of the id was
//! in flight then, and none starts over the `Erasing` slot after. A live
//! lease under a different identity returns [`EraseAnswer::HeldElsewhere`]
//! (409). That identity can belong to this serve after it detaches a session.
//! A repeat finds the tombstone and reports `already_absent`.
//!
//! # A one-session serve
//!
//! Its fence ends the process (`LeaseLossPolicy::ExitProcess`, JE2E-4), so
//! erasing its only session answers the request and then winds the process
//! down: there is nothing left for it to serve. The fence latches quietly
//! and wakes the wind-down only once the erase has its answer (#32 PR 7
//! review L1), so the transport drain does not race the response. The
//! shutdown waits up to `CLOSE_GRACE` for an erase in flight, and an erase
//! still running [`ERASE_SHUTDOWN_GRACE`] after the shutdown took the
//! attached set is cut short with an unknown outcome.

use std::sync::Arc;
use std::time::Duration;

use std::sync::Weak;
use std::time::Instant;

use super::{Negative, PreviousHandle, SessionRegistry, Slot, PINNED_RETRY};
use crate::mcp::serve::session::AttachedSession;
use crate::mcp::serve::shutdown::{
    close_bounded, CLOSE_FLUSH_GRACE, CLOSE_GRACE, LEASE_RELEASE_GRACE, SHUTDOWN_GRACE,
};
use crate::mcp::serve::stages::{ShutdownProgress, Stage};
use crate::memory::Memory;
use crate::store::erase::{read_tombstone, Tombstone};
use crate::store::lease::LeaseHolder;
use crate::store::{EraseOutcome, EraseReport, GraphStore};
use crate::types::{AgentId, LamboError, SessionId, StoreError};

/// How long an erase in flight may go on once the process shutdown has
/// taken the attached set (#32 PR 7 review L1): what one session's close
/// gets, so it ends inside the shutdown's wait for the detaches, which ends
/// `CLOSE_GRACE` after the shutdown asked for that set (`close_holder`).
pub(in crate::mcp::serve) const ERASE_SHUTDOWN_GRACE: Duration = CLOSE_FLUSH_GRACE;

const _: () = assert!(
    ERASE_SHUTDOWN_GRACE.as_secs() < CLOSE_GRACE.as_secs(),
    "an erase cut short by the shutdown must end inside the shutdown's CLOSE_GRACE wait"
);

/// How long an erase waits for every attach permit before it claims the
/// slot (#32 PR 7 review L1). An attach in flight holds its permit for up
/// to `ATTACH_TIMEOUT` (60 s), and the permits are a FIFO semaphore, so an
/// unbounded wait would stall the admin request and queue every later
/// attach of any session behind it. Past this the erase answers 503 with
/// `Retry-After` and has claimed nothing.
pub(in crate::mcp::serve) const ERASE_PERMIT_WAIT: Duration = Duration::from_secs(10);

/// What [`SessionRegistry::erase`] answers. The admin route maps each to its
/// HTTP status.
#[derive(Debug)]
pub(in crate::mcp::serve) enum EraseAnswer {
    /// The store committed (200). `already_absent` on a repeat.
    Erased(EraseReport),
    /// A live lease under a different holder identity prevents erasure (409).
    /// A detached session can still carry this serve's holder identity.
    HeldElsewhere { holder: String, age: Duration },
    /// The session is being erased, attached or detached right now, an
    /// attach in flight kept the permits past [`ERASE_PERMIT_WAIT`], or the
    /// serve is shutting down (503 with `Retry-After`).
    Busy { retry_after: Duration },
    /// The store refused or failed (500). `erased` is what the lease row
    /// read back says: [`Tombstone::Yes`] when the session is durably erased
    /// and only a later step (the recall index sweep) failed, `No` when
    /// nothing was erased, and `Unknown` when the read-back failed too
    /// (#32 PR 7 review L2). A repeat is safe in every case.
    Failed {
        error: StoreError,
        erased: Tombstone,
    },
}

impl SessionRegistry {
    /// Erase session `id` from this process (design §6.3). See the module
    /// docs for the order and why. The caller has authorized the request
    /// (`erase` capability, `id` in scope) and checked the confirm.
    ///
    /// Runs on a task of its own, so a client that hangs up does not stop
    /// it between its fence and its commit. The process shutdown waits for
    /// it beside the detaches, up to `CLOSE_GRACE` (#32 PR 7 review L1):
    /// once the shutdown has taken the attached set, the erase gets
    /// [`ERASE_SHUTDOWN_GRACE`] more, which ends inside that wait, and is
    /// then cut short with an unknown outcome (the store's transaction is
    /// atomic, and a repeat finishes it). A second shutdown signal ends the
    /// wait `LEASE_RELEASE_GRACE` later, and an erase still running then goes
    /// with the process (#395), its outcome as unknown. An erase asked for
    /// once the shutdown has begun is 503.
    pub(in crate::mcp::serve) async fn erase(self: &Arc<Self>, id: &str) -> EraseAnswer {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let registry = Arc::clone(self);
        let owned = id.to_string();
        let started = self.track_unless_closing(|| {
            tokio::spawn(async move {
                // Declared before the answer is sent and dropped after it,
                // so the fence's wake-up strictly follows the hand-off
                // (#32 PR 7 review I1), on every way out.
                let announce = AnnounceOnDrop::default();
                let answer = tokio::select! {
                    biased;
                    answer = registry.erase_now(&owned, &announce) => answer,
                    () = registry.erase_cut_off() => {
                        tracing::warn!(
                            session = %owned,
                            grace_secs = ERASE_SHUTDOWN_GRACE.as_secs(),
                            "lambo serve: the shutdown cut an erase short; its outcome is unknown \
                             (the store's erase is one transaction: repeat it with lambo \
                             erase-session, which is idempotent)"
                        );
                        EraseAnswer::Failed {
                            error: StoreError::Other(anyhow::anyhow!(
                                "the server shut down before the erase finished"
                            )),
                            erased: Tombstone::Unknown,
                        }
                    }
                };
                let _ = tx.send(answer);
                drop(announce);
            })
        });
        if !started {
            return EraseAnswer::Busy {
                retry_after: Duration::from_secs(1),
            };
        }
        rx.await.unwrap_or_else(|_| EraseAnswer::Failed {
            error: StoreError::Invariant("the erase task ended without an answer".into()),
            erased: Tombstone::Unknown,
        })
    }

    /// Resolve [`ERASE_SHUTDOWN_GRACE`] after the process shutdown takes
    /// the attached set; never before it.
    async fn erase_cut_off(&self) {
        self.closed().await;
        tokio::time::sleep(ERASE_SHUTDOWN_GRACE).await;
    }

    /// [`SessionRegistry::erase`]'s body, on its task.
    async fn erase_now(self: &Arc<Self>, id: &str, announce: &AnnounceOnDrop) -> EraseAnswer {
        let busy = EraseAnswer::Busy {
            retry_after: Duration::from_secs(1),
        };
        // Every attach permit before the claim (#32 PR 7 review H1), as the
        // shutdown takes them before its close set: no attach of any id is
        // then between its acquire and its admission, so none can admit
        // over the claim below, or leave a lease this erase would meet as
        // another holder's. Raced against the shutdown, which wants them too,
        // and bounded by `ERASE_PERMIT_WAIT` (#32 PR 7 review L1): the
        // semaphore is FIFO, so while this waits every later attach queues
        // behind it. Timed out, the pending acquire is dropped, which takes
        // no permit and gives its queue place back, and nothing is claimed.
        let permits = tokio::select! {
            biased;
            () = self.closed() => return busy,
            permits = tokio::time::timeout(
                ERASE_PERMIT_WAIT,
                self.attach_permits.acquire_many(self.permit_count),
            ) => permits,
        };
        let Ok(Ok(permits)) = permits else {
            if permits.is_err() {
                tracing::warn!(
                    session = %id,
                    wait_secs = ERASE_PERMIT_WAIT.as_secs(),
                    "lambo serve: an attach in flight held its permit past the erase's wait; \
                     answering 503 (nothing was claimed or erased)"
                );
            }
            return busy;
        };
        if self.is_closing() {
            return busy;
        }
        // Claim the slot. Everything after this sees `Erasing`.
        let (attached, prior) = {
            let mut slots = self.slots.lock();
            match slots.get(id) {
                // An on-demand attach in flight (#32 PR 6) is answered like
                // a detach: its own outcome decides the slot, and a retry
                // after it finds the session live or absent.
                Some(Slot::Erasing | Slot::Detaching | Slot::Attaching { .. }) => return busy,
                Some(Slot::Live(session)) => {
                    let session = Arc::clone(session);
                    slots.insert(id.to_string(), Slot::Erasing);
                    (Some(session), None)
                }
                _ => (None, slots.insert(id.to_string(), Slot::Erasing)),
            }
        };
        // Claimed, `Erasing` keeps every later attach of this id away: the
        // pinned retry's guard skips it, and a request finds it not
        // attachable (`answer_for`). The permits are not needed past here,
        // so no other session's attach waits on this erase.
        drop(permits);
        match attached {
            Some(session) => self.erase_attached(id, session, announce).await,
            None => self.erase_unattached(id, prior).await,
        }
    }

    /// Steps 2 to 6 of the module docs for a live session.
    async fn erase_attached(
        self: &Arc<Self>,
        id: &str,
        session: Arc<AttachedSession>,
        announce: &AnnounceOnDrop,
    ) -> EraseAnswer {
        tracing::info!(session = %id, "lambo serve: erasing an attached session");
        // Step 2, then 3: no watcher left to read the fence as a lost lease.
        session.tasks.stop();
        session.mem.fence_for_erase();
        // The fence's wake-up waits for the erase's answer (#32 PR 7 review
        // L1): a one-session serve winds down on it, and its transport
        // drain would otherwise race the response. `announce` is the erase
        // task's, which sends it once the answer is handed to the request
        // (review I1), on every way out, a cut-off or a panic included.
        announce.arm(&session.mem);
        // Step 4: the detach's per-session stages, under its own record.
        let progress = ShutdownProgress::for_session(id);
        progress.begin(Stage::TransportDrain);
        tokio::select! {
            drained = tokio::time::timeout(SHUTDOWN_GRACE, session.close_mcp_sessions()) => {
                if drained.is_err() {
                    tracing::warn!(
                        session = %id,
                        grace_secs = SHUTDOWN_GRACE.as_secs(),
                        "lambo serve: MCP sessions did not end within the grace window; erasing \
                         anyway (the handle is fenced, so they can no longer read or write)"
                    );
                }
            }
            () = self.closed() => {}
        }
        progress.end(Stage::TransportDrain);
        progress.begin(Stage::SessionClose);
        // A fenced close always errs (it refuses to flush): that refusal
        // is the point here, and `Memory::close` has logged it. Its fenced
        // branch aborted and joined the background tasks. An abandoned
        // close (`close_bounded`'s `Config` error: stuck behind a write
        // holding the writers gate past `CLOSE_FLUSH_GRACE`, or a second
        // signal) never reached that branch, so its tasks are stopped and
        // joined here before the erase (#32 PR 7 review M1): a flush past
        // its store commit must not mirror into the recall index after the
        // erase swept it. A fenced close releases nothing, so it is never cut
        // in its lease release, which `close_bounded` answers without that
        // error (#395).
        if let Err(LamboError::Config(why)) = close_bounded(&session.mem, &self.early).await {
            tracing::warn!(
                session = %id,
                reason = %why,
                "lambo serve: the erase's close was abandoned; stopping the session's tasks \
                 before erasing it"
            );
            session.mem.stop_tasks_for_erase().await;
        }
        progress.end(Stage::SessionClose);
        progress.run(Stage::EventPumpAbort, || session.tasks.event_pump.abort());
        progress.run(Stage::BackgroundTasks, || session.tasks.stop());
        progress.begin(Stage::EndpointRelease);
        session.release_endpoint().await;
        progress.end(Stage::EndpointRelease);
        progress.complete();

        // Step 5, as the holder whose lease the store still shows.
        let store = Arc::clone(session.mem.store());
        let holder = session.mem.lease_holder().clone();
        let previous = Arc::downgrade(&session.mem);
        drop(session);
        let sid = SessionId::new(id);
        let outcome = store.erase_session(&sid, &holder).await;
        match outcome {
            Ok(EraseOutcome::Erased(report)) => {
                self.finish_erased(id, &report);
                EraseAnswer::Erased(report)
            }
            Ok(EraseOutcome::Held { current, age }) => {
                // The lease lapsed while the close ran and another writer
                // took it: that writer owns the session now. Not erased.
                tracing::warn!(
                    session = %id,
                    holder = %current.holder,
                    "lambo serve: the erase found the session held by another writer after this \
                     process closed it; nothing was erased"
                );
                self.after_failed_attached(id, previous);
                EraseAnswer::HeldElsewhere {
                    holder: current.holder,
                    age,
                }
            }
            Err(error) => {
                let erased = read_tombstone(store.as_ref(), &sid).await;
                if erased == Tombstone::Yes {
                    self.mark_erased(id);
                    tracing::error!(
                        session = %id,
                        error = %error,
                        "lambo serve: the session was erased from the durable store, but a later \
                         step failed; repeat the erase to finish it"
                    );
                    return EraseAnswer::Failed { error, erased };
                }
                if erased == Tombstone::No {
                    tracing::error!(
                        session = %id,
                        error = %error,
                        "lambo serve: erasing an attached session failed before the store \
                         committed; nothing was erased, and its in-memory tail was discarded by \
                         the fence"
                    );
                } else {
                    // #32 PR 7 review L2: the read-back failed too, so the
                    // store may have committed. Never "nothing was erased".
                    tracing::error!(
                        session = %id,
                        error = %error,
                        "lambo serve: erasing an attached session failed and its outcome is \
                         unknown (the lease row could not be read back); its in-memory tail was \
                         discarded by the fence. Repeat the erase: it is idempotent"
                    );
                }
                // Hand the lease back so the session can be served again
                // from what is durable (holder-scoped: a no-op if it lapsed,
                // or if the erase did commit and the row is the tombstone).
                // Only here, where the store erred: on `Held` above the row
                // was read as another writer's, and nothing is sent.
                //
                // Issued while the slot is still this erase's `Erasing`, and
                // pending from then until the store has answered (#395).
                // `LEASE_RELEASE_GRACE` bounds this wait and nothing else:
                // the store call is not dropped with it, and an attach of
                // the session waits for the answer once the slot is given up
                // below.
                let released = self.issue_erase_release(store, id, holder);
                match tokio::time::timeout(LEASE_RELEASE_GRACE, released).await {
                    Ok(Ok(Ok(()))) => {}
                    Ok(Ok(Err(release_error))) => tracing::warn!(
                        session = %id,
                        error = %release_error,
                        "lambo serve: could not release the lease after a failed erase; it will \
                         lapse at TTL"
                    ),
                    // A panic in the store call; its pending mark went with it.
                    Ok(Err(_)) => tracing::warn!(
                        session = %id,
                        "lambo serve: the release of the lease after a failed erase ended \
                         without an answer; it will lapse at TTL"
                    ),
                    Err(_) => tracing::warn!(
                        session = %id,
                        grace_secs = LEASE_RELEASE_GRACE.as_secs(),
                        "lambo serve: the store has not answered the release of the lease after \
                         a failed erase; the release is still in flight, and a later attach of \
                         this session waits until the store has answered it"
                    ),
                }
                // A retry, or the next request, reads the row and finds out.
                self.after_failed_attached(id, previous);
                EraseAnswer::Failed { error, erased }
            }
        }
    }

    /// Erase a session with no attached handle using the CLI's eraser
    /// identity. Restore `prior` when the store refuses the erase.
    async fn erase_unattached(self: &Arc<Self>, id: &str, prior: Option<Slot>) -> EraseAnswer {
        let Some(store) = self.shared_store() else {
            self.restore(id, prior);
            return EraseAnswer::Failed {
                error: StoreError::Capability("this serve has no store to erase from".into()),
                erased: Tombstone::No,
            };
        };
        let sid = SessionId::new(id);
        let eraser =
            LeaseHolder::for_this_process(&AgentId::new(crate::cli::erase_session::ERASER_AGENT));
        // No attach of this id runs meanwhile: none was in flight at the
        // claim, and none starts over an `Erasing` slot.
        let outcome = store.erase_session(&sid, &eraser).await;
        match outcome {
            Ok(EraseOutcome::Erased(report)) => {
                self.finish_erased(id, &report);
                EraseAnswer::Erased(report)
            }
            Ok(EraseOutcome::Held { current, age }) => {
                self.restore(id, prior);
                EraseAnswer::HeldElsewhere {
                    holder: current.holder,
                    age,
                }
            }
            Err(error) => {
                let erased = read_tombstone(store.as_ref(), &sid).await;
                if erased == Tombstone::Yes {
                    self.mark_erased(id);
                } else {
                    // Not erased, or not known (#32 PR 7 review L2): the
                    // slot it had, whose next attach reads the row again.
                    self.restore(id, prior);
                }
                tracing::error!(
                    session = %id,
                    error = %error,
                    erased = ?erased,
                    "lambo serve: erasing a session failed"
                );
                EraseAnswer::Failed { error, erased }
            }
        }
    }

    /// The store committed: `id` is recorded erased (see
    /// [`SessionRegistry::mark_erased`]).
    fn finish_erased(&self, id: &str, report: &EraseReport) {
        self.mark_erased(id);
        tracing::info!(
            session = %id,
            already_absent = report.already_absent,
            rows = report.removed.rows(),
            fence_token = report.fence_token,
            "lambo serve: session erased"
        );
    }

    /// Record that `id` is erased. A pinned session's slot becomes
    /// [`Slot::Erased`], so its map stays bounded by the pinned set. Any
    /// other id loses its slot and its owner (#32 PR 6's `owners`), and the
    /// negative cache answers it `Erased` (bounded and expiring, PR 6's
    /// `NegativeCache`); after that the on-demand probe finds the tombstone
    /// again. Either way the store's tombstone is what refuses a later
    /// attach.
    ///
    /// The slot is changed only while it is still this erase's `Erasing`
    /// (the conditional final write PR 6's detach uses).
    fn mark_erased(&self, id: &str) {
        let mut slots = self.slots.lock();
        let ours = matches!(slots.get(id), Some(Slot::Erasing));
        if self.is_pinned(id) {
            if ours {
                slots.insert(id.to_string(), Slot::Erased);
            }
            return;
        }
        if ours {
            slots.remove(id);
            self.owners.lock().remove(id);
        }
        self.negative.lock().put(id, Negative::Erased);
    }

    /// An attached session whose erase did not commit, while its slot is
    /// still this erase's `Erasing`: a pinned session is retried in the
    /// background like any detached one, and an on-demand one loses its slot
    /// and its owner, so its next request attaches it again. Either waits
    /// for the old handle to go first (`previous`, as after a detach).
    fn after_failed_attached(&self, id: &str, previous: Weak<Memory>) {
        let mut slots = self.slots.lock();
        if !matches!(slots.get(id), Some(Slot::Erasing)) {
            return;
        }
        let previous = PreviousHandle {
            mem: previous,
            detached_at: Instant::now(),
        };
        if self.is_pinned(id) {
            slots.insert(
                id.to_string(),
                Slot::HeldElsewhere {
                    retry_at: Instant::now() + PINNED_RETRY,
                    previous: Some(previous),
                    warned: false,
                },
            );
            return;
        }
        slots.remove(id);
        self.owners.lock().remove(id);
        drop(slots);
        if previous.mem.strong_count() > 0 {
            self.previous.lock().insert(id.to_string(), previous);
        }
    }

    /// Put back the slot an erase that changed nothing replaced, while it
    /// is still this erase's `Erasing`.
    fn restore(&self, id: &str, prior: Option<Slot>) {
        let mut slots = self.slots.lock();
        if !matches!(slots.get(id), Some(Slot::Erasing)) {
            return;
        }
        match prior {
            Some(slot) => {
                slots.insert(id.to_string(), slot);
            }
            None => {
                slots.remove(id);
            }
        }
    }

    /// Mark pinned session `id` erased at startup: its attach met the
    /// tombstone (#32 PR 4 note for PR 7). The other sessions are served.
    pub(in crate::mcp::serve) fn mark_erased_at_start(&self, id: &str) {
        tracing::warn!(
            session = %id,
            "lambo serve: a pinned session was erased; serving the other sessions (requests for \
             it get the erased refusal)"
        );
        self.slots.lock().insert(id.to_string(), Slot::Erased);
    }

    /// Whether `id`'s lease row is the erasure tombstone: the typed check an
    /// attach error is classified by (#23: never the message). `false` when
    /// there is no store to ask or the read fails.
    pub(in crate::mcp::serve) async fn is_tombstoned(&self, id: &str) -> bool {
        match self.shared_store() {
            Some(store) => {
                read_tombstone(store.as_ref(), &SessionId::new(id)).await == Tombstone::Yes
            }
            None => false,
        }
    }

    /// The store every session shares, set at construction (#32 PR 7
    /// review L4).
    fn shared_store(&self) -> Option<Arc<dyn GraphStore>> {
        self.store.clone()
    }
}

/// Wakes whatever waits on an erased handle's fence when dropped
/// ([`Memory::announce_fence`]), after a quiet [`Memory::fence_for_erase`].
/// Owned by the erase task and dropped after its answer is sent, so the
/// wake-up strictly follows the hand-off (#32 PR 7 review I1); armed by
/// [`SessionRegistry::erase_attached`] once it has fenced the handle.
///
/// Holds the handle weakly, so the erase does not keep it alive: a waiter
/// on the fence ([`Memory::lease_lost_latched`]) borrows the handle, so if
/// it is gone no one is waiting.
#[derive(Default)]
struct AnnounceOnDrop(parking_lot::Mutex<Option<Weak<Memory>>>);

impl AnnounceOnDrop {
    fn arm(&self, mem: &Arc<Memory>) {
        *self.0.lock() = Some(Arc::downgrade(mem));
    }
}

impl Drop for AnnounceOnDrop {
    fn drop(&mut self) {
        if let Some(mem) = self.0.get_mut().take().and_then(|w| w.upgrade()) {
            mem.announce_fence();
        }
    }
}

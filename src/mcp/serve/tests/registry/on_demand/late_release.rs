//! #395: every lease release of the serve counts as pending until the store
//! has answered it, and no attach of the session starts meanwhile.
//!
//! #313 gave that rule to `release_abandoned`. These are the other releases:
//! the last step of a close (every idle detach and eviction), the bounded
//! release after a close that was abandoned, a failed erase's, and a failed
//! load's own. Each test parks the store's `release_lease`
//! (`StoreCalls::park_releases_of`): as with a real store, the statement
//! lands when the test lets it go, whether or not its caller still waits.
//!
//! Each site's test ends in [`the_next_attach_waits_for_the_release`]. It
//! reads what the next attach did while the release was parked, then lets the
//! release land and runs a heartbeat, and only then asserts on what it read.
//! So with the fix undone the test fails where the bug hurts: the release
//! lands on the new handle's lease and the heartbeat fences a healthy
//! session.

use super::super::pinned_serve::EraseFault;
use super::*;
use crate::graph::derive::ParentOf;
use crate::mcp::serve::registry::{EraseAnswer, ATTACH_TIMEOUT};
use crate::mcp::serve::shutdown::{CLOSE_FLUSH_GRACE, CLOSE_GRACE, LEASE_RELEASE_GRACE};
use crate::types::ConceptType;

/// Tokio's timers round up to the millisecond.
const SLACK: Duration = Duration::from_millis(100);

/// Attach `id` on demand and hand back a weak handle on its `Memory`, to
/// tell when the detached handle is gone.
async fn attach(od: &OnDemand, id: &str) -> std::sync::Weak<Memory> {
    let routed = od.registry.get_or_attach(id, asking("maker", true)).await;
    assert!(matches!(routed.lookup, Lookup::Live(_)), "{id} attaches");
    drop(routed);
    Arc::downgrade(&od.attached(id).expect("attached").mem)
}

/// Detach the idle session `id` as the sweeper does, and return how long the
/// detach took on the paused clock: a close that does not finish is cut at
/// its deadline. Real clock on entry and exit.
async fn detach_idle(od: &OnDemand, id: &str) -> Duration {
    let expected = Arc::downgrade(&od.attached(id).expect("attached"));
    tokio::time::pause();
    let started = tokio::time::Instant::now();
    od.registry.detach(id, DetachReason::Idle, expected).await;
    let took = started.elapsed();
    tokio::time::resume();
    assert!(
        matches!(od.registry.lookup(id), Lookup::NotHosted),
        "the detach gave its slot up"
    );
    took
}

/// The detached handle is gone, so the next attach does not wait for it
/// (`PreviousHandle`): what it waits for is the release.
async fn the_old_handle_is_gone(mem: &std::sync::Weak<Memory>) {
    until(Duration::from_secs(10), "the detached handle to go", || {
        mem.strong_count() == 0
    })
    .await;
}

/// The other writer.
fn other_writer() -> LeaseHolder {
    LeaseHolder::for_this_process(&AgentId::new("another-writer"))
}

/// The other writer takes `id`'s lease from the serve, as after a lapse: the
/// row is another holder's at the next token.
async fn the_lease_is_lost(od: &OnDemand, id: &str) {
    let session = SessionId::new(id);
    od.store.force_expire_lease(&session);
    let taken = od
        .store
        .acquire_lease(&session, &other_writer(), LEASE_TTL)
        .await
        .expect("acquire");
    assert!(
        matches!(taken, crate::store::LeaseOutcome::Acquired(_)),
        "the other writer takes the lapsed lease"
    );
}

/// The other writer is done with `id`.
async fn the_other_writer_releases(od: &OnDemand, id: &str) {
    od.store
        .release_lease(&SessionId::new(id), &other_writer())
        .await
        .expect("release");
    assert_eq!(od.lease(id).await.holder, RELEASED_HOLDER);
}

/// `id` has given its slot up with `pending` releases of its lease parked in
/// the store, and is asked for again. The attach must wait: it asks the
/// store for nothing while the release is in flight, goes on when the store
/// has answered, and its handle then keeps its lease over a heartbeat.
///
/// What the attach did while the release was parked is read first and
/// asserted last, after the heartbeat. Without the rule the attach is
/// granted the lease at once, the release lands on it, and the heartbeat's
/// assertion is the one that fails.
async fn the_next_attach_waits_for_the_release(od: &OnDemand, id: &str, pending: usize) {
    let asked = |od: &OnDemand| (od.count("read_lease", id), od.count("acquire_lease", id));
    let (before, landed) = (asked(od), od.calls.landed_releases());
    tokio::time::pause();
    let second = request(od, id);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let attached_early = od.attached(id).is_some();
    let asked_early = asked(od) != before;
    let waiting = matches!(od.registry.lookup(id), Lookup::Unavailable { .. });
    let counted = od.registry.pending_releases(id);
    assert_eq!(
        od.calls.landed_releases(),
        landed,
        "the release is still parked"
    );

    od.calls.let_releases_go();
    tokio::time::resume();
    let answer = tokio::time::timeout(Duration::from_secs(10), second)
        .await
        .expect("the attach goes on once the store has answered the release")
        .expect("the request task");
    assert!(
        matches!(answer, Lookup::Live(_)),
        "attached after the release"
    );
    drop(answer);
    until(
        Duration::from_secs(10),
        "the parked release to land",
        || od.calls.landed_releases() == landed + 1 && od.registry.pending_releases(id) == 0,
    )
    .await;
    survives_a_heartbeat(od, id).await;

    assert!(
        !attached_early,
        "attached while a release of the session's lease was still in flight"
    );
    assert!(
        !asked_early,
        "the waiting attach asks the store for nothing"
    );
    assert!(waiting, "the attach was waiting (503 meanwhile)");
    assert_eq!(counted, pending, "every release in flight is counted");
}

/// The fourth site, and the common one: every idle detach and eviction
/// closes its session under `CLOSE_FLUSH_GRACE`, and the close's last step is
/// the lease release. A close cut there has marked its lease released, so
/// the bounded release that follows an abandoned close returns at once and
/// the slot is given up with the first release in flight. Before the fix the
/// next attach refreshed the row (same holder, same token), the release
/// landed on it, and the next heartbeat fenced the healthy handle.
///
/// Meanwhile another session attaches without waiting: the gate is per
/// session.
///
/// Mutation: build the session without the registry's `LeaseReleaser`
/// (`SessionRegistry::acquire`), and the heartbeat fences the second handle.
#[tokio::test]
async fn a_close_cut_in_its_lease_release_does_not_take_the_next_attachs_lease() {
    let od = OnDemand::start(16, Duration::from_secs(900), 0).await;
    let (id, other) = ("od-u-late-close", "od-u-late-close-other");
    let mem = attach(&od, id).await;
    od.calls.park_releases_of(id);
    let took = detach_idle(&od, id).await;
    assert!(
        (CLOSE_FLUSH_GRACE..CLOSE_FLUSH_GRACE + SLACK).contains(&took),
        "the close was cut at its deadline, in its release, and nothing waited after it: \
         {took:?}"
    );
    assert_eq!(od.count("release_lease", id), 1, "the close's own release");
    assert_eq!(od.lease(id).await.holder, serve_holder(), "not landed yet");
    the_old_handle_is_gone(&mem).await;

    let routed = tokio::time::timeout(
        Duration::from_secs(10),
        od.registry.get_or_attach(other, asking("maker", true)),
    )
    .await
    .expect("another session's attach does not wait for this session's release");
    assert!(matches!(routed.lookup, Lookup::Live(_)), "{other} attaches");
    drop(routed);

    the_next_attach_waits_for_the_release(&od, id, 1).await;
    assert_eq!(od.count("release_lease", id), 1, "one release in all");
    od.close().await;
}

/// The same detach, as its operator reads it. The close is cut in its last
/// step, after its flush, so nothing is lost: no line says that a tail is,
/// the session is reported closed with its tail durable, one line says that
/// the release is still in flight, and the write is in the store.
///
/// Mutation: drop the record in `Memory::finish_close` and the detach logs
/// "the un-flushed tail is LOST" and "final flush failed — tail lost" over a
/// write that is in the store.
#[tokio::test]
async fn a_detach_cut_in_its_release_reports_no_lost_tail() {
    let (logs, _guard) = crate::test_util::capture_logs(tracing::Level::INFO);
    let od = OnDemand::start(16, Duration::from_secs(900), 0).await;
    let (id, fact) = ("od-u-cut-durable", "a fact the detach must flush");
    attach(&od, id).await;
    od.attached(id)
        .expect("attached")
        .mem
        .derive(&[(fact, ConceptType::Entity)], &ParentOf::none())
        .await
        .expect("derive");
    od.calls.park_releases_of(id);
    let took = detach_idle(&od, id).await;
    assert!(
        took >= CLOSE_FLUSH_GRACE,
        "the close was cut at its deadline"
    );
    assert_eq!(od.calls.landed_releases(), 0, "in its release");

    let said = logs.contents();
    assert!(
        !said.contains("LOST") && !said.contains("tail lost"),
        "{said}"
    );
    let about = |what: &str| -> Vec<String> {
        logs.lines()
            .into_iter()
            .filter(|l| l.contains(what) && l.contains(id))
            .collect()
    };
    assert_eq!(about("session closed, tail durable").len(), 1, "{said}");
    let warned = about("had not answered the release");
    assert_eq!(warned.len(), 1, "{said}");
    assert!(
        warned[0].contains("WARN")
            && warned[0].contains("its tail is durable")
            && warned[0].contains("the release is still in flight")
            && warned[0].contains("a later attach of this session waits"),
        "{}",
        warned[0]
    );
    let stored = od
        .store
        .load_session(&SessionId::new(id))
        .await
        .expect("load");
    assert!(
        stored.concepts.iter().any(|c| c.content == fact),
        "the write is durable"
    );
    the_releases_settle(&od, id).await;
    od.close().await;
}

/// The issue's first site: a close cut in its final flush has released
/// nothing, so `release_lease_bounded` releases, and waits
/// `LEASE_RELEASE_GRACE` for the store. Before the fix the store call was
/// dropped at the grace; the statement was the store's by then, and it
/// landed on the next attach's lease.
///
/// This close was cut before its release, so its tail is lost, and it says
/// so as it always has.
///
/// Mutation: as above (the release is `Memory::release_lease_once`'s, so the
/// same hook carries it). For the lost tail: record the close's result before
/// its final flush, and the loss is reported as a durable tail.
#[tokio::test]
async fn a_bounded_release_that_outlives_its_grace_does_not_take_the_next_attachs_lease() {
    let (logs, _guard) = crate::test_util::capture_logs(tracing::Level::WARN);
    let od = OnDemand::start(16, Duration::from_secs(900), 0).await;
    let id = "od-u-late-bounded";
    let mem = attach(&od, id).await;
    od.calls.park_flushes_of(id);
    od.attached(id)
        .expect("attached")
        .mem
        .derive(
            &[("a tail to flush", ConceptType::Entity)],
            &ParentOf::none(),
        )
        .await
        .expect("derive");
    od.calls.park_releases_of(id);
    let took = detach_idle(&od, id).await;
    assert!(
        (CLOSE_GRACE..CLOSE_GRACE + SLACK).contains(&took),
        "the close was cut in its flush, and the release waited for its grace: {took:?}"
    );
    assert_eq!(od.count("release_lease", id), 1, "the bounded release");
    assert!(
        logs.contains("abandoned close; the release is still in flight"),
        "the warning says what is true now: {}",
        logs.contents()
    );
    assert!(
        !logs.contains("the row will lapse at LEASE_TTL instead"),
        "and no longer that the release was given up: {}",
        logs.contents()
    );
    for lost in [
        "the un-flushed tail is LOST",
        "final flush failed — tail lost on exit, not durable",
        "close timed out after 8s; tail lost on exit, not durable",
    ] {
        assert!(
            logs.contains(lost),
            "a close cut in its flush has lost its tail: {}",
            logs.contents()
        );
    }
    assert!(!logs.contains("its tail is durable"), "{}", logs.contents());
    od.calls.release_flushes();
    the_old_handle_is_gone(&mem).await;

    the_next_attach_waits_for_the_release(&od, id, 1).await;
    od.close().await;
}

/// The issue's second site: an erase of an attached session that fails
/// before the store commits hands the lease back, under
/// `LEASE_RELEASE_GRACE`, and then makes the session attachable again.
/// Before the fix the store call was dropped at the grace.
///
/// Mutation: call `store.release_lease` under the timeout in
/// `erase_attached` again, and the heartbeat fences the second handle.
#[tokio::test]
async fn a_failed_erases_release_does_not_take_the_next_attachs_lease() {
    let (logs, _guard) = crate::test_util::capture_logs(tracing::Level::WARN);
    let od = OnDemand::start(16, Duration::from_secs(900), 0).await;
    let id = "od-u-late-erase";
    let mem = attach(&od, id).await;
    od.calls.fail_erase(EraseFault::BeforeCommit);
    od.calls.park_releases_of(id);
    tokio::time::pause();
    let started = tokio::time::Instant::now();
    let answer = od.registry.erase(id).await;
    let took = started.elapsed();
    tokio::time::resume();
    assert!(
        matches!(answer, EraseAnswer::Failed { .. }),
        "the erase answered {answer:?}"
    );
    assert!(
        took >= LEASE_RELEASE_GRACE,
        "the erase waited for its release, {took:?}"
    );
    assert!(
        matches!(od.registry.lookup(id), Lookup::NotHosted),
        "the slot is given up, as after a detach"
    );
    assert_eq!(od.count("release_lease", id), 1);
    assert!(
        logs.contains("after a failed erase; the release is still in flight"),
        "the warning says what is true now: {}",
        logs.contents()
    );
    od.calls.fail_erase(EraseFault::None);
    the_old_handle_is_gone(&mem).await;

    the_next_attach_waits_for_the_release(&od, id, 1).await;
    od.close().await;
}

/// An erase the store answers `Held` sends no release at all: the row was
/// read as another writer's.
#[tokio::test]
async fn an_erase_that_finds_the_session_held_sends_no_release() {
    let od = OnDemand::start(16, Duration::from_secs(900), 0).await;
    let id = "od-u-erase-held";
    let mem = attach(&od, id).await;
    the_lease_is_lost(&od, id).await;
    let answer = od.registry.erase(id).await;
    assert!(
        matches!(answer, EraseAnswer::HeldElsewhere { .. }),
        "the erase answered {answer:?}"
    );
    assert_eq!(od.count("release_lease", id), 0, "nothing is sent");
    assert_eq!(od.registry.pending_releases(id), 0);
    drop(mem);
    od.close().await;
}

/// The lease is lost while the erase runs, and the store answers the erase
/// with an error, not with `Held`. The release is sent all the same, without
/// a look at the row: when it is sent it would change nothing, and by the
/// time it lands the row is the next handle's.
///
/// Mutation: as for the failed erase.
#[tokio::test]
async fn a_release_sent_after_the_lease_was_lost_in_an_erase_spares_the_next_attach() {
    let od = OnDemand::start(16, Duration::from_secs(900), 0).await;
    let id = "od-u-lost-erase";
    let mem = attach(&od, id).await;
    the_lease_is_lost(&od, id).await;
    od.calls.fail_erase(EraseFault::BeforeCommit);
    od.calls.park_releases_of(id);
    tokio::time::pause();
    let answer = od.registry.erase(id).await;
    tokio::time::resume();
    assert!(
        matches!(answer, EraseAnswer::Failed { .. }),
        "the erase answered {answer:?}"
    );
    assert_eq!(
        od.count("release_lease", id),
        1,
        "sent without reading the row"
    );
    od.calls.fail_erase(EraseFault::None);
    the_other_writer_releases(&od, id).await;
    the_old_handle_is_gone(&mem).await;

    the_next_attach_waits_for_the_release(&od, id, 1).await;
    od.close().await;
}

/// An attach of `id` takes the lease, its load fails, and `ATTACH_TIMEOUT`
/// drops it while the builder waits for the release of that lease. The
/// builder's release stays parked; `release_abandoned`'s, issued for the
/// attach that was cut off, is answered at once. With `lost`, the other
/// writer took the lease while the session was loading. Real clock on entry
/// and exit.
async fn a_failed_load_is_cut_off_in_its_release(od: &OnDemand, id: &str, lost: bool) {
    od.calls.park_the_next_release_of(id);
    od.stall_loads(true);
    let waiter = request(od, id);
    od.until_called("load_session", id, 1).await;
    assert_eq!(od.lease(id).await.holder, serve_holder(), "granted");
    if lost {
        the_lease_is_lost(od, id).await;
    }
    od.calls.fail_loads(true);
    tokio::time::pause();
    od.stall_loads(false);
    // Past the attach's bound and the wait for `release_abandoned`'s answer.
    tokio::time::sleep(ATTACH_TIMEOUT + LEASE_RELEASE_GRACE).await;
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    let answer = waiter.await.expect("the request task");
    tokio::time::resume();
    assert!(
        matches!(answer, Lookup::Unavailable { .. }),
        "503 while the attach hangs in its release"
    );
    assert!(
        matches!(od.registry.lookup(id), Lookup::NotHosted),
        "the attach was abandoned and gave its slot up"
    );
    assert_eq!(
        od.count("release_lease", id),
        2,
        "the failed load's own release, then release_abandoned's"
    );
    assert_eq!(
        od.calls.landed_releases(),
        0,
        "the first is still parked; the second was answered"
    );
    od.calls.fail_loads(false);
}

/// The issue's third site, and why the mark is a count. A failed load's own
/// release is in flight when the attach is cut off; `release_abandoned`
/// issues a second one, and the store answers that one first. #313's rule
/// waited for the second only, so the first landed on the next attach's
/// lease. A flag that the first answer clears would be clear here with one
/// release in flight.
///
/// Mutation: call `store.release_lease` in the builder's failed-load path
/// again (`MemoryBuilder::build_attach`), and the heartbeat fences the
/// second handle.
#[tokio::test]
async fn a_failed_loads_own_release_is_counted_beside_the_abandoned_attachs() {
    let od = OnDemand::start(16, Duration::from_secs(900), 0).await;
    let id = "od-u-late-load";
    a_failed_load_is_cut_off_in_its_release(&od, id, false).await;
    assert_eq!(
        od.lease(id).await.holder,
        RELEASED_HOLDER,
        "release_abandoned's release landed"
    );
    the_next_attach_waits_for_the_release(&od, id, 1).await;
    od.close().await;
}

/// The lease is lost while the session loads, the load then fails, and the
/// attach is cut off in its release. Both releases are sent without a look
/// at the row. Sent, they would change nothing (the row is the other
/// writer's); the parked one lands after that writer has released and the
/// next attach has the lease.
///
/// Mutation: as for the failed load.
#[tokio::test]
async fn a_release_sent_after_the_lease_was_lost_in_a_load_spares_the_next_attach() {
    let od = OnDemand::start(16, Duration::from_secs(900), 0).await;
    let id = "od-u-lost-load";
    a_failed_load_is_cut_off_in_its_release(&od, id, true).await;
    assert_eq!(
        od.lease(id).await.holder,
        other_writer().token(),
        "release_abandoned's release left the other writer's row alone"
    );
    the_other_writer_releases(&od, id).await;
    the_next_attach_waits_for_the_release(&od, id, 1).await;
    od.close().await;
}

/// Both of a failed load's releases unanswered: two are pending, the session
/// waits after the first answer, and attaches after the second. The line for
/// the first answer, which its caller had stopped waiting for, says that the
/// session still waits, not that it can be attached again.
#[tokio::test]
async fn two_pending_releases_of_one_session_are_both_waited_for() {
    let (logs, _guard) = crate::test_util::capture_logs(tracing::Level::INFO);
    let od = OnDemand::start(16, Duration::from_secs(900), 0).await;
    let id = "od-u-two-releases";
    od.calls.park_releases_of(id);
    od.calls.fail_loads(true);
    tokio::time::pause();
    let routed = od.registry.get_or_attach(id, asking("maker", true)).await;
    assert!(matches!(routed.lookup, Lookup::Unavailable { .. }));
    drop(routed);
    tokio::time::sleep(ATTACH_TIMEOUT + LEASE_RELEASE_GRACE).await;
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    tokio::time::resume();
    od.calls.fail_loads(false);
    assert!(matches!(od.registry.lookup(id), Lookup::NotHosted));
    assert_eq!(od.count("release_lease", id), 2);
    assert_eq!(od.registry.pending_releases(id), 2, "both are counted");
    the_next_attach_waits_for_the_release_count(&od, id).await;
    let late: Vec<_> = logs
        .lines()
        .into_iter()
        .filter(|l| l.contains("its caller had stopped waiting for"))
        .collect();
    assert_eq!(late.len(), 1, "the failed load's own: {late:#?}");
    assert!(
        late[0].contains("wait for another release")
            && !late[0].contains("the session can be attached again"),
        "one release is still pending: {}",
        late[0]
    );
    od.close().await;
}

/// The tail of [`two_pending_releases_of_one_session_are_both_waited_for`]:
/// the session is asked for with two releases parked, and attaches once both
/// have landed.
async fn the_next_attach_waits_for_the_release_count(od: &OnDemand, id: &str) {
    let acquires = od.count("acquire_lease", id);
    let second = request(od, id);
    tokio::time::pause();
    tokio::time::sleep(Duration::from_secs(1)).await;
    tokio::time::resume();
    assert!(
        od.attached(id).is_none(),
        "attached with two releases parked"
    );
    assert_eq!(od.count("acquire_lease", id), acquires);
    od.calls.let_releases_go();
    let answer = tokio::time::timeout(Duration::from_secs(10), second)
        .await
        .expect("the attach goes on once both releases have returned")
        .expect("the request task");
    assert!(matches!(answer, Lookup::Live(_)));
    drop(answer);
    assert_eq!(
        od.calls.landed_releases(),
        2,
        "both landed before the acquire"
    );
    assert_eq!(od.registry.pending_releases(id), 0);
    survives_a_heartbeat(od, id).await;
}

/// A release the store has not answered after `ATTACH_TIMEOUT` gets one line
/// at ERROR, once, naming the session and the remedy; a release answered in
/// time gets none. The late answer has its own line: it is when the session
/// can be attached again.
#[tokio::test]
async fn an_unanswered_release_is_reported_once_after_the_attach_timeout() {
    const UNANSWERED: &str = "has not answered the release of this session's lease";
    let (logs, _guard) = crate::test_util::capture_logs(tracing::Level::INFO);
    let od = OnDemand::start(16, Duration::from_secs(900), 0).await;
    let (id, prompt) = ("od-u-unanswered", "od-u-answered");
    // A release answered at once: no line.
    attach(&od, prompt).await;
    detach_idle(&od, prompt).await;
    assert_eq!(od.lease(prompt).await.holder, RELEASED_HOLDER);

    attach(&od, id).await;
    od.calls.park_releases_of(id);
    detach_idle(&od, id).await;
    tokio::time::pause();
    tokio::time::sleep(ATTACH_TIMEOUT - CLOSE_FLUSH_GRACE - Duration::from_secs(1)).await;
    assert!(
        !logs.contains(UNANSWERED),
        "not before ATTACH_TIMEOUT: {}",
        logs.contents()
    );
    tokio::time::sleep(Duration::from_secs(2)).await;
    let reported = |logs: &crate::test_util::CapturedLogs| -> Vec<String> {
        logs.lines()
            .into_iter()
            .filter(|l| l.contains(UNANSWERED))
            .collect()
    };
    let lines = reported(&logs);
    assert_eq!(lines.len(), 1, "one line: {lines:#?}");
    let line = &lines[0];
    assert!(line.contains("ERROR") && line.contains(id), "{line}");
    assert!(!line.contains(prompt), "{line}");
    assert!(
        line.contains("restart this serve") && line.contains("503"),
        "the line names what the operator sees and what to do: {line}"
    );
    assert!(
        line.contains("a SQLite store has only one"),
        "and what it means for the other sessions, on every store: {line}"
    );
    tokio::time::sleep(ATTACH_TIMEOUT * 3).await;
    assert_eq!(reported(&logs).len(), 1, "once per release");
    assert_eq!(od.registry.pending_releases(id), 1, "and it never gives up");
    tokio::time::resume();

    the_releases_settle(&od, id).await;
    let late: Vec<_> = logs
        .lines()
        .into_iter()
        .filter(|l| l.contains("the session can be attached again"))
        .collect();
    assert_eq!(late.len(), 1, "one line for the late answer: {late:#?}");
    assert!(late[0].contains("INFO") && late[0].contains(id), "{late:?}");
    od.close().await;
}

/// The shutdown's bounds do not move. A session whose close is cut in its
/// lease release is closed by the real `close_holder`, which gives the store
/// what is left of `CLOSE_GRACE` to answer it and nothing past that. The
/// release is still pending when the process would exit (its lease then
/// lapses at TTL), and one line says so. The shutdown is `Ok`, exit code 0:
/// every tail is durable.
///
/// Mutation: join the tracked tasks beside the closes only, and the shutdown
/// ends at `CLOSE_FLUSH_GRACE`, with no such line.
#[tokio::test]
async fn a_shutdown_with_a_parked_close_release_ends_within_the_close_grace() {
    let (logs, _guard) = crate::test_util::capture_logs(tracing::Level::WARN);
    let od = OnDemand::start(16, Duration::from_secs(900), 0).await;
    let id = "od-u-close-at-exit";
    attach(&od, id).await;
    od.calls.park_releases_of(id);
    let (closed, took) = shut_down(&od).await;
    assert!(closed.is_ok(), "nothing was lost: {closed:?}");
    assert!(
        (CLOSE_GRACE..CLOSE_GRACE + SLACK).contains(&took),
        "the parked release held the shutdown for {took:?}"
    );
    let left = left_behind(&logs);
    assert_eq!(left.len(), 1, "{}", logs.contents());
    assert!(left[0].contains("within the close budget"), "{}", left[0]);
    assert_eq!(od.count("release_lease", id), 1);
    assert_eq!(od.calls.landed_releases(), 0, "the release is still parked");
    assert_eq!(
        od.registry.pending_releases(id),
        1,
        "still pending at the exit"
    );
    assert_eq!(
        od.lease(PINNED).await.holder,
        RELEASED_HOLDER,
        "the other session's close released its lease"
    );
    the_releases_settle(&od, id).await;
}

/// The lines of a shutdown that gave up on a detach, an erase or a release.
fn left_behind(logs: &crate::test_util::CapturedLogs) -> Vec<String> {
    logs.lines()
        .into_iter()
        .filter(|l| l.contains("leaving it to the process exit"))
        .collect()
}

/// The real `close_holder` over `od`, and how long it took on the paused
/// clock. Real clock on entry and exit.
async fn shut_down(od: &OnDemand) -> (Result<(), LamboError>, Duration) {
    shut_down_beside(od, async {}).await
}

/// [`shut_down`] while `beside` runs, which is dropped where it stands when
/// the shutdown returns: what it had not done by then, the process would not
/// have lived to see. The signals are the registry's record
/// (`SessionRegistry::early`), as in `serve`.
async fn shut_down_beside(
    od: &OnDemand,
    beside: impl std::future::Future<Output = ()>,
) -> (Result<(), LamboError>, Duration) {
    let tasks = crate::mcp::serve::process::ProcessTasks {
        heartbeat: None,
        keep_warm: None,
        refusal_poller: None,
        calibration: crate::writeq::EmbedderCalibration::new(),
    };
    let progress = ShutdownProgress::new();
    tokio::time::pause();
    let started = tokio::time::Instant::now();
    let holder = crate::mcp::serve::close_holder(
        &od.registry,
        async { Ok(()) },
        tasks,
        od.registry.early(),
        &progress,
        None,
        None,
    );
    let closed = tokio::select! {
        closed = holder => closed,
        () = async {
            beside.await;
            std::future::pending().await
        } => unreachable!("it never ends"),
    };
    let took = started.elapsed();
    tokio::time::resume();
    (closed, took)
}

/// A shutdown close issues its release in its last step, when the join that
/// runs beside the closes may have found nothing to wait for and ended. The
/// close is cut at `CLOSE_FLUSH_GRACE`, but the budget is `CLOSE_GRACE`: an
/// answer that comes in between lands before the process exits, and the next
/// writer finds the lease released.
///
/// Mutation: join the tracked tasks beside the closes only, and the shutdown
/// returns a second before the store answers.
#[tokio::test]
async fn a_shutdown_closes_release_answered_inside_the_close_grace_lands_before_the_exit() {
    let (logs, _guard) = crate::test_util::capture_logs(tracing::Level::WARN);
    let od = OnDemand::start(16, Duration::from_secs(900), 0).await;
    let id = "od-u-answered-at-exit";
    attach(&od, id).await;
    od.calls.park_releases_of(id);
    let answered_at = Duration::from_secs(9);
    assert!(CLOSE_FLUSH_GRACE < answered_at && answered_at < CLOSE_GRACE);
    let (closed, took) = shut_down_beside(&od, async {
        tokio::time::sleep(answered_at).await;
        od.calls.let_releases_go();
    })
    .await;
    assert_eq!(
        od.calls.landed_releases(),
        1,
        "the shutdown returned after {took:?} without the release"
    );
    assert_eq!(od.registry.pending_releases(id), 0);
    assert_eq!(od.lease(id).await.holder, RELEASED_HOLDER);
    assert!(
        (answered_at..answered_at + SLACK).contains(&took),
        "and it returned as soon as it had: {took:?}"
    );
    assert!(closed.is_ok(), "{closed:?}");
    assert!(left_behind(&logs).is_empty(), "{}", logs.contents());
}

/// Any release still with the store holds the shutdown for its bound, not
/// only one of a detach that is still running: here the detach ended minutes
/// before. The one signal that started the shutdown does not cut the wait.
/// The shutdown says what it left behind.
///
/// Mutation: cut the wait on the first signal (`EarlyShutdown::fired`) and it
/// ends after `LEASE_RELEASE_GRACE`.
#[tokio::test]
async fn a_release_left_by_an_earlier_detach_holds_the_shutdown_for_the_close_grace() {
    let (logs, _guard) = crate::test_util::capture_logs(tracing::Level::WARN);
    let od = OnDemand::start(16, Duration::from_secs(900), 0).await;
    let id = "od-u-earlier-detach";
    attach(&od, id).await;
    od.calls.park_releases_of(id);
    detach_idle(&od, id).await;
    tokio::time::pause();
    tokio::time::sleep(Duration::from_secs(300)).await;
    tokio::time::resume();

    od.registry.early().simulate_signal();
    let (closed, took) = shut_down(&od).await;
    assert!(closed.is_ok(), "{closed:?}");
    assert!(
        (CLOSE_GRACE..CLOSE_GRACE + SLACK).contains(&took),
        "the unanswered release held the shutdown for {took:?}"
    );
    let left = left_behind(&logs);
    assert_eq!(left.len(), 1, "{}", logs.contents());
    assert!(
        left[0].contains("a lease release the store has not answered")
            && left[0].contains("within the close budget"),
        "{}",
        left[0]
    );
    assert_eq!(od.registry.pending_releases(id), 1, "left to the exit");
    the_releases_settle(&od, id).await;
}

/// A second signal still forces the exit, whatever the store has not
/// answered: `LEASE_RELEASE_GRACE` after it the shutdown stops waiting for a
/// release that an earlier detach left behind. So it does when both signals
/// came before the shutdown got to its closes. One line says what ended the
/// wait.
///
/// Mutation: bound the joins by `joined_by` alone, and the operator who
/// asked twice waits the whole `CLOSE_GRACE`.
#[tokio::test]
async fn a_second_signal_ends_the_wait_for_a_release_left_by_an_earlier_detach() {
    for (id, second_at) in [
        ("od-u-signalled-before", Duration::ZERO),
        ("od-u-signalled-during", Duration::from_secs(1)),
    ] {
        let (logs, _guard) = crate::test_util::capture_logs(tracing::Level::WARN);
        let od = OnDemand::start(16, Duration::from_secs(900), 0).await;
        attach(&od, id).await;
        od.calls.park_releases_of(id);
        detach_idle(&od, id).await;

        let early = od.registry.early();
        early.simulate_signal();
        if second_at.is_zero() {
            early.simulate_signal();
        }
        let (_closed, took) = shut_down_beside(&od, async {
            tokio::time::sleep(second_at).await;
            if !second_at.is_zero() {
                early.simulate_signal();
            }
        })
        .await;
        let ends = second_at + LEASE_RELEASE_GRACE;
        assert!(
            (ends..ends + SLACK).contains(&took),
            "{id}: the second signal came after {second_at:?} and the shutdown took {took:?}"
        );
        let left = left_behind(&logs);
        assert_eq!(left.len(), 1, "{id}: {}", logs.contents());
        assert!(
            left[0].contains("a second shutdown signal ended the wait"),
            "{id}: {}",
            left[0]
        );
        assert_eq!(od.registry.pending_releases(id), 1, "{id}: left behind");
        the_releases_settle(&od, id).await;
    }
}

/// The second signal's clock runs through both joins and the closes between
/// them. Here the first join has nothing to wait for, and the signal cuts a
/// close in its flush, which then gives its own release
/// `LEASE_RELEASE_GRACE`. That release is still parked when the closes are
/// over, and the join after them adds nothing to the wait.
///
/// Mutation: start the clock when the second join does, and the operator
/// waits `LEASE_RELEASE_GRACE` twice.
#[tokio::test]
async fn a_second_signals_grace_is_not_given_twice() {
    let (logs, _guard) = crate::test_util::capture_logs(tracing::Level::WARN);
    let od = OnDemand::start(16, Duration::from_secs(900), 0).await;
    let id = "od-u-signalled-close";
    attach(&od, id).await;
    od.calls.park_flushes_of(id);
    od.attached(id)
        .expect("attached")
        .mem
        .derive(&[("never flushed", ConceptType::Entity)], &ParentOf::none())
        .await
        .expect("derive");
    od.calls.park_releases_of(id);

    let early = od.registry.early();
    early.simulate_signal();
    let second_at = Duration::from_secs(1);
    let (closed, took) = shut_down_beside(&od, async {
        tokio::time::sleep(second_at).await;
        early.simulate_signal();
    })
    .await;
    let ends = second_at + LEASE_RELEASE_GRACE;
    assert!(
        (ends..ends + SLACK).contains(&took),
        "the shutdown took {took:?}"
    );
    assert!(
        closed.is_err(),
        "the tail is lost, and the shutdown says so"
    );
    assert_eq!(left_behind(&logs).len(), 1, "{}", logs.contents());
    assert_eq!(od.registry.pending_releases(id), 1);
    od.calls.release_flushes();
    the_releases_settle(&od, id).await;
}

/// The attached set can be taken late: an attach that the shutdown
/// interrupts in its acquire keeps its permit for `LEASE_RELEASE_GRACE`. A
/// close can then end after the joins' bound, which counts from before the
/// set was taken. By then every task here is over, and a task that is over
/// is not reported as left behind.
///
/// Mutation: look at the bound before the join in the last `select!` of
/// `join_tracked_tasks`, and the shutdown says that it gave up on a release
/// the store has answered.
#[tokio::test]
async fn a_set_taken_late_leaves_no_finished_release_behind() {
    let (logs, _guard) = crate::test_util::capture_logs(tracing::Level::WARN);
    let od = OnDemand::start(16, Duration::from_secs(900), 0).await;
    let id = "od-u-late-set";
    od.calls.park_flushes_of(PINNED);
    od.attached(PINNED)
        .expect("attached")
        .mem
        .derive(&[("never flushed", ConceptType::Entity)], &ParentOf::none())
        .await
        .expect("derive");
    od.calls.park_releases_of(id);
    od.stall_loads(true);
    let waiting = request(&od, id);
    od.until_called("load_session", id, 1).await;

    let (closed, took) = shut_down_beside(&od, async {
        // After the set was taken, and long before the closes are over.
        tokio::time::sleep(LEASE_RELEASE_GRACE + Duration::from_secs(1)).await;
        od.calls.let_releases_go();
    })
    .await;
    let ends = LEASE_RELEASE_GRACE + CLOSE_FLUSH_GRACE;
    assert!(ends >= CLOSE_GRACE, "control: not before the joins' bound");
    assert!(
        (ends..ends + SLACK).contains(&took),
        "the late close was cut at its own deadline: {took:?}"
    );
    assert!(closed.is_err(), "its flush was parked");
    assert_eq!(od.calls.landed_releases(), 1, "the interrupted attach's");
    assert_eq!(od.lease(PINNED).await.holder, RELEASED_HOLDER);
    assert!(left_behind(&logs).is_empty(), "{}", logs.contents());
    waiting.await.expect("the request task");
    od.calls.release_flushes();
}

/// The hook on the builder keeps neither the registry nor a `Memory` alive:
/// a handle outlives the registry that attached it, and still releases its
/// lease through the hook when it closes.
#[tokio::test]
async fn the_release_hook_keeps_no_registry_alive() {
    let store = Arc::new(MemoryStore::new());
    let (recorded, _calls) = Shared::recording(&store);
    let opts = ServeOptions::new(PINNED, "agent-a");
    let backends = backends_over(recorded, fast_config(1_000));
    let early = EarlyShutdown::unarmed();
    let store_cfg = backends.store_cfg.clone();
    let template = super::super::super::builder::serve_builder(
        &opts,
        backends,
        None,
        None,
        early.clone(),
        Some(crate::writeq::EmbedderCalibration::new()),
    );
    let registry = SessionRegistry::new(
        vec![PINNED.to_string()],
        Some(PINNED.to_string()),
        LeaseLossPolicy::for_scope(1, true),
        Some(SessionAttacher {
            template,
            store_cfg,
            ledger: None,
            feedback: None,
            max_sessions: 64,
            host_check: HostCheck::for_authority(None),
            agent: "agent-a".into(),
            session_rps: 0,
            layers: Default::default(),
            authority: None,
        }),
        early,
        RegistryBounds {
            attach_permits: 1,
            on_demand: None,
        },
        None,
    );
    let Acquired::Attached(mem, _endpoint) = registry.acquire(PINNED).await.expect("acquire")
    else {
        panic!("the lease is free");
    };
    assert!(mem.lease_release_is_counted(), "built with the hook");
    let gone = Arc::downgrade(&registry);
    drop(registry);
    assert!(
        gone.upgrade().is_none(),
        "the handle's release hook holds the registry"
    );
    let handle = Arc::downgrade(&mem);
    mem.close().await.expect("close");
    let lease = store
        .read_lease(&SessionId::new(PINNED))
        .await
        .expect("read")
        .expect("a lease row");
    assert_eq!(lease.holder, RELEASED_HOLDER, "released through the hook");
    drop(mem);
    assert_eq!(handle.strong_count(), 0, "and nothing holds the handle");
}

//! The single-writer lease: holders, refusals, fencing and release.

use super::*;

/// **The second failure.** `serve` bounds `close()` and *drops* it on
/// timeout, so the release on close's success path never runs — the live run
/// exited with a stale lease row and wedged the session for the whole
/// `LEASE_TTL` on top of losing the tail.
///
/// Releasing is honest here: it asserts this process is gone, which it is.
#[tokio::test(start_paused = true)]
async fn an_abandoned_close_still_releases_the_lease() {
    let store = Arc::new(RoundTripStore::new(
        Arc::new(MemoryStore::new()),
        CostModel::PerMutation,
        Duration::from_millis(30),
    ));
    let mem = memory_on(store.clone(), "l82-1-stale-lease").await;
    at_cap_burst(&mem).await;

    assert!(
        tokio::time::timeout(crate::mcp::serve::CLOSE_FLUSH_GRACE, mem.close())
            .await
            .is_err(),
        "this test needs the close to be abandoned"
    );
    assert_eq!(
        store.releases(),
        0,
        "an abandoned close cannot have released on its own — that is the bug"
    );

    mem.release_lease_after_abandoned_close().await;
    assert_eq!(
        store.releases(),
        1,
        "the lease must be released on the way out even though the tail was lost"
    );

    // Idempotent: `serve` may reach this after a close that already
    // released, and a second holder-scoped release is a wasted round-trip at
    // best and a race at worst.
    mem.release_lease_after_abandoned_close().await;
    assert_eq!(store.releases(), 1, "the release must happen at most once");
}

/// **The wiring.** The two halves above are the pieces; this is
/// `serve`'s actual shutdown path putting them together.
///
/// It drives `close_bounded_until` — the real body of the bounded close,
/// with only the re-armed signal substituted (`shutdown_signal()` installs
/// process-wide SIGINT/SIGTERM handlers, which a test must not do to the
/// whole binary). A slow store makes the close blow its window, and the
/// lease must be gone anyway.
#[tokio::test(start_paused = true)]
async fn an_abandoned_close_releases_the_lease_through_serve() {
    let store = Arc::new(RoundTripStore::new(
        Arc::new(MemoryStore::new()),
        CostModel::PerMutation,
        Duration::from_millis(30),
    ));
    let mem = memory_on(store.clone(), "l82-1-serve-wiring").await;
    at_cap_burst(&mem).await;

    let err = crate::mcp::serve::close_bounded_until(&mem, std::future::pending())
        .await
        .expect_err("the close must be abandoned for this test to mean anything");
    assert!(
        err.to_string().contains("not durable"),
        "the error must still say the tail was lost: {err}"
    );
    assert_eq!(
        store.releases(),
        1,
        "serve must release the lease on the abandoned-close path — leaving it stale wedges \
             the session for the whole LEASE_TTL (L82-1)"
    );
}

/// The happy path must not gain a second release: `close()` already handed
/// the lease off, and a redundant holder-scoped release is a wasted
/// round-trip on the way out.
#[tokio::test(start_paused = true)]
async fn a_close_that_finishes_releases_exactly_once_through_serve() {
    let store = Arc::new(RoundTripStore::new(
        Arc::new(MemoryStore::new()),
        CostModel::PerPlannedStatement,
        Duration::from_millis(30),
    ));
    let mem = memory_on(store.clone(), "l82-1-serve-happy").await;
    at_cap_burst(&mem).await;

    crate::mcp::serve::close_bounded_until(&mem, std::future::pending())
        .await
        .expect("the burst must drain inside the window now");
    assert_eq!(store.releases(), 1, "released once, by close() itself");
}

/// A fenced handle must NOT release: the lease belongs to whoever took the
/// session over, and `close()`'s own fenced branch has the same rule.
#[tokio::test(start_paused = true)]
async fn a_fenced_handle_does_not_release_on_an_abandoned_close() {
    let store = Arc::new(RoundTripStore::new(
        Arc::new(MemoryStore::new()),
        CostModel::PerPlannedStatement,
        Duration::from_millis(1),
    ));
    let mem = memory_on(store.clone(), "l82-1-fenced").await;
    mem.simulate_lease_loss();

    mem.release_lease_after_abandoned_close().await;
    assert_eq!(
        store.releases(),
        0,
        "a fenced handle must not evict the writer that took the session over"
    );
}

fn live_handles(session: &str) -> usize {
    ACTIVE_SESSIONS
        .lock()
        .get(&SessionId::new(session))
        .map(|agents| agents.len())
        .unwrap_or(0)
}

/// The in-process `ACTIVE_SESSIONS` advisory still reports a second
/// same-process handle loudly, with both agent ids, and releases the
/// registration on drop — including a handle that was never closed.
///
/// **Two separate stores on one logical session, on purpose.** Now the
/// store lease *refuses* a second writer that shares a store (see
/// `a_second_writer_sharing_a_store_is_refused_by_the_lease`). The advisory
/// log's remaining domain is the collision the per-store lease cannot see:
/// two writers that opened *different* store handles onto the same session
/// (different `MemoryStore` instances here; different processes/hosts in
/// production). Each acquires its own store's free lease, so both builds
/// succeed — and the process-global registry is the only thing that catches
/// them. That is exactly why the advisory log is kept, not replaced.
#[tokio::test]
async fn a_second_handle_on_one_session_is_reported_loudly() {
    let (logs, _guard) = capture_logs(tracing::Level::ERROR);

    // Distinct stores: the per-store lease cannot see across them, so this
    // isolates the process-global advisory (which can).
    let store_a: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
    let store_b: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
    let first = memory_on(store_a, "one-writer").await;
    assert_eq!(live_handles("one-writer"), 1);
    assert!(
        !logs.contains("SecondSessionWriter"),
        "the first handle is not a collision"
    );

    let second = Memory::builder()
        .session("one-writer")
        .agent("agent-b")
        .flush_interval(Duration::from_secs(3_600))
        .store(store_b)
        .embedder(Arc::new(FixtureEmbedder::new()) as Arc<dyn Embedder>)
        .embedding_contract(contract("fixture", 1024))
        .build()
        .await
        .unwrap();
    assert_eq!(live_handles("one-writer"), 2, "reported, not refused");

    let logged = logs.contents();
    assert!(logged.contains("SecondSessionWriter"), "{logged}");
    assert!(logged.contains("one-writer"), "{logged}");
    assert!(
        logged.contains("agent-a") && logged.contains("agent-b"),
        "{logged}"
    );

    first.close().await.unwrap();
    assert_eq!(
        live_handles("one-writer"),
        1,
        "a successful close releases its slot without waiting for Drop (R2-4)"
    );
    drop(first);
    assert_eq!(live_handles("one-writer"), 1);
    // Dropped without close(): the registration is still released.
    drop(second);
    assert_eq!(live_handles("one-writer"), 0);
}

/// A second writer that **shares a store** with the first is now
/// refused by the store-enforced single-writer lease — the promotion from
/// advisory to enforced. The refusal names the current holder and its age,
/// and points at the operator override.
#[tokio::test]
async fn a_second_writer_sharing_a_store_is_refused_by_the_lease() {
    let store: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
    let first = memory_on(store.clone(), "leased").await;

    // Same store, same session, different agent → distinct holder token →
    // the live lease is held by `first`, so this build fails closed.
    let err = Memory::builder()
        .session("leased")
        .agent("agent-b")
        .flush_interval(Duration::from_secs(3_600))
        .store(store.clone())
        .embedder(Arc::new(FixtureEmbedder::new()) as Arc<dyn Embedder>)
        .embedding_contract(contract("fixture", 1024))
        .build()
        .await
        .expect_err("a second writer on a shared store must be refused by the lease");
    // Fail closed: refused, and it stays a LamboError::Conflict.
    let LamboError::Conflict(msg) = err else {
        panic!("a shared-store second writer must fail closed as a Conflict, got: {err:?}");
    };
    assert!(msg.contains("single-writer"), "lease still enforced: {msg}");
    // Names the current holder and its age, so an operator can tell who to evict.
    assert!(msg.contains("agent-a"), "names the current holder: {msg}");
    assert!(msg.contains("s ago"), "names the holder's age: {msg}");
    // Surfaces the operator-takeover pointer — deliberately NOT the raw
    // `session_leases` SQL constant, which is no longer part of the
    // user-facing message (that string is intentionally not emitted).
    assert!(
        msg.contains("operator can force a takeover"),
        "surfaces the operator-takeover path: {msg}"
    );
    assert!(
        msg.contains("docs/reference/cli.mdx"),
        "points at the single-writer lease note: {msg}"
    );

    // After a clean close the lease is released, so a new writer attaches.
    first.close().await.unwrap();
    let second = memory_on(store, "leased").await;
    second.close().await.unwrap();
}

/// `MemoryBuilder::endpoint` reaches the lease row, and its absence is
/// the default. This is the holder half of the proxy path — the loser's read
/// is only useful if the winner actually published where it listens.
#[tokio::test]
async fn the_builders_endpoint_is_published_into_the_lease_row() {
    let store: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
    let sid = crate::types::SessionId::from("published");

    // A CLI-shaped writer sets no endpoint: the row says "no hub here".
    let cli = memory_on(store.clone(), "published").await;
    assert_eq!(
        store.read_lease(&sid).await.unwrap().unwrap().endpoint,
        None,
        "a writer that is not a serve process must publish no endpoint"
    );
    cli.close().await.unwrap();

    // A serve-shaped writer does, and the row carries it verbatim.
    let hub = Memory::builder()
        .session("published")
        .agent("agent-hub")
        .flush_interval(Duration::from_secs(3_600))
        .store(store.clone())
        .embedder(Arc::new(FixtureEmbedder::new()) as Arc<dyn Embedder>)
        .embedding_contract(contract("fixture", 1024))
        .endpoint("/run/lambo/published.sock")
        .build()
        .await
        .expect("the hub must attach");
    assert_eq!(
        store
            .read_lease(&sid)
            .await
            .unwrap()
            .unwrap()
            .endpoint
            .as_deref(),
        Some("/run/lambo/published.sock")
    );
    hub.close().await.unwrap();
}

/// A holder that LOSES its lease is FENCED. After the store starves
/// its heartbeat past the TTL and another writer takes over, this handle must
/// refuse every further write and must NOT flush or release — otherwise the
/// two writers flush divergent graphs into one session (the exact split-brain
/// the lease prevents). Simulates the outage-plus-takeover the heartbeat sees.
#[tokio::test]
async fn a_lost_lease_fences_the_writer_and_stops_the_flush() {
    let store = Arc::new(MemoryStore::new());
    let session = SessionId::new("fenced");
    let first = Memory::builder()
        .session("fenced")
        .agent("agent-a")
        .flush_interval(Duration::from_secs(3_600))
        .store(store.clone() as Arc<dyn GraphStore>)
        .embedder(Arc::new(FixtureEmbedder::new()) as Arc<dyn Embedder>)
        .embedding_contract(contract("fixture", 1024))
        .build()
        .await
        .expect("build");

    // A tail exists but nothing is durable yet (hour-long flush interval).
    first
        .derive(&[("before loss", ConceptType::Entity)], &ParentOf::none())
        .await
        .unwrap();
    assert!(
        store.load_session(&session).await.is_err(),
        "nothing flushed yet"
    );

    // Store outage past the TTL, then a DIFFERENT holder takes the session
    // over — exactly what the heartbeat's next refresh observes as `Held`.
    store.force_expire_lease(&session);
    let taker = LeaseHolder::for_this_process(&AgentId::new("agent-b"));
    let outcome = store
        .acquire_lease(&session, &taker, LEASE_TTL)
        .await
        .unwrap();
    assert!(
        outcome.is_acquired(),
        "agent-b takes over the expired lease"
    );

    // The heartbeat would latch the fence on its next tick; drive it directly.
    first.simulate_lease_loss();

    // 1. Every further write is refused with the honest lease-lost message.
    let derive_err = first
        .derive(&[("after loss", ConceptType::Entity)], &ParentOf::none())
        .await
        .expect_err("a fenced handle must refuse derive");
    let msg = derive_err.to_string();
    assert!(msg.contains("lost its single-writer lease"), "{msg}");
    assert!(msg.contains("no longer the writer"), "{msg}");

    let action_err = first
        .record_action(&Action {
            repo_scope: None,
            event_time: None,
            action: "write after loss",
            produces: &["x"],
            modifies: &[],
            depends_on: &[],
        })
        .expect_err("a fenced handle must refuse record_action");
    assert!(action_err
        .to_string()
        .contains("lost its single-writer lease"));

    let reserve_err = first
        .reserve(NodeId::new(), Duration::from_secs(60))
        .expect_err("a fenced handle must refuse reserve");
    assert!(reserve_err
        .to_string()
        .contains("lost its single-writer lease"));

    // 2. close() refuses to flush (no overwrite) and does not release.
    let close_err = first
        .close()
        .await
        .expect_err("a fenced close must not flush or release");
    assert!(close_err
        .to_string()
        .contains("lost its single-writer lease"));

    // No flush ever landed: the store has no concepts from `first`.
    assert!(
        store.load_session(&session).await.is_err(),
        "a fenced handle must never persist its tail — the new holder owns the session"
    );

    // The takeover holder still owns the lease: the fenced close did NOT
    // release it (a stale release would evict the new writer). A third,
    // distinct holder is therefore refused.
    let third = store
        .acquire_lease(
            &session,
            &LeaseHolder::for_this_process(&AgentId::new("agent-c")),
            LEASE_TTL,
        )
        .await
        .unwrap();
    assert!(
        !third.is_acquired(),
        "agent-b's lease is intact — the fenced handle must not release it"
    );

    drop(first);
}

/// Exactly one holder and one honest refusal, in-process — the memory
/// backend's cross-"process" analogue done as two `build`s on one store.
#[tokio::test]
async fn one_store_two_builds_yield_one_holder_and_one_refusal() {
    let store: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());

    let a = Memory::builder()
        .session("dup")
        .agent("agent-a")
        .flush_interval(Duration::from_secs(3_600))
        .store(store.clone())
        .embedder(Arc::new(FixtureEmbedder::new()) as Arc<dyn Embedder>)
        .embedding_contract(contract("fixture", 1024))
        .build()
        .await;
    let b = Memory::builder()
        .session("dup")
        .agent("agent-b")
        .flush_interval(Duration::from_secs(3_600))
        .store(store)
        .embedder(Arc::new(FixtureEmbedder::new()) as Arc<dyn Embedder>)
        .embedding_contract(contract("fixture", 1024))
        .build()
        .await;

    // Exactly one wins.
    assert!(
        a.is_ok() ^ b.is_ok(),
        "exactly one of the two builds must acquire the lease"
    );
    if let Ok(m) = a {
        m.close().await.unwrap();
    }
    if let Ok(m) = b {
        m.close().await.unwrap();
    }
}

/// Close-then-reattach in one process — the MCP server's ordinary
/// shape, and this crate's own reload test — must be silent.
///
/// `close()` used to leave the registration in place until `Drop`, so
/// rebuilding the session while the closed handle was still in scope fired
/// the ops-level `SecondSessionWriter` ERROR against a handle that had
/// already flushed its tail and stopped every task. A detector that cries
/// wolf on the one sequence that is certainly safe is a detector that gets
/// filtered out.
#[tokio::test]
async fn a_closed_handle_does_not_collide_with_a_reattach() {
    let (logs, _guard) = capture_logs(tracing::Level::ERROR);

    let store: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
    let mem = memory_on(store.clone(), "reattach").await;
    mem.derive(&[("user schema", ConceptType::Entity)], &ParentOf::none())
        .await
        .unwrap();
    mem.close().await.unwrap();
    assert_eq!(live_handles("reattach"), 0);

    // The closed handle is deliberately still in scope: the owner holds it
    // (for `stats`, for a retry) while re-attaching.
    let reattached = memory_on(store, "reattach").await;
    let logged = logs.contents();
    assert!(
        !logged.contains("SecondSessionWriter"),
        "a re-attach after a successful close is not a second writer: {logged}"
    );
    assert_eq!(live_handles("reattach"), 1);

    // ...and the closed handle's `Drop` must not release the *new* one's
    // slot: the registry keys on session + agent id, which the re-attach
    // reuses.
    drop(mem);
    assert_eq!(
        live_handles("reattach"),
        1,
        "Drop after an already-released close must not evict the live handle"
    );

    reattached.close().await.unwrap();
    assert_eq!(live_handles("reattach"), 0);
}

/// Dropping a handle whose `close()` **failed** must not be silent.
///
/// The leak guard keyed on task handles still being `Some`; a failed close
/// has already taken all three, so `leaked` was false and `Drop` said
/// nothing — while the tail that same close deliberately kept in the log
/// (for the retry it documents) went out with the handle. The exact
/// case an owner most needs told, lost most quietly.
///
/// The failed close also keeps its registration, which is the other half of
/// the registration policy: this handle still holds an undurable tail.
#[tokio::test]
async fn dropping_a_handle_whose_close_failed_warns_about_the_kept_tail() {
    let (logs, _guard) = capture_logs(tracing::Level::WARN);

    let inner: Arc<dyn GraphStore> = Arc::new(MemoryStore::new());
    let store: Arc<dyn GraphStore> = Arc::new(FlakyStore::new(inner, usize::MAX));
    let mem = memory_on(store, "drop-after-failed-close").await;
    mem.derive(&[("user schema", ConceptType::Entity)], &ParentOf::none())
        .await
        .unwrap();

    let err = mem.close().await.unwrap_err();
    assert!(err.to_string().contains("simulated outage"), "{err}");
    let kept = mem.graph().read().log_len();
    assert!(kept > 0, "the failed close kept the tail for a retry");
    assert_eq!(
        live_handles("drop-after-failed-close"),
        1,
        "a failed close keeps its registration — the tail is still undurable"
    );
    assert!(!logs.contains("dropped"), "nothing dropped yet");

    drop(mem);
    assert_eq!(live_handles("drop-after-failed-close"), 0);

    let logged = logs.contents();
    assert!(
        logged.contains("un-flushed"),
        "dropping a handle that still holds an un-flushed tail must warn: {logged}"
    );
    assert!(
        logged.contains("close() that did not finish"),
        "the warning must name the cause — a failed or cancelled close, not a \
             forgotten one: {logged}"
    );
    assert!(logged.contains(&kept.to_string()), "{logged}");
}

/// #23: an erased session cannot be attached. The tombstone is reported by
/// the store as `Held`, and the builder must turn that into the stable erased
/// refusal, not into a held-elsewhere conflict that `serve` would try to proxy
/// to or wait out.
#[tokio::test]
async fn an_erased_session_refuses_to_attach() {
    let store = Arc::new(MemoryStore::new());
    let eraser = LeaseHolder::for_this_process(&AgentId::new("lambo-erase-session"));
    let outcome = store
        .erase_session(&SessionId::new("gone"), &eraser)
        .await
        .unwrap();
    assert!(matches!(outcome, crate::store::EraseOutcome::Erased(_)));

    let err = Memory::builder()
        .session("gone")
        .agent("agent-a")
        .flush_interval(Duration::from_secs(3_600))
        .store(store.clone() as Arc<dyn GraphStore>)
        .embedder(Arc::new(FixtureEmbedder::new()) as Arc<dyn Embedder>)
        .embedding_contract(contract("fixture", 1024))
        .build()
        .await
        .expect_err("an erased session must not attach");
    assert!(
        matches!(&err, LamboError::Store(StoreError::StaleWrite(_))),
        "the stable erased refusal, not a held-elsewhere conflict: {err:?}"
    );
    assert!(err.to_string().contains("was erased"), "{err}");
    assert!(
        store.load_session(&SessionId::new("gone")).await.is_err(),
        "the refused attach created nothing"
    );
}

/// #23: a handle whose lapsed lease went to an erasure tombstone is fenced by
/// its heartbeat like any lost lease, and then refuses reads as well as
/// writes, with the erased error: its graph is a copy of deleted data.
#[tokio::test]
async fn a_handle_fenced_by_an_erase_refuses_reads_and_writes() {
    let store = Arc::new(MemoryStore::new());
    let session = SessionId::new("erased-under-me");
    let mem = memory_on(store.clone(), "erased-under-me").await;
    mem.derive(&[("user schema", ConceptType::Entity)], &ParentOf::none())
        .await
        .unwrap();
    mem.recall(query("user schema")).await.unwrap();

    // The heartbeat starved past the TTL; the erase takes the session over.
    store.force_expire_lease(&session);
    let eraser = LeaseHolder::for_this_process(&AgentId::new("lambo-erase-session"));
    let outcome = store.erase_session(&session, &eraser).await.unwrap();
    assert!(matches!(outcome, crate::store::EraseOutcome::Erased(_)));
    // What the heartbeat's next refresh sees, and latches on.
    let refreshed = store
        .refresh_lease(
            &session,
            &LeaseHolder::for_this_process(&AgentId::new("agent-a")),
            LEASE_TTL,
        )
        .await
        .unwrap();
    let LeaseOutcome::Held { current, .. } = refreshed else {
        panic!("the tombstone refuses the refresh");
    };
    mem.simulate_lease_loss_to(&current.holder);
    assert!(mem.erased());

    let err = mem
        .recall(query("user schema"))
        .await
        .expect_err("reads are refused once the session is erased");
    assert!(err.to_string().contains("was erased"), "{err}");
    let err = mem
        .derive(&[("after", ConceptType::Entity)], &ParentOf::none())
        .await
        .expect_err("writes are refused");
    assert!(err.to_string().contains("was erased"), "{err}");
    let err = mem.close().await.expect_err("the tail is not flushed");
    assert!(err.to_string().contains("was erased"), "{err}");
    assert!(
        store.load_session(&session).await.is_err(),
        "nothing of the erased session came back"
    );
}

/// #23: a handle whose background flush is refused because the
/// session was erased is fenced by that refusal at once, not one heartbeat
/// (15 s) later, so it stops answering reads from its copy of the deleted
/// data. No `simulate_lease_loss` here: the flush task's latch is what flips
/// `erased()`.
#[tokio::test]
async fn a_flush_refused_as_erased_fences_the_handle_without_the_heartbeat() {
    let store = Arc::new(MemoryStore::new());
    let session = SessionId::new("erased-mid-flush");
    let mem = Memory::builder()
        .session("erased-mid-flush")
        .agent("agent-a")
        .flush_interval(Duration::from_millis(50))
        .store(store.clone() as Arc<dyn GraphStore>)
        .embedder(Arc::new(FixtureEmbedder::new()) as Arc<dyn Embedder>)
        .embedding_contract(contract("fixture", 1024))
        .build()
        .await
        .expect("build");

    // The lease lapses (a starved heartbeat) and the operator erases.
    store.force_expire_lease(&session);
    let eraser = LeaseHolder::for_this_process(&AgentId::new("lambo-erase-session"));
    let outcome = store.erase_session(&session, &eraser).await.unwrap();
    assert!(matches!(outcome, crate::store::EraseOutcome::Erased(_)));
    assert!(!mem.erased(), "nothing has told the handle yet");

    // The next write reaches the store through the flush task and is refused.
    mem.derive(
        &[("after the erase", ConceptType::Entity)],
        &ParentOf::none(),
    )
    .await
    .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !mem.erased() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the refused flush must fence the handle well inside one heartbeat interval"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let err = mem
        .recall(query("after the erase"))
        .await
        .expect_err("reads stop at once");
    assert!(err.to_string().contains("was erased"), "{err}");
    assert!(
        store.load_session(&session).await.is_err(),
        "nothing of the erased session came back"
    );
}

/// #32 PR 7: `fence_for_erase` fences the handle in-process exactly as the
/// tombstone would, before the store is touched: reads and writes are
/// refused with the erased error, and the close discards the tail and does
/// NOT release the lease, so the row stays this handle's until the erase,
/// run as the same holder, replaces it with the tombstone (no gap another
/// writer could take). The tail written before the fence never reaches the
/// store.
#[tokio::test]
async fn fence_for_erase_closes_without_flushing_or_releasing_and_the_holder_erases() {
    let store = Arc::new(MemoryStore::new());
    let session = SessionId::new("fenced-for-erase");
    let mem = memory_on(store.clone(), "fenced-for-erase").await;
    mem.derive(&[("about to go", ConceptType::Entity)], &ParentOf::none())
        .await
        .unwrap();

    mem.fence_for_erase();
    assert!(mem.erased());
    let err = mem
        .recall(query("about to go"))
        .await
        .expect_err("reads are refused");
    assert!(err.to_string().contains("was erased"), "{err}");
    let err = mem.close().await.expect_err("the tail is not flushed");
    assert!(err.to_string().contains("was erased"), "{err}");

    let lease = store
        .read_lease(&session)
        .await
        .unwrap()
        .expect("a lease row");
    assert_eq!(
        lease.holder,
        mem.lease_holder().token(),
        "the fenced close kept the lease: nothing released it"
    );
    let outcome = store
        .erase_session(&session, mem.lease_holder())
        .await
        .unwrap();
    assert!(
        matches!(outcome, crate::store::EraseOutcome::Erased(_)),
        "the gate admits the eraser's own live lease: {outcome:?}"
    );
    assert!(crate::store::erase::is_tombstone(
        &store.read_lease(&session).await.unwrap().unwrap()
    ));
    assert!(
        store.load_session(&session).await.is_err(),
        "the unflushed tail never reached the store"
    );
}

#[tokio::test(start_paused = true)]
async fn issue303_a_stale_flush_wakes_a_parked_lease_waiter_before_the_heartbeat() {
    let store = Arc::new(MemoryStore::new());
    let session = SessionId::new("stale-flush-wake");
    let mem = Arc::new(
        Memory::builder()
            .session(session.as_str())
            .agent("agent-a")
            .flush_interval(Duration::from_secs(1))
            .store(store.clone() as Arc<dyn GraphStore>)
            .embedder(Arc::new(FixtureEmbedder::new()) as Arc<dyn Embedder>)
            .embedding_contract(contract("fixture", 1024))
            .build()
            .await
            .unwrap(),
    );
    mem.derive(&[("pending write", ConceptType::Entity)], &ParentOf::none())
        .await
        .unwrap();

    let (parked, registered) = tokio::sync::oneshot::channel();
    let waiter = {
        let mem = Arc::clone(&mem);
        tokio::spawn(async move {
            let lost = mem.lease_lost_latched();
            tokio::pin!(lost);
            tokio::select! {
                biased;
                _ = &mut lost => panic!("the writer still holds the lease"),
                () = std::future::ready(()) => {}
            }
            parked.send(()).unwrap();
            lost.await
        })
    };
    registered.await.unwrap();

    store
        .release_lease(&session, mem.lease_holder())
        .await
        .unwrap();
    let replacement = LeaseHolder::for_this_process(&AgentId::new("replacement"));
    assert!(matches!(
        store
            .acquire_lease(&session, &replacement, LEASE_TTL)
            .await
            .unwrap(),
        LeaseOutcome::Acquired(_)
    ));

    // The timeout polls the join handle only. It cannot make the waiter's
    // stale fence check pass by polling the parked future at the deadline.
    let result =
        tokio::time::timeout(crate::store::lease::LEASE_HEARTBEAT_INTERVAL / 2, waiter).await;
    assert!(
        mem.lease_lost(),
        "the stale flush must have fenced the handle"
    );
    let holder = result
        .expect("the flush must wake serve before the heartbeat")
        .unwrap();
    assert_eq!(holder, "another writer");
    let _ = mem.close().await;
}

/// #32 PR 7: `fence_for_erase` fences at once (writes are refused
/// as erased) but does not wake a waiter on the fence (a one-session
/// serve's wind-down) until `announce_fence`, so the erase can answer its
/// request before the transport starts to drain.
#[tokio::test]
async fn the_erase_fence_wakes_its_waiters_only_when_announced() {
    let store = Arc::new(MemoryStore::new());
    let mem = Arc::new(memory_on(store, "quiet-erase-fence").await);
    let waiter = {
        let mem = Arc::clone(&mem);
        tokio::spawn(async move { mem.lease_lost_latched().await })
    };
    tokio::task::yield_now().await;
    mem.fence_for_erase();
    assert!(mem.erased(), "fenced at once");
    let err = mem
        .derive(&[("too late", ConceptType::Entity)], &ParentOf::none())
        .await
        .expect_err("writes are refused");
    assert!(err.to_string().contains("was erased"), "{err}");
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(!waiter.is_finished(), "not woken before the announce");
    mem.announce_fence();
    let winner = tokio::time::timeout(std::time::Duration::from_secs(5), waiter)
        .await
        .expect("woken by the announce")
        .unwrap();
    assert!(crate::store::erase::is_erased_holder(&winner), "{winner}");
    let _ = mem.close().await;
}

/// **#293: a heartbeat refresh that re-takes the lease latches the fence.**
///
/// A refresh is an acquire, and an acquire takes over a released or expired
/// row held by another identity at a NEW fencing token. After the documented
/// `OPERATOR_OVERRIDE` (here a release, which writes the same row: holder
/// `lambo:released`, expired, token kept) the wedged holder's own next
/// heartbeat wins that takeover. The heartbeat used to ignore the token an
/// `Acquired` carried, so it never latched the fence while the flush loop and
/// the canonization task kept presenting the old token, refused forever.
///
/// Mirrors `Lease.override_beat_latches` and `Lease.beat_latches_iff`
/// (`formal/LamboProofs/Lease.lean`): the old beat (`beatLatchesOld`) does
/// not latch on the re-take, the fixed beat (`beatLatches`) does, at the first
/// beat after it. The fixed heartbeat also stops beating, so the lease it
/// re-took lapses at its TTL instead of being refreshed by a fenced handle.
#[tokio::test(start_paused = true)]
async fn a_heartbeat_that_retakes_its_lost_lease_latches_the_fence() {
    let store = Arc::new(MemoryStore::new());
    let session = SessionId::new("retaken");
    let holder = LeaseHolder::for_this_process(&AgentId::new("agent-a"));
    let LeaseOutcome::Acquired(mine) = store
        .acquire_lease(&session, &holder, LEASE_TTL)
        .await
        .unwrap()
    else {
        panic!("the first acquire takes the lease");
    };
    let fence = Arc::new(AtomicBool::new(false));
    let signal = Arc::new(super::super::leases::LeaseLostSignal::default());
    let beat = super::super::leases::spawn_lease_heartbeat(
        store.clone() as Arc<dyn GraphStore>,
        session.clone(),
        holder.clone(),
        mine.token,
        fence.clone(),
        signal.clone(),
    );
    // Let the heartbeat consume its immediate first tick.
    tokio::task::yield_now().await;

    // The operator override expires the row and hands it to `lambo:released`.
    store.release_lease(&session, &holder).await.unwrap();

    // The next beat refreshes, which re-takes the row at a new token.
    tokio::time::advance(crate::store::lease::LEASE_HEARTBEAT_INTERVAL).await;
    let mut row = None;
    for _ in 0..1_000 {
        let now = store.read_lease(&session).await.unwrap();
        if now.as_ref().is_some_and(|l| l.holder == holder.token()) {
            row = now;
            break;
        }
        tokio::task::yield_now().await;
    }
    let row = row.expect("the heartbeat's refresh re-took the released row");
    assert_eq!(
        row.token,
        mine.token + 1,
        "the re-take minted a new fencing token the session's tasks do not hold"
    );
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }

    assert!(
        fence.load(Ordering::Acquire),
        "a refresh that came back at a token other than the session's must latch the \
         lease-lost fence, or every flush is refused as stale while the handle keeps \
         accepting writes"
    );
    assert!(
        signal
            .winner()
            .is_some_and(|w| !crate::store::erase::is_erased_holder(&w)),
        "the wake-up is latched too, and it is not mistaken for an erasure"
    );
    for _ in 0..1_000 {
        if beat.is_finished() {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert!(
        beat.is_finished(),
        "a fenced heartbeat stops refreshing the lease it re-took, so it lapses at TTL"
    );
}

/// **#293 review: a heartbeat that latched on `Held` stops beating.** It used
/// to keep refreshing, so once the writer that took the session released it
/// (a clean close), the fenced handle's next beat re-took the row at a newer
/// token and held it, as a zombie, until its TTL ran out. Stopping is safe for
/// the wake-up: the fence and the wake-up are latched before the heartbeat
/// returns, and a stale-write latch (flag only) still gets its wake-up from
/// the beat that follows it, which runs because the heartbeat stops only once
/// it has latched itself.
#[tokio::test(start_paused = true)]
async fn a_heartbeat_fenced_by_held_does_not_beat_again() {
    let store = Arc::new(MemoryStore::new());
    let session = SessionId::new("fenced-held");
    let holder = LeaseHolder::for_this_process(&AgentId::new("agent-a"));
    let LeaseOutcome::Acquired(mine) = store
        .acquire_lease(&session, &holder, LEASE_TTL)
        .await
        .unwrap()
    else {
        panic!("the first acquire takes the lease");
    };
    let fence = Arc::new(AtomicBool::new(false));
    let signal = Arc::new(super::super::leases::LeaseLostSignal::default());
    let beat = super::super::leases::spawn_lease_heartbeat(
        store.clone() as Arc<dyn GraphStore>,
        session.clone(),
        holder.clone(),
        mine.token,
        fence.clone(),
        signal.clone(),
    );
    tokio::task::yield_now().await;

    // Another writer takes the expired lease; the next beat sees `Held`.
    store.force_expire_lease(&session);
    let taker = LeaseHolder::for_this_process(&AgentId::new("agent-b"));
    assert!(store
        .acquire_lease(&session, &taker, LEASE_TTL)
        .await
        .unwrap()
        .is_acquired());
    tokio::time::advance(crate::store::lease::LEASE_HEARTBEAT_INTERVAL).await;
    for _ in 0..1_000 {
        if fence.load(Ordering::Acquire) {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert!(fence.load(Ordering::Acquire), "Held latches the fence");
    assert_eq!(signal.winner(), Some(taker.token()));

    // The new writer closes cleanly and releases.
    store.release_lease(&session, &taker).await.unwrap();
    for _ in 0..3 {
        tokio::time::advance(crate::store::lease::LEASE_HEARTBEAT_INTERVAL).await;
        for _ in 0..100 {
            tokio::task::yield_now().await;
        }
    }
    let row = store.read_lease(&session).await.unwrap().unwrap();
    assert_ne!(
        row.holder,
        holder.token(),
        "a fenced handle must not re-take the released lease"
    );
    assert!(beat.is_finished(), "the fenced heartbeat stopped");
}

/// **#293 review: the builder hands the heartbeat the session's own token.**
/// Through `Memory::build`: a healthy beat does not latch (so the token
/// passed is the one the lease was acquired with, not a stand-in), and after
/// the operator override the handle's own beat re-takes the row and fences
/// the handle, which then refuses writes and its close. Mirrors
/// `Lease.beat_own_generation` and `Lease.override_beat_latches`.
#[tokio::test]
async fn the_builder_wires_the_sessions_token_into_the_heartbeat() {
    let store = Arc::new(MemoryStore::new());
    let session = SessionId::new("wired-token");
    let mem = memory_on(store.clone() as Arc<dyn GraphStore>, "wired-token").await;
    let before = store.read_lease(&session).await.unwrap().unwrap();
    // Virtual time from here, so the 15 s heartbeat can be stepped over.
    tokio::time::pause();

    tokio::time::sleep(crate::store::lease::LEASE_HEARTBEAT_INTERVAL + Duration::from_secs(1))
        .await;
    assert!(
        !mem.lease_lost(),
        "a refresh at the session's own token must not latch"
    );
    assert_eq!(
        store.read_lease(&session).await.unwrap().unwrap().token,
        before.token
    );

    // The operator override; the handle's next beat re-takes the row.
    store
        .release_lease(&session, mem.lease_holder())
        .await
        .unwrap();
    tokio::time::sleep(crate::store::lease::LEASE_HEARTBEAT_INTERVAL).await;
    let row = store.read_lease(&session).await.unwrap().unwrap();
    assert_eq!(row.token, before.token + 1, "the beat re-took the row");
    assert!(mem.lease_lost(), "and fenced the handle");

    let err = mem
        .derive(
            &[("after the re-take", ConceptType::Entity)],
            &ParentOf::none(),
        )
        .await
        .expect_err("a fenced handle refuses writes");
    assert!(matches!(err, LamboError::Conflict(_)), "{err:?}");
    let err = mem.close().await.expect_err("a fenced close refuses");
    assert!(matches!(err, LamboError::Conflict(_)), "{err:?}");
}

/// A process's [`LeaseReleaser`](super::builder::LeaseReleaser) that issues
/// nothing and never answers: it counts how often it was asked.
#[derive(Default)]
struct NeverAnswers(AtomicUsize);

impl crate::memory::LeaseReleaser for NeverAnswers {
    fn release(
        &self,
        _store: Arc<dyn GraphStore>,
        _session: &SessionId,
        _holder: &crate::store::lease::LeaseHolder,
    ) -> crate::memory::LeaseReleaseAnswer {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(std::future::pending())
    }
}

/// #395: a handle built with a `LeaseReleaser` hands every release of its
/// lease to it and never calls the store itself, and it has done so by the
/// time a close that is cut in its last step is dropped. So the release
/// after that abandoned close issues nothing more: the first one is on its
/// way, with whoever counts it.
///
/// Mutation: call the store in `release_lease_once` and `releases()` is 1.
#[tokio::test(start_paused = true)]
async fn a_close_cut_in_its_release_has_handed_it_to_the_releaser_once() {
    let store = Arc::new(RoundTripStore::new(
        Arc::new(MemoryStore::new()),
        CostModel::PerMutation,
        Duration::from_millis(1),
    ));
    let releaser = Arc::new(NeverAnswers::default());
    let mem = Memory::builder()
        .session("issue395-releaser")
        .agent("agent-a")
        .flush_interval(Duration::from_secs(3_600))
        .store(store.clone() as Arc<dyn GraphStore>)
        .embedder(Arc::new(FixtureEmbedder::new()) as Arc<dyn Embedder>)
        .embedding_contract(contract("fixture", 1024))
        .lease_releaser(releaser.clone())
        .build()
        .await
        .expect("build");
    assert!(mem.lease_release_is_counted());

    assert!(
        tokio::time::timeout(crate::mcp::serve::CLOSE_FLUSH_GRACE, mem.close())
            .await
            .is_err(),
        "the close waits for the release's answer, which never comes"
    );
    assert_eq!(
        releaser.0.load(Ordering::SeqCst),
        1,
        "the release was handed over before the close was dropped"
    );
    // Bounded, so a handle that forgot its release fails here: the second
    // answer would never come either.
    assert!(
        tokio::time::timeout(
            Duration::from_secs(1),
            mem.release_lease_after_abandoned_close()
        )
        .await
        .is_ok(),
        "the release after the abandoned close issued a second one and waits for it"
    );
    assert_eq!(
        releaser.0.load(Ordering::SeqCst),
        1,
        "at most once: the release after the abandoned close hands over nothing more"
    );
    assert_eq!(
        store.releases(),
        0,
        "the handle never calls the store itself"
    );
}

/// #395: a close cut in its lease release answers with the close's own
/// result, which is not always `Ok`. The flush task panicked with a batch in
/// its buffer, so the close ends in an error, whether or not the store
/// answers the release: the error is returned and the "tail lost" line is
/// logged, as for the same close when it is not cut.
///
/// Mutation: record `CloseVerdict::default()` in `finish_close` and the lost
/// batch is reported as a durable tail.
#[tokio::test(start_paused = true)]
async fn a_close_cut_in_its_release_after_a_flush_panic_returns_the_error() {
    const TAIL_LOST: &str = "final flush failed — tail lost on exit";
    let (logs, _guard) = crate::test_util::capture_logs(tracing::Level::INFO);
    let mem = Memory::builder()
        .session("issue395-panicked")
        .agent("agent-a")
        .flush_interval(Duration::from_millis(50))
        .store(Arc::new(MemoryStore::new()) as Arc<dyn GraphStore>)
        .embedder(Arc::new(FixtureEmbedder::new()) as Arc<dyn Embedder>)
        .embedding_contract(contract("fixture", 1024))
        .lease_releaser(Arc::new(NeverAnswers::default()))
        .build()
        .await
        .expect("build");
    let drained = Arc::new(tokio::sync::Notify::new());
    let resume = Arc::new(tokio::sync::Notify::new());
    mem.flush
        .pause_next_drain(drained.clone(), resume.clone(), true);
    mem.set_root_goal(&["lost with the flush task"])
        .expect("write");
    tokio::time::timeout(Duration::from_secs(5), drained.notified())
        .await
        .expect("the flush task took the write");
    resume.notify_one();

    let started = tokio::time::Instant::now();
    let err = crate::mcp::serve::run_and_close(
        Arc::new(mem),
        async { Ok(()) },
        tokio::spawn(async {}),
        &[],
        &crate::mcp::serve::EarlyShutdown::unarmed(),
        &crate::mcp::serve::ShutdownProgress::new(),
    )
    .await
    .expect_err("the batch the flush task held is lost");
    assert!(
        started.elapsed() >= crate::mcp::serve::CLOSE_FLUSH_GRACE,
        "control: the close was cut at its deadline"
    );
    assert!(
        logs.contains("step 10/10 lease_release abandoned"),
        "control: in its lease release: {}",
        logs.contents()
    );
    assert!(err.to_string().contains("flush task panicked"), "{err}");
    assert!(logs.contains(TAIL_LOST), "{}", logs.contents());
    assert!(
        !logs.contains("tail is durable") && !logs.contains("session closed, tail durable"),
        "nothing says the tail is durable: {}",
        logs.contents()
    );
}

/// #395: a handle built without a `LeaseReleaser` (the library, every CLI
/// verb, a one-session serve) releases as it always has: the store call is
/// made where the release is awaited.
#[tokio::test]
async fn a_handle_without_a_releaser_calls_the_store_on_close() {
    let store = Arc::new(RoundTripStore::new(
        Arc::new(MemoryStore::new()),
        CostModel::PerMutation,
        Duration::ZERO,
    ));
    let mem = memory_on(store.clone(), "issue395-inline").await;
    assert!(!mem.lease_release_is_counted());
    mem.close().await.expect("close");
    assert_eq!(store.releases(), 1);
}

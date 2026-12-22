//! Transport selection, startup errors and shutdown coordination.

use super::*;

#[test]
fn transport_parses_both_and_rejects_junk() {
    assert_eq!("stdio".parse::<Transport>().unwrap(), Transport::Stdio);
    assert_eq!("  HTTP ".parse::<Transport>().unwrap(), Transport::Http);
    assert!("grpc".parse::<Transport>().is_err());
}

#[test]
fn serve_options_default_to_stdio_on_loopback() {
    let o = ServeOptions::new("s", "a");
    assert_eq!(o.transport, Transport::Stdio);
    assert_eq!(o.port, 7700);
    assert!(o.bind.is_loopback());
}

/// **Test-gap (c).** The grace windows are sane bounds, not accidents: both
/// are non-zero (a zero window would force-drop instantly, defeating the
/// point) and short enough that a supervisor's kill escalation (commonly
/// ~30 s) never beats them, and `CLOSE_GRACE` — the last thing before exit —
/// is at least as generous as the transport window.
///
/// It also pins the **aggregate** (R4): `SHUTDOWN_GRACE + CLOSE_GRACE` is the
/// whole end-to-end shutdown cost and must stay within [`SHUTDOWN_BUDGET`],
/// the number an operator sizes their SIGKILL timeout against. Checking each
/// window alone let the sum drift past a tight supervisor window unnoticed.
#[test]
fn the_grace_windows_are_sane() {
    assert!(
        !SHUTDOWN_GRACE.is_zero(),
        "a zero transport grace force-drops instantly"
    );
    assert!(
        !CLOSE_GRACE.is_zero(),
        "a zero close grace never lets the flush finish"
    );
    assert!(
        SHUTDOWN_GRACE < Duration::from_secs(30),
        "must beat SIGKILL escalation"
    );
    assert!(
        CLOSE_GRACE < Duration::from_secs(30),
        "must beat SIGKILL escalation"
    );
    assert!(
        CLOSE_GRACE >= SHUTDOWN_GRACE,
        "the final close gets at least the transport window"
    );
    assert!(
        SHUTDOWN_GRACE + CLOSE_GRACE <= SHUTDOWN_BUDGET,
        "the end-to-end shutdown cost ({}s + {}s) must fit the documented budget ({}s) — \
             a supervisor's SIGKILL timeout is sized against SHUTDOWN_BUDGET",
        SHUTDOWN_GRACE.as_secs(),
        CLOSE_GRACE.as_secs(),
        SHUTDOWN_BUDGET.as_secs(),
    );
    // T8.6: the lease TTL must outlast the whole shutdown budget, so a
    // graceful close releases the lease rather than letting it expire while
    // the final flush is still running.
    assert!(
        lease::LEASE_TTL > SHUTDOWN_BUDGET,
        "LEASE_TTL ({}s) must exceed SHUTDOWN_BUDGET ({}s)",
        lease::LEASE_TTL.as_secs(),
        SHUTDOWN_BUDGET.as_secs(),
    );
    // L82-1: the lease-release window is carved OUT of the close budget,
    // not added to it, so the operator-facing SHUTDOWN_BUDGET is unchanged.
    assert_eq!(
        CLOSE_FLUSH_GRACE + LEASE_RELEASE_GRACE,
        CLOSE_GRACE,
        "the close phase is the flush attempt then the lease release, and nothing else"
    );
    assert!(
        !LEASE_RELEASE_GRACE.is_zero(),
        "a zero release window makes the abandoned-close release a no-op"
    );
    assert!(
        CLOSE_FLUSH_GRACE > LEASE_RELEASE_GRACE,
        "the flush keeps the bulk of the close budget; the release is one statement"
    );
}

/// A peer that leaves mid-handshake is a disconnect; a peer that says
/// something wrong is not.
///
/// This is the classification CI run 33085161710 turned red on. The
/// pre-handshake durability test reaps its holder with `Child::wait()`,
/// which closes stdin first, so the holder saw a stdin EOF racing the
/// `SIGTERM` it had just been sent. The EOF arrived as
/// `ConnectionClosed("initialize request")`, was reported as
/// `LamboError::Config`, and exited the process 1 — on a loaded runner,
/// where the EOF won the race, and only there. Both stimuli mean the client
/// is gone, so both must close the session and exit 0.
///
/// The negative half of the test is the load-bearing half: widening this to
/// "any handshake failure exits 0" would green the same CI run while hiding
/// a client that opened with the wrong frame, a rejected `initialize`, or a
/// genuine transport fault behind a successful exit status.
#[test]
fn only_a_mid_handshake_hangup_counts_as_a_disconnect() {
    assert!(
        is_pre_handshake_disconnect(&ServerInitializeError::ConnectionClosed(
            "initialize request".to_string()
        )),
        "a stdin EOF while waiting for `initialize` is the client leaving"
    );
    assert!(
        !is_pre_handshake_disconnect(&ServerInitializeError::ExpectedInitializeRequest(None)),
        "a client that opens with the wrong frame is still talking — that is a real fault \
             and must not be laundered into a clean exit"
    );
    assert!(
        !is_pre_handshake_disconnect(&ServerInitializeError::InitializeFailed(
            rmcp::model::ErrorData::invalid_request("nope", None)
        )),
        "a rejected `initialize` is a protocol failure, not a hangup"
    );
    assert!(
        !is_pre_handshake_disconnect(&ServerInitializeError::Cancelled),
        "cancellation is not a client hangup; `serve_stdio` handles the shutdown signal \
             through `setup_or_shutdown`, not through this classifier"
    );
}

/// **R2-a pinned, mechanism level.** A setup step that beats the signal is
/// kept; a signal that fires before setup finishes bails with `None`, which
/// is the caller's cue to skip serving and go straight to `close()`.
#[tokio::test]
async fn setup_or_shutdown_prefers_setup_but_bails_on_an_early_signal() {
    // Setup wins: the signal is `pending`, so the value comes through.
    assert_eq!(
        setup_or_shutdown(async { 5u32 }, std::future::pending::<()>()).await,
        Some(5)
    );
    // Signal wins: setup never finishes, so the caller is told to bail.
    assert_eq!(
        setup_or_shutdown(std::future::pending::<u32>(), async {}).await,
        None
    );
}

/// A transport that ends on its own is never cancelled and never waits on
/// the signal — the ordinary client-disconnect path.
#[tokio::test]
async fn a_transport_that_finishes_on_its_own_is_not_cancelled() {
    let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let c = cancelled.clone();
    let exit = run_until_shutdown(
        async { 7u32 },
        move || c.store(true, std::sync::atomic::Ordering::SeqCst),
        std::future::pending::<()>(),
        Duration::from_secs(1),
    )
    .await;
    assert_eq!(exit, Exit::Finished(7));
    assert!(
        !cancelled.load(std::sync::atomic::Ordering::SeqCst),
        "cancel must not fire when the transport ended by itself"
    );
}

/// **R1/T82-1 pinned.** A shutdown signal cancels the transport and the
/// function returns, so the caller reaches `Memory::close`.
#[tokio::test]
async fn a_shutdown_signal_cancels_the_transport_and_returns() {
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let exit = run_until_shutdown(
        async move {
            // Stands in for the rmcp service loop: it ends only when
            // cancelled, exactly like `service.waiting()`.
            let _ = rx.await;
            "cancelled"
        },
        move || {
            let _ = tx.send(());
        },
        async {},
        Duration::from_secs(5),
    )
    .await;
    assert_eq!(exit, Exit::Finished("cancelled"));
}

/// **R1/T82-2 pinned, mechanism level.** A transport that ignores
/// cancellation is abandoned when the grace window expires rather than
/// holding the session open forever.
#[tokio::test(start_paused = true)]
async fn a_transport_that_ignores_cancellation_is_forced_after_the_grace_window() {
    let exit = run_until_shutdown(
        std::future::pending::<()>(),
        || {},
        async {},
        Duration::from_millis(50),
    )
    .await;
    assert_eq!(exit, Exit::Forced, "the tail must not be held hostage");
}

/// **R1/T82-2 pinned, end to end through axum.** The reviewer's
/// reproduction in miniature: a client holds a connection open with a
/// request in flight that never completes — which is what a
/// streamable-HTTP MCP client's SSE channel is to hyper, a connection that
/// never goes idle — the signal fires, and `serve_http_bounded` must still
/// return so `close()` runs. Before the fix `with_graceful_shutdown` waited
/// on this connection forever and `Memory::close` was never reached.
///
/// Verified to be a real pin: with the grace window raised past the test
/// timeout, this test hangs.
#[tokio::test]
async fn http_shutdown_is_bounded_even_with_a_request_in_flight() {
    use tokio::io::AsyncWriteExt;

    let app = axum::Router::new().route(
        "/stream",
        axum::routing::get(|| async {
            // Outlives the test by far: the connection never goes idle.
            tokio::time::sleep(Duration::from_secs(3_600)).await;
            "unreachable"
        }),
    );
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local addr");

    let (sig_tx, sig_rx) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        serve_http_bounded(
            listener,
            app,
            async move {
                let _ = sig_rx.await;
            },
            Duration::from_millis(200),
        )
        .await
    });

    let mut sock = tokio::net::TcpStream::connect(addr).await.expect("connect");
    sock.write_all(b"GET /stream HTTP/1.1\r\nHost: localhost\r\nAccept: text/event-stream\r\n\r\n")
        .await
        .expect("request");
    // Let the server accept the connection and enter the handler.
    tokio::time::sleep(Duration::from_millis(150)).await;

    let _ = sig_tx.send(());
    let out = tokio::time::timeout(Duration::from_secs(10), server)
        .await
        .expect(
            "serve_http_bounded must return within the grace window, not block on the \
                 open connection",
        )
        .expect("server task");
    assert!(out.is_ok(), "a forced close is not an error: {out:?}");
    drop(sock);
}

/// A missing schema must name the remedy, not just the driver's complaint.
#[test]
fn an_unprovisioned_store_names_the_provision_step() {
    for raw in [
        "backend: lookup session: error returned from database: (code: 1) no such table: sessions",
        "relation \"sessions\" does not exist",
        "undefined_table",
    ] {
        let out = explain_startup_failure(LamboError::Config(raw.into())).to_string();
        assert!(
            out.contains("lambo provision"),
            "unprovisioned store must name the remedy, got: {out}"
        );
        assert!(
            out.contains(raw),
            "the underlying error must be kept, got: {out}"
        );
    }
}

/// …and an unrelated failure must be passed through untouched, so the
/// hint never masks a different root cause.
#[test]
fn an_unrelated_startup_failure_is_passed_through() {
    let out = explain_startup_failure(LamboError::Config("connection refused".into())).to_string();
    assert!(out.contains("connection refused"), "{out}");
    assert!(
        !out.contains("lambo provision"),
        "an unrelated failure must not be relabelled as a provisioning problem: {out}"
    );
}

/// A server whose one tool runs until its request is cancelled: the probe
/// for "a client disconnect cancels the call".
#[derive(Clone)]
struct CancelProbe {
    started: Arc<tokio::sync::Notify>,
    cancelled: Arc<tokio::sync::Notify>,
}

impl rmcp::ServerHandler for CancelProbe {
    fn get_info(&self) -> rmcp::model::ServerConfig {
        rmcp::model::ServerConfig::new(
            rmcp::model::ServerCapabilities::builder()
                .enable_tools()
                .build(),
        )
    }

    async fn call_tool(
        &self,
        _request: rmcp::model::CallToolRequestParams,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::CallToolResponse, rmcp::ErrorData> {
        self.started.notify_one();
        tokio::select! {
            () = context.ct.cancelled() => self.cancelled.notify_one(),
            () = tokio::time::sleep(Duration::from_secs(30)) => {}
        }
        Ok(rmcp::model::CallToolResult::success(vec![]).into())
    }
}

/// A sessionless `tools/call` carrying its protocol version per request (the
/// 2026-07-28 shape), which rmcp answers directly, without an MCP session.
const PER_REQUEST_CALL: &str = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"wait","arguments":{},"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}}}"#;

/// #32 PR 5 second review L1: a client that disconnects from a sessionless
/// request rmcp answers directly (`serve_negotiated_request_directly`)
/// cancels the call, as rmcp does on its own (rmcp #857). The request goes
/// through `serve_attributed`, the path every serve request takes, on a
/// real socket so the disconnect is axum dropping the handler's future.
///
/// Mutation: run `handle` on a spawned task (the first S1 fix) and the
/// call is never cancelled.
#[tokio::test]
async fn a_disconnected_sessionless_request_is_cancelled() {
    use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
    use rmcp::transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService,
    };
    use tokio::io::AsyncWriteExt;

    let probe = CancelProbe {
        started: Arc::new(tokio::sync::Notify::new()),
        cancelled: Arc::new(tokio::sync::Notify::new()),
    };
    let (started, cancelled) = (probe.started.clone(), probe.cancelled.clone());
    let http = StreamableHttpService::new(
        move || Ok(probe.clone()),
        Arc::new(crate::mcp::serve::openers::AttributingSessions::new(
            Arc::new(LocalSessionManager::default()),
            Arc::new(crate::mcp::serve::openers::Openers::default()),
        )),
        StreamableHttpServerConfig::default(),
    );
    let app = axum::Router::new().route(
        "/mcp",
        axum::routing::any(move |req: axum::extract::Request| {
            let http = http.clone();
            async move {
                crate::mcp::serve::transport::serve_attributed(&http, "scoped", req).await
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let mut client = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let head = format!(
        "POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\n\
         Accept: application/json, text/event-stream\r\nMCP-Protocol-Version: 2026-07-28\r\n\
         Mcp-Method: tools/call\r\nMcp-Name: wait\r\nContent-Length: {}\r\n\r\n{PER_REQUEST_CALL}",
        PER_REQUEST_CALL.len()
    );
    client.write_all(head.as_bytes()).await.expect("write");
    tokio::time::timeout(Duration::from_secs(5), started.notified())
        .await
        .expect("the call starts");

    // The client goes away mid-call.
    drop(client);
    tokio::time::timeout(Duration::from_secs(10), cancelled.notified())
        .await
        .expect("a disconnect cancels a sessionless call");
}

/// #32 PR 5 third review N3: the disconnect cancel holds through the real
/// composition, not only `serve_attributed` alone: the serve's guard
/// (`guard_request`, which buffers this sessionless POST's body and
/// classifies it) in front of `serve_owned`, the body of `serve_live`,
/// with the guard counting the very session manager rmcp mints through.
///
/// Mutation: run `next.run` in the guard, or `handle` in `serve_owned`, on
/// a spawned task and the call is never cancelled.
#[tokio::test]
async fn a_disconnected_sessionless_request_is_cancelled_behind_the_guard() {
    use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
    use rmcp::transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService,
    };
    use tokio::io::AsyncWriteExt;

    let probe = CancelProbe {
        started: Arc::new(tokio::sync::Notify::new()),
        cancelled: Arc::new(tokio::sync::Notify::new()),
    };
    let (started, cancelled) = (probe.started.clone(), probe.cancelled.clone());
    let sessions = Arc::new(LocalSessionManager::default());
    let openers = Arc::new(crate::mcp::serve::openers::Openers::default());
    let http = StreamableHttpService::new(
        move || Ok(probe.clone()),
        Arc::new(crate::mcp::serve::openers::AttributingSessions::new(
            Arc::clone(&sessions),
            Arc::clone(&openers),
        )),
        StreamableHttpServerConfig::default(),
    );
    let guard = HttpGuard::new(legacy_authority(None), 32, sessions, 0);
    let app = axum::Router::new()
        .route(
            "/mcp",
            axum::routing::any(move |req: axum::extract::Request| {
                let (http, openers) = (http.clone(), Arc::clone(&openers));
                async move {
                    crate::mcp::serve::transport::serve_owned(&http, &openers, "local", req).await
                }
            }),
        )
        .layer(axum::middleware::from_fn_with_state(guard, guard_request));
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let mut client = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let head = format!(
        "POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\n\
         Accept: application/json, text/event-stream\r\nMCP-Protocol-Version: 2026-07-28\r\n\
         Mcp-Method: tools/call\r\nMcp-Name: wait\r\nContent-Length: {}\r\n\r\n{PER_REQUEST_CALL}",
        PER_REQUEST_CALL.len()
    );
    client.write_all(head.as_bytes()).await.expect("write");
    tokio::time::timeout(Duration::from_secs(5), started.notified())
        .await
        .expect("the call passes the guard and starts");

    // The client goes away mid-call.
    drop(client);
    tokio::time::timeout(Duration::from_secs(10), cancelled.notified())
        .await
        .expect("a disconnect cancels a sessionless call behind the guard");
}

/// An `initialize` rmcp mints an MCP session for.
const INITIALIZE: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"rmcp-pin","version":"1"}}}"#;

/// #32 PR 5 third review N2: the guarantees of `openers` and the guard
/// rest on facts about the pinned rmcp release, so this test fails loudly on
/// an upgrade that
/// breaks them rather than letting MCP sessions go unattributed or the
/// body ceilings drift apart:
///
/// * rmcp mints an MCP session through `SessionManager::create_session`,
///   inline in the request's task (so `AttributingSessions` sees every
///   mint, under the request's `as_credential` scope), and the id it puts
///   in the local manager's map is the id it answers with;
/// * the ceiling rmcp enforces is the one `http_config` sets, and it is
///   the guard's [`MAX_HTTP_BODY_BYTES`] and the line-framed transports'
///   frame cap. Since #101 `http_config` sets it explicitly, so rmcp's
///   own default no longer matters and is not compared (#101 review L2: an
///   rmcp bump that moved the default would have failed here for nothing).
///
/// If this fails after an rmcp upgrade, re-check `openers`' module docs
/// (atomicity of the mint and the binding, the inline `create_session`),
/// `http_guards::can_mint_a_session` (only an `initialize` mints) and
/// `http_guards::usable_session_id` before changing the assertions.
#[tokio::test]
async fn rmcp_still_mints_through_create_session_with_the_same_ceiling() {
    use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
    use rmcp::transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService,
    };

    let probe = CancelProbe {
        started: Arc::new(tokio::sync::Notify::new()),
        cancelled: Arc::new(tokio::sync::Notify::new()),
    };
    let sessions = Arc::new(LocalSessionManager::default());
    let openers = Arc::new(crate::mcp::serve::openers::Openers::default());
    let http = StreamableHttpService::new(
        move || Ok(probe.clone()),
        Arc::new(crate::mcp::serve::openers::AttributingSessions::new(
            Arc::clone(&sessions),
            Arc::clone(&openers),
        )),
        StreamableHttpServerConfig::default(),
    );
    let req = axum::http::Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("Host", "localhost")
        .header("Accept", "application/json, text/event-stream")
        .header("Content-Type", "application/json")
        .body(axum::body::Body::from(INITIALIZE))
        .expect("request");
    let response = crate::mcp::serve::transport::serve_attributed(&http, "scoped", req).await;
    assert_eq!(response.status(), 200, "rmcp answers the initialize");
    let id = response
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .expect("rmcp minted an MCP session and named it")
        .to_string();
    assert!(
        sessions.sessions.read().await.contains_key(id.as_str()),
        "rmcp no longer keeps its MCP sessions in LocalSessionManager::sessions: the session \
         cap counts that map"
    );
    assert!(
        openers.opened_by(&id, "scoped"),
        "rmcp minted MCP session {id} without AttributingSessions::create_session seeing it \
         under the request's credential: MCP sessions would go unattributed. Re-check \
         mcp/serve/openers.rs against this rmcp before upgrading"
    );
    // Mutation: drop `with_max_request_body_bytes` from `http_config` and
    // the service runs on rmcp's default, which this no longer assumes.
    for host in [
        crate::mcp::serve::session::HostCheck::Loopback,
        crate::mcp::serve::session::HostCheck::Any,
    ] {
        let cfg = crate::mcp::serve::session::http_config(host);
        assert_eq!(
            cfg.max_request_body_bytes,
            crate::mcp::serve::MAX_MCP_FRAME_BYTES,
            "http_config must carry Lambo's own body ceiling, the frame cap"
        );
        assert_eq!(
            u64::try_from(cfg.max_request_body_bytes).expect("fits"),
            MAX_HTTP_BODY_BYTES,
            "the guard reads an opener's body under the same ceiling"
        );
    }
}

/// The answers of rmcp's own that `formal/claims/mcp.md` ("Re-verify on an
/// rmcp bump") lists as changed in 3.12 to 3.17, and the one
/// `http_guards::usable_session_id` and `transport::serve_live` lean on: a
/// request that carries `Mcp-Session-Id` twice is refused before any MCP
/// session is minted, and a `DELETE` naming a session rmcp does not hold is
/// a 404 like a `POST` or a `GET`.
///
/// If this fails after an rmcp upgrade, re-read that section and the two
/// functions' docs against the new source before changing the assertions.
#[tokio::test]
async fn rmcp_still_answers_as_the_claims_ledger_says() {
    use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
    use rmcp::transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService,
    };

    let probe = CancelProbe {
        started: Arc::new(tokio::sync::Notify::new()),
        cancelled: Arc::new(tokio::sync::Notify::new()),
    };
    let sessions = Arc::new(LocalSessionManager::default());
    let openers = Arc::new(crate::mcp::serve::openers::Openers::default());
    let http = StreamableHttpService::new(
        move || Ok(probe.clone()),
        Arc::new(crate::mcp::serve::openers::AttributingSessions::new(
            Arc::clone(&sessions),
            Arc::clone(&openers),
        )),
        StreamableHttpServerConfig::default(),
    );
    let post = |session_ids: &[&[u8]], body: &'static str| {
        let mut req = axum::http::Request::builder()
            .method("POST")
            .uri("/mcp")
            .header("Host", "localhost")
            .header("Accept", "application/json, text/event-stream")
            .header("Content-Type", "application/json");
        for id in session_ids {
            req = req.header(
                "Mcp-Session-Id",
                axum::http::HeaderValue::from_bytes(id).expect("a header value"),
            );
        }
        req.body(axum::body::Body::from(body)).expect("request")
    };
    let text = |response: axum::response::Response| async move {
        let body = tokio::time::timeout(
            Duration::from_secs(10),
            axum::body::to_bytes(response.into_body(), 1 << 20),
        )
        .await
        .expect("the response body ends")
        .expect("body");
        String::from_utf8_lossy(&body).into_owned()
    };

    let opened =
        crate::mcp::serve::transport::serve_attributed(&http, "scoped", post(&[], INITIALIZE))
            .await;
    assert_eq!(opened.status(), 200, "rmcp answers the initialize");
    let id = opened
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .expect("rmcp minted an MCP session and named it")
        .to_string();

    // `Mcp-Session-Id` twice: refused, whichever value comes first, and an
    // `initialize` carrying it mints nothing. The guard reads the first
    // value only (`usable_session_id`), so the second must never count.
    for ids in [
        [b"\xff".as_slice(), id.as_bytes()],
        [id.as_bytes(), b"another".as_slice()],
    ] {
        let refused =
            crate::mcp::serve::transport::serve_attributed(&http, "scoped", post(&ids, INITIALIZE))
                .await;
        assert_eq!(refused.status(), 400, "a duplicated Mcp-Session-Id");
    }
    assert_eq!(
        sessions.sessions.read().await.len(),
        1,
        "a request with a duplicated Mcp-Session-Id minted an MCP session"
    );

    // A body that is not JSON: 400 with a JSON-RPC parse error (415 with a
    // text body up to rmcp 3.11).
    let unparsable =
        crate::mcp::serve::transport::serve_attributed(&http, "scoped", post(&[], "not json"))
            .await;
    assert_eq!(unparsable.status(), 400);
    let unparsable = text(unparsable).await;
    assert!(unparsable.contains("-32700"), "{unparsable}");

    // `arguments: null`: a JSON-RPC error before the tool runs (the probe's
    // tool would never answer), not a call with no arguments.
    let null_arguments = crate::mcp::serve::transport::serve_attributed(
        &http,
        "scoped",
        post(
            &[id.as_bytes()],
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"wait","arguments":null}}"#,
        ),
    )
    .await;
    assert_eq!(null_arguments.status(), 200);
    let null_arguments = text(null_arguments).await;
    assert!(
        null_arguments.contains("-32602")
            && null_arguments.contains("invalid parameters for tools/call"),
        "{null_arguments}"
    );

    // A `DELETE` naming a session rmcp does not hold: 404 (202 up to 3.13).
    let unknown = axum::http::Request::builder()
        .method("DELETE")
        .uri("/mcp")
        .header("Host", "localhost")
        .header("Mcp-Session-Id", "00000000-0000-4000-8000-000000000000")
        .body(axum::body::Body::empty())
        .expect("request");
    let unknown = crate::mcp::serve::transport::serve_attributed(&http, "scoped", unknown).await;
    assert_eq!(unknown.status(), 404, "a DELETE of an unknown MCP session");
}

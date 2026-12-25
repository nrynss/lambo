//! Binary+TOML parity (T8.7): every surface is driven through the *shipped
//! artifact* — the real `lambo` binary with a real `lambo.toml` — and asserts
//! the same outcomes the in-process tests assert.
//!
//! This is the process-level counterpart to the cargo tests. Where
//! `tests/t84_demo.rs` runs `demo::run_scenario` against an in-memory
//! `DemoOutcome`, `tests/cli_write_lease.rs` drives the CLI lease, and the
//! `src/mcp` / `src/cli/serve_web` unit tests hit the server in-process, each
//! surface here is spawned as `env!("CARGO_BIN_EXE_lambo")` with `--config
//! <toml>` and asserted over stdout / stdio / loopback HTTP.
//!
//! * The binary is resolved exactly like the existing process tests, via
//!   `CARGO_BIN_EXE_lambo` — Cargo injects the path of the binary built for
//!   the test profile, so a `--release` run exercises the release artifact
//!   with no extra build step.
//! * Each test uses a scratch `lambo.toml` (`[store] kind="sqlite"` +
//!   `[embedder] kind="fixture" dim=1024`) and a schema initialized with the
//!   binary's own idempotent `provision` verb — no live Cockroach cluster, no
//!   DSN.
//! * Only `std` subprocess/threads/TcpStream are used — no heavy new deps.
//!
//! Gated like the existing process tests (`tests/cli_write_lease.rs`), so it
//! runs under the `cargo test --features store-sqlite` row.
#![cfg(all(feature = "store-sqlite", feature = "embed-fixture", unix))]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

mod common;
use common::RuntimeDir;

// ---------------------------------------------------------------------------
// Scratch config + binary helpers
// ---------------------------------------------------------------------------

struct Scratch {
    dir: std::path::PathBuf,
    config: std::path::PathBuf,
    /// The `XDG_RUNTIME_DIR` every serve this test spawns resolves its endpoint
    /// under, so none can bind in the production endpoint directory (#15).
    runtime: RuntimeDir,
}

fn scratch(tag: &str) -> Scratch {
    let dir = std::env::temp_dir().join(format!(
        "lambo-binary-parity-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    let sqlite = dir.join("parity.sqlite");
    let sqlite_str = sqlite.to_str().expect("utf-8").to_string();
    let config = dir.join("lambo.toml");
    std::fs::write(
        &config,
        format!(
            "[store]\nkind = \"sqlite\"\npath = \"{sqlite_str}\"\n\n[embedder]\nkind = \"fixture\"\ndim = 1024\n"
        ),
    )
    .expect("write config");
    Scratch {
        dir,
        config,
        runtime: RuntimeDir::new(),
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        // Panic-safe: the unique /tmp scratch dir (parity.sqlite + WAL/shm) is
        // owned by this guard, so neither an assertion failure mid-test nor a
        // normal return leaks it.
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A `lambo` command with any ambient store/embedder/config env removed, so
/// the only configuration is the `--config <toml>` we pass (Level B).
fn lambo() -> Command {
    common::lambo_command()
}

struct Output {
    status: std::process::ExitStatus,
    stdout: String,
    stderr: String,
}

/// Run a subcommand to completion and capture (status, stdout, stderr).
fn run(cmd: &mut Command) -> Output {
    let out = cmd.output().expect("spawn lambo binary");
    Output {
        status: out.status,
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

/// A writer `derive` on the given config. Writers acquire the single-writer
/// lease, write, and release it on exit.
fn derive(s: &Scratch, session: &str, agent: &str, content: &str) -> Output {
    run(lambo().args([
        "--config",
        s.config.to_str().unwrap(),
        "derive",
        "--session",
        session,
        "--agent",
        agent,
        "--content",
        content,
        "--kind",
        "entity",
    ]))
}

/// Initialize the sqlite schema with the binary's own idempotent `provision`
/// verb (the CLI's `derive`/`serve` do not auto-migrate).
fn provision(s: &Scratch) -> Output {
    run(lambo().args(["--config", s.config.to_str().unwrap(), "provision"]))
}

fn sigterm(pid: u32) {
    let _ = Command::new("kill")
        .arg("-TERM")
        .arg(pid.to_string())
        .status();
}

// ---------------------------------------------------------------------------
// MCP stdio child (initialize/tools/list/tools/call over the real binary)
// ---------------------------------------------------------------------------

struct Mcp {
    guard: KillOnDrop,
    stdin: std::process::ChildStdin,
    rx: mpsc::Receiver<String>,
    _reader: std::thread::JoinHandle<()>,
}

fn spawn_serve_stdio(s: &Scratch, session: &str, agent: &str) -> Mcp {
    let mut cmd = lambo();
    s.runtime.isolate(&mut cmd);
    cmd.args([
        "--config",
        s.config.to_str().unwrap(),
        "serve",
        "--session",
        session,
        "--agent",
        agent,
        "--transport",
        "stdio",
    ]);
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn serve (stdio)");
    let stdout = child.stdout.take().expect("serve stdout");
    let (tx, rx) = mpsc::channel::<String>();
    let reader = std::thread::spawn(move || {
        let mut lines = BufReader::new(stdout).lines();
        while let Some(Ok(line)) = lines.next() {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let stdin = child.stdin.take().expect("serve stdin");
    Mcp {
        guard: KillOnDrop { child: Some(child) },
        stdin,
        rx,
        _reader: reader,
    }
}

impl Mcp {
    fn send(&mut self, frame: &str) {
        self.stdin.write_all(frame.as_bytes()).expect("write frame");
        self.stdin.write_all(b"\n").expect("write newline");
        self.stdin.flush().expect("flush frame");
    }

    /// Read the first newline-delimited JSON-RPC frame whose id matches.
    fn read_response(&self, id: u64) -> String {
        let needle = format!("\"id\": {id}");
        let needle_compact = format!("\"id\":{id}");
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let line = self
                .rx
                .recv_timeout(remaining)
                .unwrap_or_else(|e| panic!("no JSON-RPC frame with id {id} within 20s: {e}"));
            if line.contains(&needle) || line.contains(&needle_compact) {
                return line;
            }
        }
    }

    /// Every frame read up to and including the response to `id`.
    fn read_until_response(&self, id: u64) -> Vec<String> {
        let needle = format!("\"id\": {id}");
        let needle_compact = format!("\"id\":{id}");
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut seen = Vec::new();
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let line = self
                .rx
                .recv_timeout(remaining)
                .unwrap_or_else(|e| panic!("no JSON-RPC frame with id {id} within 20s: {e}"));
            let done = line.contains(&needle) || line.contains(&needle_compact);
            seen.push(line);
            if done {
                return seen;
            }
        }
    }

    /// Every frame that arrives within `wait`.
    fn frames_within(&self, wait: Duration) -> Vec<String> {
        let deadline = Instant::now() + wait;
        let mut seen = Vec::new();
        while let Ok(line) = self
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            seen.push(line);
        }
        seen
    }

    fn shutdown(mut self) {
        // Reap the serve stdio child deterministically. The owning KillOnDrop
        // guard reaps it again on drop (a no-op once reaped), so a panicking
        // assertion cannot leak a live `lambo serve` holding the session lease.
        self.guard.reap();
        drop(self.stdin);
        let _ = self._reader.join();
    }
}

/// Drive `initialize` and assert the server answer completes the handshake.
fn initialize(mcp: &mut Mcp) {
    mcp.send(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"binary-parity","version":"1"}}}"#);
    let init = mcp.read_response(1);
    assert!(
        init.contains("\"serverInfo\""),
        "serve did not complete initialize: {init}"
    );
}

/// Pull the `"name":"lambo_…"` tool names out of a `tools/list` frame.
fn tool_names(frame: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = frame;
    while let Some(i) = rest.find("\"name\":\"lambo_") {
        let after = &rest[i + "\"name\":\"lambo_".len()..];
        let end = after.find('"').expect("closing quote after tool name");
        names.push(format!("lambo_{}", &after[..end]));
        rest = &after[end..];
    }
    names.sort();
    names
}

const SEVEN_TOOLS: &[&str] = &[
    "lambo_derive",
    "lambo_inspect",
    "lambo_recall",
    "lambo_record_action",
    "lambo_reserve",
    "lambo_saints",
    "lambo_stats",
];

// ---------------------------------------------------------------------------
// Minimal HTTP client (std TcpStream) for the loopback serve-web surface
// ---------------------------------------------------------------------------

struct HttpResponse {
    status: u16,
    body: String,
}

fn http(addr: &str, method: &str, path: &str) -> HttpResponse {
    let mut sock = TcpStream::connect(addr).expect("connect serve-web");
    sock.set_read_timeout(Some(Duration::from_secs(10)))
        .expect("read timeout");
    let req = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    sock.write_all(req.as_bytes()).expect("write request");
    sock.flush().expect("flush request");
    let mut raw = Vec::new();
    sock.read_to_end(&mut raw).expect("read response");
    let raw = String::from_utf8_lossy(&raw);
    let (head, body) = raw.split_once("\r\n\r\n").expect("http header/body split");
    let status: u16 = head
        .split_whitespace()
        .nth(1)
        .expect("status code")
        .parse()
        .expect("parse status");
    HttpResponse {
        status,
        body: body.to_string(),
    }
}

/// Like [`http`], but returns `None` on connection refusal — used while a
/// freshly spawned server is still binding its socket.
fn try_http(addr: &str, method: &str, path: &str) -> Option<HttpResponse> {
    match TcpStream::connect(addr) {
        Ok(_) => Some(http(addr, method, path)),
        Err(_) => None,
    }
}

fn free_port() -> u16 {
    TcpListener::bind(("127.0.0.1", 0))
        .expect("bind ephemeral")
        .local_addr()
        .expect("local addr")
        .port()
}

/// Poll the server until a route answers or the deadline elapses. Tolerates
/// connection refusal while the server is still coming up.
fn wait_for(addr: &str, path: &str, seconds: u64) {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        if let Some(HttpResponse { status: 200, .. }) = try_http(addr, "GET", path) {
            return;
        }
        if Instant::now() >= deadline {
            let last = try_http(addr, "GET", path)
                .map(|r| format!("status {} {}", r.status, r.body))
                .unwrap_or_else(|| "connection refused".to_string());
            panic!("serve-web did not answer GET {path} within {seconds}s (last: {last})");
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// SIGTERM + reap a spawned serve process on drop, so a panicking assertion
/// cannot leak a live child that holds the harness open. The stop is graceful
/// first (SIGTERM drives the drain) but bounded: a child still alive after
/// [`KillOnDrop::GRACE`] is SIGKILLed, so a serve that ignores SIGTERM cannot
/// hang a panicking test.
struct KillOnDrop {
    child: Option<Child>,
}
impl KillOnDrop {
    /// How long a SIGTERMed child gets to exit before it is SIGKILLed.
    const GRACE: Duration = Duration::from_secs(10);

    /// SIGTERM, wait up to [`Self::GRACE`], then SIGKILL, and reap the child if
    /// it is still owned; safe to call more than once (a no-op on later calls
    /// once the child has been taken/reaped).
    fn reap(&mut self) {
        if let Some(mut child) = self.child.take() {
            sigterm(child.id());
            let deadline = Instant::now() + Self::GRACE;
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => return,
                    Ok(None) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    // Past the grace, or the wait itself failed: stop waiting.
                    _ => break,
                }
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
impl Drop for KillOnDrop {
    fn drop(&mut self) {
        self.reap();
    }
}

// ---------------------------------------------------------------------------
// 1. demo determinism: OUTCOME meets spec §13 and is byte-identical ×2
// ---------------------------------------------------------------------------

/// Extract the emitted `DemoOutcome::render` block from `lambo demo` stdout.
///
/// The narration (ACT banners, node ids, timings) is volatile; the *rendered
/// outcome* masks every volatile value (`<s>`, `<n>`, `<node>`) and is the
/// documented ×2 determinism bar. Its first line is the bare, un-indented
/// `scenario …` render line (everything before it is narration, indented).
fn outcome_block(stdout: &str) -> String {
    let lines: Vec<&str> = stdout.lines().collect();
    let start = lines
        .iter()
        .position(|l| l.starts_with("scenario") && !l.starts_with(' '))
        .expect("the demo stdout must carry the rendered OUTCOME block");
    lines[start..].join("\n")
}

#[test]
fn demo_outcome_meets_spec_13_and_is_identical_across_two_runs() {
    let s = scratch("demo");

    // Two invocations of the shipped binary against the same scratch store,
    // each minting a fresh session id (the binary's default — R3-1).
    let run1 = run(lambo().args([
        "--config",
        s.config.to_str().unwrap(),
        "demo",
        "--scenario",
        "rest-api",
    ]));
    let run2 = run(lambo().args([
        "--config",
        s.config.to_str().unwrap(),
        "demo",
        "--scenario",
        "rest-api",
    ]));

    assert_eq!(
        run1.status.code(),
        Some(0),
        "demo must exit 0; stderr=\n{}",
        run1.stderr
    );
    assert_eq!(
        run2.status.code(),
        Some(0),
        "demo (run 2) must exit 0; stderr=\n{}",
        run2.stderr
    );

    let o1 = outcome_block(&run1.stdout);
    let o2 = outcome_block(&run2.stdout);

    // ---- spec §13 headline counts (mirror t84_demo::assert_spec_13) ----
    assert!(o1.contains("scenario            rest-api"), "{o1}");
    assert!(o1.contains("interactions        12"), "{o1}");
    assert!(o1.contains("concepts            27"), "{o1}");
    assert!(o1.contains("edges               114"), "{o1}");
    // 15 since #36 PR 3: evidence-led Stage 1 admits ten Candidates (every
    // concept past the survival floor with dependents from two other
    // interactions), four of them reach Venerable and `user schema` alone
    // goes Canonical. Under the P90 quota it was 5.
    assert!(o1.contains("canonization_events 15"), "{o1}");
    assert!(o1.contains("canonical           1"), "{o1}");

    // Step 2 outcome: the single canonical is `user schema` with a Stage-3
    // blast radius of 15 (#36: nine children plus six actions that depend
    // on it).
    assert!(
        o1.contains("  user schema  blast_radius=15"),
        "the canonical line must name user schema with blast radius 15:\n{o1}"
    );
    // ...and it alone sits at Canonical (mirror of the `statuses` assertion).
    assert!(
        o1.contains("Canonical  user schema"),
        "user schema must be Canonical:\n{o1}"
    );

    // Step 3 recall context block: the canonical marker and the load-bearing
    // pillar line, verbatim (spec §13).
    assert!(
        o1.contains("user schema [Entity, canonical]"),
        "recall context is missing the canonical marker:\n{o1}"
    );
    assert!(
        o1.contains("⚑ Load-bearing pillar — 15 nodes depend on this. Modify with caution."),
        "recall context is missing the ⚑ load-bearing pillar line verbatim:\n{o1}"
    );

    // The ×2 bar: the OUTCOME blocks (volatile-masked) must be byte-identical.
    assert_eq!(
        o1, o2,
        "two binary runs of the same scenario must produce byte-identical OUTCOME blocks\n\
         ---- run 1 ----\n{o1}\n---- run 2 ----\n{o2}"
    );
}

// ---------------------------------------------------------------------------
// 2. CLI write + lease: a writer succeeds free, and fails closed under serve
// ---------------------------------------------------------------------------

#[test]
fn derive_writes_then_a_second_writer_fails_closed_under_serve() {
    let s = scratch("lease");
    const SESSION: &str = "t87-binary-lease";

    let prov = provision(&s);
    assert!(
        prov.status.success(),
        "provision must init the sqlite schema; stderr=\n{}",
        prov.stderr
    );

    // No serve: the first writer acquires the lease, writes, releases.
    let first = derive(&s, SESSION, "agent-free", "user schema");
    assert!(
        first.status.success(),
        "derive with no serve must succeed; stderr=\n{}",
        first.stderr
    );

    // Property (mirror cli_write_lease): a successful CLI write always releases
    // the session lease, so a second free writer can acquire again.
    let again = derive(&s, SESSION, "agent-lease-release-probe", "auth middleware");
    assert!(
        again.status.success(),
        "lease must be released after the first derive so a second writer can acquire; stderr=\n{}",
        again.stderr
    );

    // Serve holds the session (writer lease) over stdio; handshake so we know
    // the lease is held.
    let mut mcp = spawn_serve_stdio(&s, SESSION, "agent-a");
    initialize(&mut mcp);

    // A writer must fail closed, naming the holder.
    let refused = derive(&s, SESSION, "agent-b", "session store");
    assert!(
        !refused.status.success(),
        "derive while serve holds must fail closed; stdout=\n{}",
        refused.stdout
    );
    let stderr = &refused.stderr;
    assert!(
        stderr.contains("single-writer"),
        "must name the single-writer lease; stderr=\n{stderr}"
    );
    assert!(
        stderr.contains("agent-a"),
        "must name the holder (agent-a); stderr=\n{stderr}"
    );

    // Readers must still succeed while serve holds the lease (spec §2.2).
    for (name, args) in [
        ("saints", vec!["saints", "--session", SESSION]),
        ("stats", vec!["stats", "--session", SESSION]),
        (
            "recall",
            vec!["recall", "--session", SESSION, "--query", "user schema"],
        ),
        (
            "inspect",
            vec!["inspect", "--session", SESSION, "--focus", "user schema"],
        ),
    ] {
        let mut cmd = lambo();
        cmd.arg("--config").arg(s.config.to_str().unwrap());
        cmd.args(&args);
        let out = run(&mut cmd);
        assert!(
            out.status.success(),
            "{name} is a reader and must succeed while serve holds; stderr=\n{}",
            out.stderr
        );
    }

    mcp.shutdown();
}

// ---------------------------------------------------------------------------
// 3. serve-web: live data over loopback HTTP, and read-only (405)
// ---------------------------------------------------------------------------

#[test]
fn serve_web_serves_live_data_over_http_and_stays_read_only() {
    let s = scratch("serve-web");
    const SESSION: &str = "t87-binary-serveweb";

    let prov = provision(&s);
    assert!(prov.status.success(), "provision; stderr=\n{}", prov.stderr);

    // Seed the session with a writer derive (writer acquires/releases the lease).
    let seeded = derive(&s, SESSION, "agent-a", "user schema");
    assert!(
        seeded.status.success(),
        "seed derive; stderr=\n{}",
        seeded.stderr
    );

    let port = free_port();
    let addr = format!("127.0.0.1:{port}");

    let child = lambo()
        .args([
            "--config",
            s.config.to_str().unwrap(),
            "serve-web",
            "--session",
            SESSION,
            "--port",
            &port.to_string(),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn serve-web");
    // Terminate the server on drop, so a panicking assertion cannot leak a
    // live child (its open stderr would hold the test harness open to timeout).
    let _guard = KillOnDrop { child: Some(child) };

    // Server is up when the read-only stats endpoint answers.
    wait_for(&addr, "/api/stats", 30);

    // Live data after the derive, over loopback HTTP. /api/stats counts the
    // session; a reader mode; real node/edge/concept counts.
    let stats = http(&addr, "GET", "/api/stats");
    assert_eq!(stats.status, 200, "{}", stats.body);
    assert!(
        stats.body.contains(&format!("\"session\":\"{SESSION}\"")),
        "/api/stats must report the session: {}",
        stats.body
    );
    assert!(
        stats.body.contains("\"mode\":\"reader\""),
        "/api/stats must report a reader process: {}",
        stats.body
    );
    assert!(
        stats.body.contains("\"nodes\":")
            && stats.body.contains("\"edges\":")
            && stats.body.contains("\"concepts\":"),
        "/api/stats must carry real node/edge/concept counts: {}",
        stats.body
    );

    // /api/recall returns the live context block for the seeded concept.
    let recall = http(&addr, "GET", "/api/recall?q=user%20schema");
    assert_eq!(recall.status, 200, "{}", recall.body);
    assert!(
        recall.body.contains("user schema"),
        "/api/recall must return a context block naming the concept: {}",
        recall.body
    );

    // /api/events tails the canonization feed (may legitimately be empty for a
    // non-canonized session — it must still be a well-formed count payload).
    let events = http(&addr, "GET", "/api/events");
    assert_eq!(events.status, 200, "{}", events.body);
    assert!(
        events.body.contains("\"total\""),
        "/api/events must carry a total count: {}",
        events.body
    );

    // Read-only: a mutating verb on any route is Method Not Allowed.
    let pulse = http(&addr, "POST", "/api/pulse");
    assert_eq!(
        pulse.status, 405,
        "POST /api/pulse must be Method Not Allowed — serve-web is a read-only window: {}",
        pulse.body
    );

    // Clean shutdown: SIGTERM + reap via the guard (drives the graceful drain);
    // the scratch guard then removes the dir.
    drop(_guard);
}

// ---------------------------------------------------------------------------
// 4. MCP stdio: the seven spec tools plus the image tool (the fixture embeds
//    images, #22), a client timestamp is refused (F18), and an image derive
//    and its base64 cap work over stdio
// ---------------------------------------------------------------------------

#[test]
fn mcp_stdio_publishes_the_spec_tools_and_the_image_tool_and_refuses_a_client_timestamp() {
    let s = scratch("mcp");
    const SESSION: &str = "t87-binary-mcp";

    let prov = provision(&s);
    assert!(prov.status.success(), "provision; stderr=\n{}", prov.stderr);

    let mut mcp = spawn_serve_stdio(&s, SESSION, "agent-a");
    initialize(&mut mcp);

    // tools/list -> the seven spec §6.2 tools and lambo_stale, plus lambo_derive_image
    // because the fixture embedder embeds images (#22 design 6.1; a
    // text-only deployment lists exactly the eight core tools, pinned in-process by
    // src/mcp/server/tests/schemas.rs the_router_publishes_exactly_the_eight_core_tools).
    mcp.send(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#);
    let listed = mcp.read_response(2);
    assert!(
        !listed.contains("\"error\""),
        "tools/list must succeed, not error: {listed}"
    );
    let mut expected: Vec<&str> = SEVEN_TOOLS.to_vec();
    expected.push("lambo_stale");
    expected.push("lambo_derive_image");
    expected.sort();
    assert_eq!(
        tool_names(&listed),
        expected,
        "the spec's seven tools and the image tool; got: {listed}"
    );

    // F18 — a client-supplied timestamp is an unknown field and is refused.
    // `DeriveParams` is `deny_unknown_fields`; rmcp deserializes through
    // `Parameters<T>` and surfaces the serde failure as a readable tool error
    // (mirror of the module's F18 pinned tests, over the wire).
    mcp.send(
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"lambo_derive","arguments":{"agent_id":"agent-a","concepts":[{"content":"user schema","concept_type":"entity"}],"timestamp":"2020-01-01T00:00:00Z"}}}"#,
    );
    let refused = mcp.read_response(3);
    assert!(
        refused.contains("\"isError\":true"),
        "a client-supplied timestamp must be refused; resp=\n{refused}"
    );
    assert!(
        refused.contains("unknown field") && refused.contains("timestamp"),
        "the refusal must name the unknown timestamp field (F18); resp=\n{refused}"
    );

    // A malformed `event_time` is a contained per-call parameter error. The
    // process keeps its JSON-RPC connection alive and accepts the next call.
    mcp.send(
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"lambo_derive","arguments":{"agent_id":"agent-a","concepts":[{"content":"user schema","concept_type":"entity"}],"event_time":"not-rfc3339"}}}"#,
    );
    let malformed = mcp.read_response(4);
    assert!(
        malformed.contains("\"isError\":true"),
        "a malformed event_time must be a contained tool error; resp=\n{malformed}"
    );

    // The session is still healthy: a clean derive (no event_time) succeeds.
    mcp.send(
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"lambo_derive","arguments":{"agent_id":"agent-a","concepts":[{"content":"user schema","concept_type":"entity"}]}}}"#,
    );
    let ok = mcp.read_response(5);
    assert!(
        ok.contains("\"isError\":false"),
        "a clean derive must still succeed after the refusal; resp=\n{ok}"
    );

    // #22: an image derive over stdio is acked with a receipt (SQLite has
    // vector search, the fixture embeds the PNG) ...
    let png = {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode(lambo::embed::png_with_label("red saree"))
    };
    mcp.send(&format!(
        r#"{{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{{"name":"lambo_derive_image","arguments":{{"agent_id":"agent-a","caption":"render 17","concept_type":"resource","image_id":"r17","image":{{"mime":"image/png","data":"{png}"}}}}}}}}"#
    ));
    let image = mcp.read_response(6);
    assert!(
        image.contains("\"isError\":false") && image.contains("accepted 1 image concept"),
        "an image derive over stdio is acked; resp=\n{image}"
    );
    // ... and a field over its own cap in a frame under the frame cap is
    // still refused by the tool, before decoding, without echoing it.
    let over = "A".repeat(2_796_204 + 4);
    mcp.send(&format!(
        r#"{{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{{"name":"lambo_derive_image","arguments":{{"agent_id":"agent-a","caption":"too big","concept_type":"resource","image":{{"mime":"image/png","data":"{over}"}}}}}}}}"#
    ));
    let capped = mcp.read_response(7);
    assert!(
        capped.contains("\"isError\":true") && capped.contains("2796204-character limit"),
        "over-cap base64 is refused by name; resp len {}",
        capped.len()
    );
    assert!(capped.len() < 4096, "the refusal does not echo the payload");

    // #101: a frame over the 4 MiB frame cap is discarded before it is
    // parsed, and request 8 is answered with a request-too-large error
    // keyed to its id instead (review M2), not by the tool; the session
    // answers the next call. Without the cap rmcp parses it and the tool
    // refuses it by name; without the reply request 8 goes unanswered.
    let huge = "A".repeat(2 * 4 * 1024 * 1024);
    mcp.send(&format!(
        r#"{{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{{"name":"lambo_derive_image","arguments":{{"agent_id":"agent-a","caption":"far too big","concept_type":"resource","image":{{"mime":"image/png","data":"{huge}"}}}}}}}}"#
    ));
    mcp.send(r#"{"jsonrpc":"2.0","id":9,"method":"ping"}"#);
    let mut seen = mcp.read_until_response(9);
    // The ping can overtake a tool call rmcp has spawned, so give a
    // parsed request 8 time to be answered before concluding it was not.
    seen.extend(mcp.frames_within(Duration::from_secs(2)));
    let answers: Vec<&String> = seen
        .iter()
        .filter(|l| l.contains("\"id\":8") || l.contains("\"id\": 8"))
        .collect();
    assert!(
        answers.len() == 1
            && answers[0].contains("-32600")
            && answers[0].contains("request too large (over 4 MiB)"),
        "request 8 must be answered once, with the request-too-large error: {:?}",
        seen.iter()
            .map(|l| l.chars().take(200).collect::<String>())
            .collect::<Vec<_>>()
    );

    mcp.shutdown();
}

/// The refusal sentence in `text`, from `concept text` to `nothing was
/// written`, which every surface carries whole.
fn ambiguity_refusal(text: &str) -> String {
    let start = text
        .find("concept text")
        .unwrap_or_else(|| panic!("no refusal in:\n{text}"));
    let rest = &text[start..];
    let end = rest
        .find("nothing was written")
        .unwrap_or_else(|| panic!("the refusal does not end as expected:\n{text}"));
    rest[..end + "nothing was written".len()].to_string()
}

/// #403, with the issue's own four commands: the fourth, an Entity write
/// whose text is a stored Entity in another word order and a stored Logic in
/// its own, exits non-zero and names both concepts, and the same call over
/// MCP stdio is refused with the same sentence. Before #403 both reported a
/// match and recorded the citation on the Logic.
#[test]
fn an_ambiguous_label_is_the_same_refusal_on_the_cli_and_over_mcp() {
    let s = scratch("ambiguous");
    const SESSION: &str = "issue-403";
    let prov = provision(&s);
    assert!(prov.status.success(), "provision; stderr=\n{}", prov.stderr);
    let cli = |verb: &str, args: &[&str]| {
        let mut cmd = lambo();
        cmd.args(["--config", s.config.to_str().unwrap(), verb]);
        cmd.args(["--session", SESSION, "--agent", "repro"]);
        cmd.args(args);
        run(&mut cmd)
    };
    let entity = ["--kind", "entity", "--content"];
    let commands: [&[&str]; 3] = [
        &[
            "schema user",
            "--concept",
            "first evidence:logic",
            "--concept",
            "second evidence:logic",
        ],
        &["user schema", "--depends-on", "first evidence"],
        &[],
    ];
    for (n, rest) in commands.iter().enumerate() {
        let out = if n == 2 {
            cli("derive", &["--kind", "logic", "--content", "user schema"])
        } else {
            cli("derive", &[&entity[..], rest].concat())
        };
        assert!(
            out.status.success(),
            "command {}: stdout=\n{}\nstderr=\n{}",
            n + 1,
            out.stdout,
            out.stderr
        );
    }
    let fourth = cli(
        "derive",
        &[
            &entity[..],
            &["user schema", "--depends-on", "second evidence"],
        ]
        .concat(),
    );
    assert!(
        !fourth.status.success(),
        "the fourth command must be refused; stdout=\n{}",
        fourth.stdout
    );
    let refusal = ambiguity_refusal(&fourth.stderr);
    for part in [
        "\"user schema\" matches two concepts and is taken as neither",
        "\"schema user\", a label with the same words in another order",
        "a statement in this word order",
        "write it as \"schema user\"",
        "in a derive, declare the text as logic",
    ] {
        assert!(refusal.contains(part), "{part:?} in:\n{refusal}");
    }

    // An action's `--produces` is refused with the same sentence, and its
    // `--depends-on` as a reference that matches both.
    let produced = cli(
        "record-action",
        &["--action", "ran the migration", "--produces", "user schema"],
    );
    assert!(!produced.status.success(), "{}", produced.stdout);
    assert_eq!(ambiguity_refusal(&produced.stderr), refusal);
    let depended = cli(
        "record-action",
        &[
            "--action",
            "ran the migration",
            "--depends-on",
            "user schema",
        ],
    );
    assert!(!depended.status.success(), "{}", depended.stdout);
    assert!(
        depended.stderr.contains("matches 2 concepts")
            && depended.stderr.contains("full node id")
            && depended.stderr.contains("nothing was written"),
        "{}",
        depended.stderr
    );

    // The same call over MCP stdio.
    let mut mcp = spawn_serve_stdio(&s, SESSION, "repro");
    initialize(&mut mcp);
    mcp.send(
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"lambo_derive","arguments":{"agent_id":"repro","concepts":[{"content":"user schema","concept_type":"entity","depends_on":["second evidence"]}]}}}"#,
    );
    let frame: serde_json::Value =
        serde_json::from_str(&mcp.read_response(2)).expect("a JSON-RPC frame");
    let result = &frame["result"];
    assert_eq!(result["isError"], true, "{frame}");
    let text = result["content"][0]["text"].as_str().expect("text");
    assert!(text.contains("reference refused"), "{text}");
    assert_eq!(ambiguity_refusal(text), refusal);
    mcp.send(
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"lambo_record_action","arguments":{"agent_id":"repro","action":"ran the migration","produces":["user schema"]}}}"#,
    );
    let frame: serde_json::Value =
        serde_json::from_str(&mcp.read_response(3)).expect("a JSON-RPC frame");
    assert_eq!(frame["result"]["isError"], true, "{frame}");
    let text = frame["result"]["content"][0]["text"]
        .as_str()
        .expect("text");
    assert_eq!(ambiguity_refusal(text), refusal);
    // The label's own spelling is still accepted.
    mcp.send(
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"lambo_derive","arguments":{"agent_id":"repro","concepts":[{"content":"schema user","concept_type":"entity","depends_on":["second evidence"]}]}}}"#,
    );
    let ok = mcp.read_response(4);
    assert!(ok.contains("\"isError\":false"), "{ok}");
    mcp.shutdown();
}

/// #402, with the issue's own two commands: a statement named in the reverse
/// of its word order, then the reversed statement. The second exits non-zero
/// with the name's refusal and leaves the store as it was, and the same call
/// over MCP stdio is refused with the same sentence. Before #402 both
/// reported a match. The ways out the refusal gives are then followed on
/// both surfaces.
#[test]
fn a_reversed_statement_under_a_name_is_the_same_refusal_on_the_cli_and_over_mcp() {
    let s = scratch("name-order");
    const SESSION: &str = "issue-402";
    let prov = provision(&s);
    assert!(prov.status.success(), "provision; stderr=\n{}", prov.stderr);
    let cli = |verb: &str, args: &[&str]| {
        let mut cmd = lambo();
        cmd.args(["--config", s.config.to_str().unwrap(), verb]);
        cmd.args(["--session", SESSION]);
        cmd.args(args);
        run(&mut cmd)
    };
    let derive = |args: &[&str]| cli("derive", &[&["--agent", "repro"][..], args].concat());
    let first = derive(&[
        "--kind",
        "logic",
        "--content",
        "the store depends on the embedder",
        "--name",
        "embedder-depends-store",
    ]);
    assert!(first.status.success(), "{}", first.stderr);
    assert!(first.stdout.contains("1 created"), "{}", first.stdout);
    let before = cli("stats", &[]);
    assert!(before.status.success(), "{}", before.stderr);

    let reversed = [
        "--kind",
        "logic",
        "--content",
        "the embedder depends on the store",
    ];
    let second = derive(&reversed);
    assert!(
        !second.status.success(),
        "the second command must be refused; stdout=\n{}",
        second.stdout
    );
    assert!(
        second.stderr.contains("reference refused"),
        "{}",
        second.stderr
    );
    let refusal = ambiguity_refusal(&second.stderr);
    for part in [
        "\"the embedder depends on the store\" reaches the durable name \"embedder-depends-store\"",
        "is not written in that concept's word order",
        "to restate that concept, write it as \"the store depends on the embedder\"",
        "cite that id in the reworded concept's depends_on or against",
        "this text cannot be stored as a separate concept while the name holds its key",
    ] {
        assert!(refusal.contains(part), "{part:?} in:\n{refusal}");
    }
    let after = cli("stats", &[]);
    assert_eq!(
        after.stdout, before.stdout,
        "no node, edge or epoch moved for the refused write"
    );

    // The same call over MCP stdio, then the ways out.
    let mut mcp = spawn_serve_stdio(&s, SESSION, "repro");
    initialize(&mut mcp);
    let call = |concept: &str| {
        format!(
            r#"{{"jsonrpc":"2.0","id":ID,"method":"tools/call","params":{{"name":"lambo_derive","arguments":{{"agent_id":"repro","concepts":[{concept}]}}}}}}"#
        )
    };
    mcp.send(
        &call(r#"{"content":"the embedder depends on the store","concept_type":"logic"}"#)
            .replace("ID", "2"),
    );
    let frame: serde_json::Value =
        serde_json::from_str(&mcp.read_response(2)).expect("a JSON-RPC frame");
    assert_eq!(frame["result"]["isError"], true, "{frame}");
    let text = frame["result"]["content"][0]["text"]
        .as_str()
        .expect("text");
    assert!(text.contains("reference refused"), "{text}");
    assert_eq!(ambiguity_refusal(text), refusal);
    // The id the refusal shows, for `against`.
    let id = refusal
        .split("which belongs to concept ")
        .nth(1)
        .and_then(|rest| rest.split(' ').next())
        .expect("the named concept's id");
    let matched = "0 created (0 embedded), 1 matched existing";
    for (n, (concept, outcome)) in [
        (
            r#"{"content":"the store depends on the embedder","concept_type":"logic"}"#.to_string(),
            matched,
        ),
        (
            format!(
                r#"{{"content":"the embedder comes first, not the store","concept_type":"logic","against":["{id}"]}}"#
            ),
            "1 contradiction(s) recorded",
        ),
        (
            r#"{"content":"width checks follow from the dependency ruling","concept_type":"logic","depends_on":["embedder-depends-store"]}"#.to_string(),
            "1 citation(s) recorded",
        ),
        (
            r#"{"content":"the embedder depends on the store","concept_type":"entity"}"#.to_string(),
            matched,
        ),
    ]
    .iter()
    .enumerate()
    {
        let id = 3 + 2 * n as u64;
        mcp.send(&call(concept).replace("ID", &id.to_string()));
        let ok = mcp.read_response(id);
        assert!(ok.contains("\"isError\":false"), "{concept}: {ok}");
        // The ack only admits the write: wait until it is applied.
        let ack: serde_json::Value = serde_json::from_str(&ok).expect("a JSON-RPC frame");
        let receipt = &ack["result"]["structuredContent"]["receipt"];
        mcp.send(&format!(
            r#"{{"jsonrpc":"2.0","id":{},"method":"tools/call","params":{{"name":"lambo_stats","arguments":{{"agent_id":"repro","receipt":{receipt},"wait_ms":10000}}}}}}"#,
            id + 1
        ));
        let settled: serde_json::Value =
            serde_json::from_str(&mcp.read_response(id + 1)).expect("a JSON-RPC frame");
        let settled = &settled["result"]["structuredContent"]["receipt"];
        assert_eq!(settled["state"], "applied", "{concept}: {settled}");
        let detail = settled["detail"].as_str().expect("a detail");
        assert!(detail.contains(outcome), "{concept}: {detail}");
    }
    mcp.shutdown();

    // On the CLI, after the store was written and loaded again.
    let again = derive(&reversed);
    assert!(!again.status.success(), "{}", again.stdout);
    assert_eq!(ambiguity_refusal(&again.stderr), refusal);
    let restated = derive(&[
        "--kind",
        "logic",
        "--content",
        "the store depends on the embedder",
    ]);
    assert!(restated.status.success(), "{}", restated.stderr);
    assert!(
        restated.stdout.contains("0 created, 1 matched"),
        "{}",
        restated.stdout
    );
    let cited = derive(&[
        "--kind",
        "logic",
        "--content",
        "the store is not the first of the two",
        "--against",
        id,
    ]);
    assert!(cited.status.success(), "{}", cited.stderr);
    assert!(cited.stdout.contains("1 contradiction"), "{}", cited.stdout);
}

/// #385, with the issue's own two commands: two actions that differ only in
/// direction are two concepts on the CLI, and over MCP stdio the same two
/// texts are the two stored actions and create nothing. An action whose
/// text reaches a durable name in another word order is refused with the
/// same sentence on both surfaces, and the ways out it gives are followed
/// over MCP, each on its settled receipt.
#[test]
fn reversed_actions_are_two_concepts_on_the_cli_and_over_mcp() {
    let s = scratch("action-order");
    const SESSION: &str = "issue-385";
    const THERE: &str = "moved lease from store to graph";
    const BACK: &str = "moved lease from graph to store";
    let prov = provision(&s);
    assert!(prov.status.success(), "provision; stderr=\n{}", prov.stderr);
    let cli = |verb: &str, args: &[&str]| {
        let mut cmd = lambo();
        cmd.args(["--config", s.config.to_str().unwrap(), verb]);
        cmd.args(["--session", SESSION]);
        if verb != "stats" {
            cmd.args(["--agent", "repro"]);
        }
        cmd.args(args);
        run(&mut cmd)
    };
    let first = cli(
        "record-action",
        &["--action", THERE, "--produces", "lease in graph"],
    );
    assert!(first.status.success(), "{}", first.stderr);
    assert!(
        first.stdout.contains("2 concept(s) created"),
        "{}",
        first.stdout
    );
    let second = cli(
        "record-action",
        &["--action", BACK, "--produces", "lease in store"],
    );
    assert!(second.status.success(), "{}", second.stderr);
    assert!(
        second.stdout.contains("2 concept(s) created"),
        "the reverse is a new action with its own edge: {}",
        second.stdout
    );
    let again = cli(
        "record-action",
        &["--action", "Moved the lease from store to graph"],
    );
    assert!(again.status.success(), "{}", again.stderr);
    assert!(
        again.stdout.contains("0 concept(s) created"),
        "{}",
        again.stdout
    );

    // A ruling under a name spelled in the reverse of its word order.
    let named = cli(
        "derive",
        &[
            "--kind",
            "logic",
            "--content",
            "the store depends on the embedder",
            "--name",
            "embedder-depends-store",
        ],
    );
    assert!(named.status.success(), "{}", named.stderr);
    let before = cli("stats", &[]);
    let refused = cli(
        "record-action",
        &["--action", "the embedder depends on the store"],
    );
    assert!(!refused.status.success(), "{}", refused.stdout);
    let sentence = |text: &str| {
        let start = text
            .find("action text")
            .unwrap_or_else(|| panic!("no refusal in:\n{text}"));
        let rest = &text[start..];
        let end = rest.find("nothing was written").expect("the refusal's end");
        rest[..end + "nothing was written".len()].to_string()
    };
    let refusal = sentence(&refused.stderr);
    for part in [
        "action text \"the embedder depends on the store\" reaches the durable name \"embedder-depends-store\"",
        "is not written in that concept's word order",
        "to record that concept as the action, write it as \"the store depends on the embedder\"",
        "to record something else, reword the action",
        "cite that id in the reworded action's depends_on or against",
    ] {
        assert!(refusal.contains(part), "{part:?} in:\n{refusal}");
    }
    assert!(!refusal.contains('\t'), "{refusal}");
    let after = cli("stats", &[]);
    assert_eq!(
        after.stdout, before.stdout,
        "the refused action wrote nothing"
    );
    let id = refusal
        .split("which belongs to concept ")
        .nth(1)
        .and_then(|rest| rest.split(' ').next())
        .expect("the named concept's id")
        .to_string();

    let mut mcp = spawn_serve_stdio(&s, SESSION, "repro");
    initialize(&mut mcp);
    let call = |arguments: &str| {
        format!(
            r#"{{"jsonrpc":"2.0","id":ID,"method":"tools/call","params":{{"name":"lambo_record_action","arguments":{{"agent_id":"repro",{arguments}}}}}}}"#
        )
    };
    mcp.send(&call(r#""action":"the embedder depends on the store""#).replace("ID", "2"));
    let frame: serde_json::Value =
        serde_json::from_str(&mcp.read_response(2)).expect("a JSON-RPC frame");
    assert_eq!(frame["result"]["isError"], true, "{frame}");
    let text = frame["result"]["content"][0]["text"]
        .as_str()
        .expect("text");
    assert_eq!(sentence(text), refusal);

    let none = "recorded action: 0 concept(s) created";
    for (n, (arguments, outcome)) in [
        // The two stored actions, each by its own text.
        (format!(r#""action":"{THERE}""#), none),
        (format!(r#""action":"{BACK}""#), none),
        // The ways out of the refusal.
        (
            r#""action":"the store depends on the embedder""#.to_string(),
            none,
        ),
        (
            format!(r#""action":"swapped the embedder and the store","depends_on":["{id}"]"#),
            "recorded action: 1 concept(s) created",
        ),
        (
            r#""action":"undid the embedder and store swap","against":["embedder-depends-store"]"#
                .to_string(),
            "recorded action: 1 concept(s) created",
        ),
    ]
    .iter()
    .enumerate()
    {
        let id = 3 + 2 * n as u64;
        mcp.send(&call(arguments).replace("ID", &id.to_string()));
        let ok = mcp.read_response(id);
        assert!(ok.contains("\"isError\":false"), "{arguments}: {ok}");
        // The ack only admits the write: wait until it is applied.
        let ack: serde_json::Value = serde_json::from_str(&ok).expect("a JSON-RPC frame");
        let receipt = &ack["result"]["structuredContent"]["receipt"];
        mcp.send(&format!(
            r#"{{"jsonrpc":"2.0","id":{},"method":"tools/call","params":{{"name":"lambo_stats","arguments":{{"agent_id":"repro","receipt":{receipt},"wait_ms":10000}}}}}}"#,
            id + 1
        ));
        let settled: serde_json::Value =
            serde_json::from_str(&mcp.read_response(id + 1)).expect("a JSON-RPC frame");
        let settled = &settled["result"]["structuredContent"]["receipt"];
        assert_eq!(settled["state"], "applied", "{arguments}: {settled}");
        let detail = settled["detail"].as_str().expect("a detail");
        assert!(detail.contains(outcome), "{arguments}: {detail}");
    }
    mcp.shutdown();

    // On the CLI again, after the store was written and loaded again.
    let again = cli(
        "record-action",
        &["--action", "the embedder depends on the store"],
    );
    assert!(!again.status.success(), "{}", again.stdout);
    assert_eq!(sentence(&again.stderr), refusal);
    for text in [THERE, BACK] {
        let out = cli("record-action", &["--action", text]);
        assert!(out.status.success(), "{}", out.stderr);
        assert!(
            out.stdout.contains("0 concept(s) created"),
            "{}",
            out.stdout
        );
    }
}

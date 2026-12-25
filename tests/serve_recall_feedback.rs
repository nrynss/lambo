//! #380 part 2: recall feedback across a real process boundary.
//!
//! `src/mcp/server/tests/feedback.rs` drives the composition `call_tool` runs.
//! This file drives the shipped binary over stdio, so the answers here went
//! through the real `call_tool` and the real router: `lambo serve` with and
//! without `--feedback <PATH>`, a restart, and a second client that reaches
//! the holder through the stdio proxy.

#![cfg(all(feature = "store-sqlite", feature = "embed-fixture", unix))]

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use lambo::store::{GraphStore, SqliteStore};
use serde_json::{json, Value};

mod common;
use common::{RuntimeDir, ScratchDir, ServeChild, RUNTIME_DIR_VAR};

const SESSION: &str = "recall-feedback-wire";

/// One `lambo serve` subprocess on stdio.
struct Serve {
    child: ServeChild,
    stdin: ChildStdin,
    rx: mpsc::Receiver<String>,
    pid: u32,
    next: u64,
}

impl Serve {
    fn spawn(cfg: &Path, agent: &str, runtime: &RuntimeDir, feedback: Option<&Path>) -> Self {
        Self::spawn_logging(cfg, agent, runtime, feedback, Stdio::inherit())
    }

    /// [`Serve::spawn`], with the process log, which is stderr, sent to `log`.
    fn spawn_logging(
        cfg: &Path,
        agent: &str,
        runtime: &RuntimeDir,
        feedback: Option<&Path>,
        log: Stdio,
    ) -> Self {
        let mut command = common::lambo_command();
        command.env(RUNTIME_DIR_VAR, runtime.path()).args([
            "--config",
            cfg.to_str().unwrap(),
            "serve",
            "--session",
            SESSION,
            "--agent",
            agent,
            "--transport",
            "stdio",
        ]);
        if let Some(path) = feedback {
            command.arg("--feedback").arg(path);
        }
        let mut child = ServeChild::new(
            command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(log)
                .spawn()
                .unwrap_or_else(|e| panic!("spawn {agent}: {e}")),
        );
        let pid = child.id();
        let stdout = child.stdout.take().expect("stdout");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut lines = BufReader::new(stdout).lines();
            while let Some(Ok(line)) = lines.next() {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let stdin = child.stdin.take().expect("stdin");
        let mut serve = Self {
            child,
            stdin,
            rx,
            pid,
            next: 1,
        };
        let init = serve.request(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "feedback-test", "version": "1"},
            }),
        );
        assert!(init["result"]["serverInfo"].is_object(), "{init}");
        serve.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        serve
    }

    fn send(&mut self, frame: &Value) {
        writeln!(self.stdin, "{frame}").expect("write frame");
        self.stdin.flush().expect("flush frame");
    }

    /// One request and its answer, bounded so a hang fails.
    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            let line = self
                .rx
                .recv_timeout(remaining)
                .unwrap_or_else(|e| panic!("no answer to {method} (id {id}): {e}"));
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if v.get("id").and_then(Value::as_u64) == Some(id) {
                return v;
            }
        }
    }

    fn call(&mut self, tool: &str, args: Value) -> Value {
        self.request("tools/call", json!({"name": tool, "arguments": args}))
    }

    /// A write, waited for until it is applied. Returns the write's answer.
    fn write(&mut self, tool: &str, args: Value) -> Value {
        let agent = args["agent_id"].as_str().expect("agent id").to_string();
        let out = self.call(tool, args);
        let receipt = out["result"]["structuredContent"]["receipt"]
            .as_str()
            .unwrap_or_else(|| panic!("{tool} carries a receipt: {out}"))
            .to_string();
        let waited = self.call(
            "lambo_stats",
            json!({"agent_id": agent, "receipt": receipt, "wait_ms": 4000}),
        );
        assert_eq!(
            waited["result"]["structuredContent"]["receipt"]["state"],
            json!("applied"),
            "{waited}"
        );
        out
    }

    /// SIGTERM, then a clean exit, so that a serve that crashes at its end or
    /// never gets there fails the test.
    fn stop(mut self) {
        let sent = Command::new("kill")
            .arg("-TERM")
            .arg(self.pid.to_string())
            .status()
            .expect("run kill");
        assert!(sent.success(), "kill -TERM {}: {sent}", self.pid);
        let exit = self
            .child
            .wait_with_output_within(Duration::from_secs(30))
            .expect("the serve exits within 30 s of SIGTERM")
            .expect("wait for the serve");
        assert!(exit.status.success(), "after SIGTERM: {}", exit.status);
    }
}

fn scratch(tag: &str) -> (ScratchDir, std::path::PathBuf) {
    let dir = ScratchDir::new(&format!("lambo-380-{tag}"));
    let db = dir.join("lambo.db");
    let cfg = dir.join("lambo.toml");
    std::fs::write(
        &cfg,
        format!(
            "[store]\nkind = \"sqlite\"\npath = \"{}\"\n\n[embedder]\nkind = \"fixture\"\ndim = 1024\n",
            db.display()
        ),
    )
    .expect("write config");
    tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(async {
            let store = SqliteStore::connect(db.to_str().unwrap()).expect("connect");
            store.init_schema().await.expect("init schema");
        });
    (dir, cfg)
}

fn lines_of(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .lines()
        .map(|l| serde_json::from_str(l).expect("a JSON line"))
        .collect()
}

fn derive(agent: &str, content: &str) -> Value {
    json!({
        "agent_id": agent,
        "concepts": [{"content": content, "concept_type": "observation"}],
    })
}

fn with_feedback(mut args: Value, feedback: Value) -> Value {
    args["feedback"] = feedback;
    args
}

fn schema_of<'a>(tools: &'a Value, name: &str) -> &'a Value {
    tools["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .find(|t| t["name"] == json!(name))
        .unwrap_or_else(|| panic!("{name} is listed"))
}

/// Without the flag the binary publishes neither field, refuses both as the
/// unknown fields they are, issues no handle and writes no file.
#[test]
fn without_the_flag_the_wire_has_no_feedback() {
    let (dir, cfg) = scratch("off");
    let runtime = RuntimeDir::new();
    let mut s = Serve::spawn(&cfg, "agent-a", &runtime, None);

    let tools = s.request("tools/list", json!({}));
    let listed = tools.to_string();
    assert!(
        !listed.contains("recall_id") && !listed.contains("feedback"),
        "{listed}"
    );

    s.write(
        "lambo_derive",
        derive("agent-a", "the retry queue drains oldest first"),
    );
    let recalled = s.call(
        "lambo_recall",
        json!({"agent_id": "agent-a", "query": "retry queue"}),
    );
    assert_eq!(recalled["result"]["isError"], json!(false), "{recalled}");
    assert!(!recalled.to_string().contains("recall_id"), "{recalled}");

    for (tool, args) in [
        (
            "lambo_recall",
            json!({"agent_id": "agent-a", "query": "retry queue", "intent": "other"}),
        ),
        (
            "lambo_derive",
            with_feedback(
                derive("agent-a", "never written"),
                json!({"recall_id": "r00000000", "effect": "none"}),
            ),
        ),
    ] {
        // The router answers arguments that do not parse with an error
        // result that holds its own message, and nothing beside it.
        let refused = s.call(tool, args);
        assert_eq!(refused["result"]["isError"], json!(true), "{refused}");
        let message = refused["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            message.starts_with("failed to deserialize parameters: unknown field `"),
            "{message}"
        );
        assert!(
            refused["result"].get("structuredContent").is_none(),
            "{refused}"
        );
    }
    s.stop();
    let left: Vec<String> = std::fs::read_dir(&*dir)
        .expect("scratch dir")
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| !name.starts_with("lambo."))
        .collect();
    assert!(left.is_empty(), "no other file was written: {left:?}");
}

/// With the flag, through the real `call_tool`: the fields are published, a
/// recall is issued a handle, a feedback on a later derive is accepted, and
/// one on a call the router refuses is answered in that error result. After a
/// restart the old handle is refused as unknown and the derive that carries
/// it is applied; both runs append to the one file.
#[test]
fn restart_refuses_old_handles() {
    let (dir, cfg) = scratch("restart");
    let runtime = RuntimeDir::new();
    let events = dir.join("feedback.jsonl");
    let mut s = Serve::spawn(&cfg, "agent-a", &runtime, Some(&events));

    let tools = s.request("tools/list", json!({}));
    let recall = schema_of(&tools, "lambo_recall");
    assert!(
        recall["inputSchema"]["properties"]["intent"].is_object(),
        "{recall}"
    );
    for name in ["lambo_recall", "lambo_derive", "lambo_record_action"] {
        let tool = schema_of(&tools, name);
        assert!(
            tool["inputSchema"]["properties"]["feedback"].is_object(),
            "{tool}"
        );
    }
    assert!(
        schema_of(&tools, "lambo_inspect")["inputSchema"]["properties"]
            .get("feedback")
            .is_none()
    );

    s.write(
        "lambo_derive",
        derive("agent-a", "the retry queue drains oldest first"),
    );
    let ask = json!({"agent_id": "agent-a", "query": "retry queue", "intent": "resume_work"});
    let first = s.call("lambo_recall", ask.clone());
    let handle = |out: &Value| {
        out["result"]["structuredContent"]["recall_id"]
            .as_str()
            .unwrap_or_else(|| panic!("a recall_id: {out}"))
            .to_string()
    };
    let (one, two, three) = (
        handle(&first),
        handle(&s.call("lambo_recall", ask.clone())),
        handle(&s.call("lambo_recall", ask)),
    );
    let node = first["result"]["structuredContent"]["hits"][0]["node_id"]
        .as_str()
        .expect("a hit")
        .to_string();
    let blocks = first["result"]["content"].as_array().unwrap();
    assert_eq!(
        blocks.last().unwrap()["text"],
        json!(format!("recall_id: {one}")),
        "{first}"
    );

    let accepted = s.write(
        "lambo_derive",
        with_feedback(
            derive("agent-a", "the queue order was confirmed"),
            json!({"recall_id": one, "pick": &node[..8], "effect": "confirmed_plan"}),
        ),
    );
    assert_eq!(
        accepted["result"]["structuredContent"]["feedback"],
        json!({"status": "accepted"}),
        "{accepted}"
    );
    // A call the router refuses says what became of its feedback.
    let mut bad = with_feedback(
        derive("agent-a", "never written"),
        json!({"recall_id": two, "effect": "none"}),
    );
    bad["bogus"] = json!(1);
    let refused = s.call("lambo_derive", bad);
    assert_eq!(refused["result"]["isError"], json!(true), "{refused}");
    assert!(
        refused["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("unknown field `bogus`"),
        "{refused}"
    );
    assert_eq!(
        refused["result"]["structuredContent"],
        json!({"feedback": {"status": "accepted"}}),
        "{refused}"
    );
    s.stop();

    let mut s = Serve::spawn(&cfg, "agent-a", &runtime, Some(&events));
    let late = s.write(
        "lambo_derive",
        with_feedback(
            derive("agent-a", "written after the restart"),
            json!({"recall_id": three, "effect": "none"}),
        ),
    );
    assert_eq!(
        late["result"]["structuredContent"]["feedback"],
        json!({"status": "refused", "reason": "unknown_recall"}),
        "{late}"
    );
    let found = s.call(
        "lambo_recall",
        json!({"agent_id": "agent-a", "query": "written after the restart"}),
    );
    assert!(
        found["result"]["structuredContent"]["context"]
            .as_str()
            .unwrap()
            .contains("written after the restart"),
        "{found}"
    );
    s.stop();

    let lines = lines_of(&events);
    let kinds: Vec<&str> = lines.iter().map(|l| l["kind"].as_str().unwrap()).collect();
    assert_eq!(
        kinds,
        [
            "exposure",
            "exposure",
            "exposure",
            "feedback",
            "feedback",
            "feedback_refused",
            "exposure",
        ]
    );
    assert_eq!(lines[0]["intent"], json!("resume_work"));
    assert_eq!(lines[3]["pick"]["node_id"], json!(node));
    assert_eq!(lines[5]["reason"], json!("unknown"));
    let text = std::fs::read_to_string(&events).unwrap();
    for word in ["retry", "queue", "oldest", "restart", "order was", "never"] {
        assert!(
            !text.contains(word),
            "{word} reached the event file:\n{text}"
        );
    }
}

/// A second client reaches the holder through the proxy. Its handles are the
/// holder's: issued there, answered there, and owned by the agent id it
/// sent. The proxy's own `--feedback` path is never opened, and the proxy says
/// so once; the holder does not.
#[test]
fn a_proxied_client_uses_the_holders_handles() {
    let (dir, cfg) = scratch("proxy");
    let runtime = RuntimeDir::new();
    let (holder_file, proxy_file) = (dir.join("holder.jsonl"), dir.join("proxy.jsonl"));
    let (holder_log, proxy_log) = (dir.join("holder.log"), dir.join("proxy.log"));
    let log_to = |path: &Path| Stdio::from(std::fs::File::create(path).expect("log file"));
    let mut a = Serve::spawn_logging(
        &cfg,
        "agent-a",
        &runtime,
        Some(&holder_file),
        log_to(&holder_log),
    );
    let mut b = Serve::spawn_logging(
        &cfg,
        "agent-b",
        &runtime,
        Some(&proxy_file),
        log_to(&proxy_log),
    );

    a.write(
        "lambo_derive",
        derive("agent-a", "the retry queue drains oldest first"),
    );
    let recalled = b.call(
        "lambo_recall",
        json!({"agent_id": "agent-b", "query": "retry queue"}),
    );
    let handle = recalled["result"]["structuredContent"]["recall_id"]
        .as_str()
        .unwrap_or_else(|| panic!("the proxied recall carries a handle: {recalled}"))
        .to_string();
    let feedback = json!({"recall_id": handle, "effect": "none"});

    // The holder's own client, under another agent id, cannot answer it.
    let foreign = a.write(
        "lambo_derive",
        with_feedback(
            derive("agent-a", "a note from the holder"),
            feedback.clone(),
        ),
    );
    assert_eq!(
        foreign["result"]["structuredContent"]["feedback"],
        json!({"status": "refused", "reason": "unknown_recall"}),
        "{foreign}"
    );
    let own = b.write(
        "lambo_record_action",
        with_feedback(
            json!({"agent_id": "agent-b", "action": "read the queue order"}),
            feedback,
        ),
    );
    assert_eq!(
        own["result"]["structuredContent"]["feedback"],
        json!({"status": "accepted"}),
        "{own}"
    );
    b.stop();
    a.stop();

    assert!(!proxy_file.exists(), "the proxy opened its own event file");
    let warned = |log: &Path| -> Vec<String> {
        let said = std::fs::read_to_string(log).expect("process log");
        said.lines()
            .filter(|l| l.contains("--feedback is ignored"))
            .map(str::to_string)
            .collect()
    };
    let said = warned(&proxy_log);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains("WARN") && said[0].contains(proxy_file.to_str().unwrap()),
        "{said:?}"
    );
    assert_eq!(warned(&holder_log), [""; 0], "the holder ignores nothing");
    let lines = lines_of(&holder_file);
    let kinds: Vec<&str> = lines.iter().map(|l| l["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["exposure", "feedback_refused", "feedback"]);
    assert_eq!(lines[0]["agent_id"], json!("agent-b"));
    assert_eq!(lines[1]["reason"], json!("foreign"));
    assert_eq!(lines[2]["carried_by"], json!("lambo_record_action"));
    assert_eq!(lines[2]["agent_id"], json!("agent-b"));
}

/// An event file whose open never returns (a FIFO nobody reads) delays no
/// call. The shutdown waits for its writer as long as for the ledger's, then
/// gives up and says which file and which counter it is about.
#[test]
fn a_stuck_event_file_delays_nothing_and_is_named_at_the_shutdown() {
    let (dir, cfg) = scratch("stuck");
    let runtime = RuntimeDir::new();
    let (fifo, log) = (dir.join("feedback.fifo"), dir.join("serve.log"));
    let made = Command::new("mkfifo").arg(&fifo).status();
    if !made.is_ok_and(|status| status.success()) {
        eprintln!("skipped: no FIFO can be made here");
        return;
    }
    let mut s = Serve::spawn_logging(
        &cfg,
        "agent-a",
        &runtime,
        Some(&fifo),
        Stdio::from(std::fs::File::create(&log).expect("log file")),
    );
    let recalled = s.call(
        "lambo_recall",
        json!({"agent_id": "agent-a", "query": "retry queue"}),
    );
    let handle = &recalled["result"]["structuredContent"]["recall_id"];
    let out = s.write(
        "lambo_derive",
        with_feedback(
            derive("agent-a", "the retry queue drains oldest first"),
            json!({"recall_id": handle, "effect": "none"}),
        ),
    );
    assert_eq!(
        out["result"]["structuredContent"]["feedback"],
        json!({"status": "accepted"}),
        "{out}"
    );
    s.stop();

    let said = std::fs::read_to_string(&log).expect("process log");
    let about = |what: &str| -> &str {
        let mut lines = said.lines().filter(|l| l.contains(what));
        let line = lines.next().unwrap_or_else(|| panic!("{what}: {said}"));
        assert_eq!(lines.next(), None, "once: {said}");
        line
    };
    let gave_up = about("writer did not drain within the shutdown budget");
    assert!(
        gave_up.contains("recall feedback event file:")
            && gave_up.contains("feedback_dropped_lines"),
        "{gave_up}"
    );
    let closed = about("recall feedback event file closed");
    assert!(
        closed.contains("written=0") && closed.contains("dropped=2"),
        "{closed}"
    );
    assert!(!said.contains("ledger_dropped_lines"), "{said}");
}

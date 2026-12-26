//! #380 part 2: recall feedback on the wire, on the server alone. Every call
//! here goes through [`LamboServer::carrying`], the function `call_tool`
//! runs, with the router's own refusal of parameters that do not parse; the
//! real `call_tool`, a restart and a proxy are driven across the process
//! boundary in `tests/serve_recall_feedback.rs`.

use std::collections::BTreeSet;

use rmcp::model::CallToolResponse;

use super::*;
use crate::feedback::{Effect, Handle, Intent};
use crate::mcp::server::FeedbackLog;

/// A server with recall feedback on, its log, and the scratch directory the
/// event file is in.
struct Rig {
    s: LamboServer,
    log: Arc<FeedbackLog>,
    _dir: crate::test_util::ScratchDir,
}

impl Rig {
    /// Wait for the writer, then every line of the event file.
    fn events(&self, expect_lines: u64) -> Vec<serde_json::Value> {
        read_ledger(self.log.events(), expect_lines)
    }

    /// The event file as it is on disk, once `expect_lines` are written.
    fn file(&self, expect_lines: u64) -> String {
        self.events(expect_lines);
        std::fs::read_to_string(self.log.events().path()).expect("event file")
    }
}

/// `s` with recall feedback on, writing to a scratch file.
fn on(s: LamboServer, tag: &str) -> Rig {
    let dir = crate::test_util::ScratchDir::new(&format!("lambo-380-{tag}"));
    let log = FeedbackLog::open(dir.join("feedback.jsonl"));
    Rig {
        s: s.with_feedback(Arc::clone(&log)),
        log,
        _dir: dir,
    }
}

async fn rig(tag: &str) -> Rig {
    on(server(&format!("fb-{tag}")).await, tag)
}

/// One tool call as `call_tool` runs it: through `carrying`, then the
/// router's step. Before any tool body runs, rmcp's router answers
/// arguments that do not parse into the tool's parameters with an error
/// result that holds its own message (`into_tool_argument_error`), and so
/// does this.
async fn wire(
    s: &LamboServer,
    name: &str,
    args: serde_json::Value,
) -> Result<CallToolResult, rmcp::ErrorData> {
    fn parse<T: serde::de::DeserializeOwned>(
        v: serde_json::Value,
    ) -> Result<Parameters<T>, rmcp::ErrorData> {
        serde_json::from_value(v).map(Parameters).map_err(|e| {
            rmcp::ErrorData::invalid_params(format!("failed to deserialize parameters: {e}"), None)
        })
    }
    fn router_step(
        out: Result<CallToolResult, rmcp::ErrorData>,
    ) -> Result<CallToolResponse, rmcp::ErrorData> {
        let out = out.unwrap_or_else(|refused| {
            CallToolResult::error(vec![ContentBlock::text(refused.message)])
        });
        Ok(CallToolResponse::Complete(out))
    }
    let serde_json::Value::Object(map) = args else {
        panic!("arguments are an object");
    };
    let answer = s
        .carrying(name, Some(map), |args| async move {
            let args = serde_json::Value::Object(args.unwrap_or_default());
            let out = async {
                Ok(match name {
                    "lambo_recall" => s.lambo_recall(parse(args)?).await,
                    "lambo_derive" => s.lambo_derive(parse(args)?).await,
                    "lambo_record_action" => s.lambo_record_action(parse(args)?).await,
                    "lambo_inspect" => s.lambo_inspect(parse(args)?).await,
                    "lambo_reserve" => s.lambo_reserve(parse(args)?).await,
                    "lambo_stats" => s.lambo_stats(parse(args)?).await,
                    other => panic!("unknown tool {other}"),
                })
            };
            router_step(out.await)
        })
        .await?;
    match answer {
        CallToolResponse::Complete(out) => Ok(out),
        other => panic!("a tool answers with a result: {other:?}"),
    }
}

/// What the router said to arguments it refused, and what the answer
/// carries beside it.
struct Refused {
    message: String,
    data: Option<serde_json::Value>,
}

trait RouterRefusal {
    /// The answer to a call whose arguments the router refused: an error
    /// result whose first text is the router's own message.
    fn expect_refusal(self, what: &str) -> Refused;
}

impl RouterRefusal for Result<CallToolResult, rmcp::ErrorData> {
    fn expect_refusal(self, what: &str) -> Refused {
        let out = self.unwrap_or_else(|e| panic!("{what}: an error result, not {e:?}"));
        assert_eq!(out.is_error, Some(true), "{what}: {out:?}");
        let message = texts(&out).first().cloned().unwrap_or_default();
        assert!(
            message.starts_with("failed to deserialize parameters: "),
            "{what}: {message}"
        );
        Refused {
            message,
            data: out.structured_content,
        }
    }
}

/// [`wire`] for a call the router accepts, with a write waited for.
async fn sent(s: &LamboServer, name: &str, args: serde_json::Value) -> CallToolResult {
    let agent = args["agent_id"].as_str().unwrap_or_default().to_string();
    let out = wire(s, name, args).await.expect("the router accepts it");
    let receipt = out
        .structured_content
        .as_ref()
        .and_then(|v| v.get("receipt"))
        .and_then(|v| v.as_str())
        .and_then(|r| r.parse::<crate::writeq::ReceiptId>().ok());
    if let Some(id) = receipt {
        let answer = s
            .receipt_pipeline(id)
            .wait(&AgentId::new(&agent), id, crate::writeq::RECEIPT_WAIT_MAX)
            .await;
        assert!(answer.is_settled(), "{name}: {}", answer.tag());
    }
    out
}

async fn derive_one(s: &LamboServer, content: &str) -> CallToolResult {
    sent(
        s,
        "lambo_derive",
        json!({"agent_id": "agent-a", "concepts": [{"content": content, "concept_type": "logic"}]}),
    )
    .await
}

async fn recall_of(s: &LamboServer, mut args: serde_json::Value) -> CallToolResult {
    if args.get("agent_id").is_none() {
        args["agent_id"] = json!("agent-a");
    }
    let out = sent(s, "lambo_recall", args).await;
    assert_eq!(out.is_error, Some(false), "{out:?}");
    out
}

fn structured(out: &CallToolResult) -> &serde_json::Value {
    out.structured_content.as_ref().expect("structured content")
}

/// The handle a recall result carries.
fn recall_id(out: &CallToolResult) -> String {
    structured(out)["recall_id"]
        .as_str()
        .unwrap_or_else(|| panic!("a recall_id: {out:?}"))
        .to_string()
}

/// The verdict a result carries.
fn verdict(out: &CallToolResult) -> serde_json::Value {
    structured(out)["feedback"].clone()
}

fn texts(out: &CallToolResult) -> Vec<String> {
    out.content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()))
        .collect()
}

fn node_ids(out: &CallToolResult) -> Vec<String> {
    structured(out)["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .map(|h| h["node_id"].as_str().expect("node id").to_string())
        .collect()
}

fn short(id: &str) -> String {
    id[..8].to_string()
}

/// A derive that carries `feedback`, waited for.
async fn answer(s: &LamboServer, content: &str, feedback: serde_json::Value) -> CallToolResult {
    sent(
        s,
        "lambo_derive",
        json!({
            "agent_id": "agent-a",
            "concepts": [{"content": content, "concept_type": "observation"}],
            "feedback": feedback,
        }),
    )
    .await
}

fn has_concept(s: &LamboServer, content: &str) -> bool {
    s.mem
        .graph()
        .read()
        .concepts()
        .any(|c| c.content == content)
}

fn kinds(lines: &[serde_json::Value]) -> Vec<&str> {
    lines.iter().map(|l| l["kind"].as_str().unwrap()).collect()
}

// ---------------------------------------------------------------------------
// Off
// ---------------------------------------------------------------------------

/// Without `--feedback` the two fields are the unknown fields they always
/// were, refused by the router with its own words, and nothing of the
/// feature shows: no handle, no extra block, no sentence, no stats key.
#[tokio::test]
async fn off_refuses_the_fields_as_before() {
    let s = server("fb-off").await;
    derive_one(&s, "the pagination cursor is opaque").await;

    let refused = wire(
        &s,
        "lambo_recall",
        json!({"agent_id": "agent-a", "query": "pagination", "intent": "other"}),
    )
    .await
    .expect_refusal("an unknown field");
    assert!(
        refused
            .message
            .starts_with("failed to deserialize parameters: unknown field `intent`, expected"),
        "{}",
        refused.message
    );
    assert_eq!(refused.data, None);
    for tool in ["lambo_recall", "lambo_derive", "lambo_record_action"] {
        let mut args = json!({
            "agent_id": "agent-a",
            "query": "pagination",
            "concepts": [{"content": "x is y", "concept_type": "logic"}],
            "action": "did a thing",
            "feedback": {"recall_id": "r00000000", "effect": "none"},
        });
        let keep: &[&str] = match tool {
            "lambo_recall" => &["agent_id", "query", "feedback"],
            "lambo_derive" => &["agent_id", "concepts", "feedback"],
            _ => &["agent_id", "action", "feedback"],
        };
        args.as_object_mut()
            .unwrap()
            .retain(|k, _| keep.contains(&k.as_str()));
        let refused = wire(&s, tool, args)
            .await
            .expect_refusal("an unknown field");
        assert!(
            refused.message.starts_with(
                "failed to deserialize parameters: unknown field `feedback`, expected"
            ),
            "{tool}: {}",
            refused.message
        );
        assert_eq!(refused.data, None, "{tool}");
    }
    assert!(
        !has_concept(&s, "x is y"),
        "the refused derive wrote nothing"
    );

    // A plain recall through `carrying` is the tool's own answer.
    let args = json!({"agent_id": "agent-a", "query": "pagination cursor"});
    call_raw(&s, "lambo_stats", json!({"agent_id": "agent-a"})).await;
    let through = wire(&s, "lambo_recall", args.clone()).await.unwrap();
    let direct = call_raw(&s, "lambo_recall", args).await;
    assert_eq!(through, direct);
    assert!(structured(&through).get("recall_id").is_none());
    assert!(texts(&through).iter().all(|t| !t.contains("recall_id")));

    let info = s.get_info().instructions.expect("instructions");
    assert!(!info.contains("feedback"), "{info}");
    let stats = call_raw(&s, "lambo_stats", json!({"agent_id": "agent-a"})).await;
    assert!(structured(&stats).get("feedback_dropped_lines").is_none());
    assert!(s.feedback_log().is_none());
    s.mem.close().await.expect("close");
}

/// With feedback on, the tools that do not carry it still refuse the
/// fields, and the two writes refuse `intent`.
#[tokio::test]
async fn on_only_the_three_tools_take_the_fields() {
    let r = rig("three").await;
    let refused = wire(
        &r.s,
        "lambo_inspect",
        json!({"agent_id": "agent-a", "focus": "x", "feedback": {"recall_id": "r00000000", "effect": "none"}}),
    )
    .await
    .expect_refusal("inspect carries no feedback");
    assert!(refused.message.contains("unknown field `feedback`"));
    assert_eq!(refused.data, None, "nothing was judged");
    let refused = wire(
        &r.s,
        "lambo_derive",
        json!({
            "agent_id": "agent-a",
            "concepts": [{"content": "x is y", "concept_type": "logic"}],
            "intent": "other",
        }),
    )
    .await
    .expect_refusal("a derive has no intent");
    assert!(refused.message.contains("unknown field `intent`"));
    r.log.shutdown();
    assert_eq!(r.log.events().counters().written(), 0);
    r.s.mem.close().await.expect("close");
}

// ---------------------------------------------------------------------------
// Published text
// ---------------------------------------------------------------------------

/// The on state's wire, pinned byte for byte: the three carrying tools'
/// descriptions and schemas are the second golden's, every other tool's are
/// the first golden's, and the instructions are the off text plus one
/// appended sentence.
#[tokio::test]
async fn on_schemas_are_pinned_to_their_own_golden() {
    let off: serde_json::Value =
        serde_json::from_str(include_str!("tool_schemas.golden.json")).expect("golden parses");
    let on_golden: serde_json::Value =
        serde_json::from_str(include_str!("tool_schemas.feedback.golden.json"))
            .expect("golden parses");
    let plain = server("fb-golden").await;
    let off_info = plain.get_info().instructions.expect("instructions");
    let r = on(plain, "golden");
    let published = tools(&r.s);
    assert_eq!(published.len(), 9);
    let mut changed = BTreeSet::new();
    for t in published {
        let name = t.name.as_ref();
        let want = match on_golden.get(name) {
            Some(want) => {
                changed.insert(name.to_string());
                want
            }
            None => &off[name],
        };
        assert_eq!(
            serde_json::to_string(&json!(t.description)).unwrap(),
            serde_json::to_string(&want["description"]).unwrap(),
            "{name} description"
        );
        assert_eq!(
            serde_json::to_string(&*t.input_schema).unwrap(),
            serde_json::to_string(&want["inputSchema"]).unwrap(),
            "{name} input schema"
        );
    }
    assert_eq!(
        changed.into_iter().collect::<Vec<_>>(),
        ["lambo_derive", "lambo_recall", "lambo_record_action"]
    );
    // The schema's words are the rule's words.
    let recall = &on_golden["lambo_recall"]["inputSchema"]["properties"];
    let effects: Vec<&str> = Effect::ALL.iter().map(|e| e.as_str()).collect();
    assert_eq!(
        recall["feedback"]["properties"]["effect"]["enum"],
        json!(effects)
    );
    let mut intents: Vec<serde_json::Value> =
        Intent::ALL.iter().map(|i| json!(i.as_str())).collect();
    intents.push(serde_json::Value::Null);
    assert_eq!(recall["intent"]["enum"], json!(intents));

    let info = r.s.get_info().instructions.expect("instructions");
    let more = info.strip_prefix(off_info.as_str()).expect("appended");
    assert!(
        more.starts_with(" Recall feedback (experimental) is on:")
            && more.contains("never put it in depends_on"),
        "{more}"
    );
    r.s.mem.close().await.expect("close");
}

/// An agent that follows the instructions to the letter is never refused:
/// each object they spell, with its placeholders filled in and every effect
/// they give for it, is accepted. Together they cover every effect.
#[tokio::test]
async fn feedback_sent_as_the_instructions_say_is_accepted() {
    let r = rig("instructions").await;
    derive_one(&r.s, "the retry queue drains oldest first").await;
    let info = r.s.get_info().instructions.expect("instructions");
    let (_, said) = info
        .split_once("Recall feedback (experimental) is on:")
        .expect("the added sentences");
    let templates: Vec<&str> = said
        .match_indices("feedback = {")
        .map(|(at, start)| {
            let object = &said[at + start.len() - 1..];
            &object[..=object.find('}').expect("the object ends")]
        })
        .collect();
    let [about_a_hit, of_no_use] = templates[..] else {
        panic!("one object about a hit and one for none: {templates:?}");
    };
    let (_, listed) = said.split_once("with effect ").expect("the effects");
    let (listed, _) = listed.split_once(';').expect("the list ends");
    let listed: Vec<&str> = listed.split(", ").flat_map(|w| w.split(" or ")).collect();

    let mut sent_as_told = Vec::new();
    for effect in &listed {
        sent_as_told.push((*effect, about_a_hit.replace("<effect>", effect)));
    }
    sent_as_told.push(("none", of_no_use.to_string()));
    assert!(
        said.contains("the effect is unsure, with or without pick"),
        "{said}"
    );
    sent_as_told.push(("unsure", about_a_hit.replace("<effect>", "unsure")));
    sent_as_told.push(("unsure", of_no_use.replace("\"none\"", "\"unsure\"")));

    let mut covered = BTreeSet::new();
    for (i, (effect, object)) in sent_as_told.iter().enumerate() {
        let recalled = recall_of(&r.s, json!({"query": "retry queue"})).await;
        let object = object
            .replace("<that recall_id>", &recall_id(&recalled))
            .replace("<the id of the hit>", &short(&node_ids(&recalled)[0]));
        assert!(!object.contains('<'), "a placeholder is left: {object}");
        let feedback: serde_json::Value = serde_json::from_str(&object).expect("one JSON object");
        assert_eq!(feedback["effect"], json!(effect), "{object}");
        let out = answer(&r.s, &format!("told {i}"), feedback).await;
        assert_eq!(verdict(&out), json!({"status": "accepted"}), "{object}");
        covered.insert(*effect);
    }
    let every: BTreeSet<&str> = Effect::ALL.iter().map(|e| e.as_str()).collect();
    assert_eq!(covered, every);
    r.s.mem.close().await.expect("close");
}

// ---------------------------------------------------------------------------
// The carrying call is never failed or changed
// ---------------------------------------------------------------------------

/// Every malformed `feedback` rides on a derive that is applied all the
/// same, and is answered `refused: malformed` on that derive's result.
#[tokio::test]
async fn bad_feedback_never_fails_the_call() {
    let r = rig("bad").await;
    let live = recall_id(&recall_of(&r.s, json!({"query": "anything at all"})).await);
    let long = "x".repeat(2_000);
    let shapes = [
        json!("a sentence, not an object"),
        json!(17),
        json!(true),
        json!([{"recall_id": live, "effect": "none"}]),
        json!({}),
        json!({"recall_id": live}),
        json!({"effect": "none"}),
        json!({"recall_id": live, "effect": "none", "note": "it helped"}),
        json!({"recall_id": live, "effect": "changed_plan"}),
        json!({"recall_id": live, "effect": "none", "pick": "ab12cd34"}),
        json!({"recall_id": live, "effect": "helpful", "pick": "ab12cd34"}),
        json!({"recall_id": live, "effect": "unsure", "pick": "not an id"}),
        json!({"recall_id": 12, "effect": "none"}),
        json!({"recall_id": live, "effect": ["none"]}),
        json!({"recall_id": "ab12cd34", "effect": "none"}),
        json!({"recall_id": live, "effect": "none", "pick": long}),
    ];
    for (i, shape) in shapes.iter().enumerate() {
        let content = format!("fact number {i} survives its feedback");
        let out = answer(&r.s, &content, shape.clone()).await;
        assert_eq!(out.is_error, Some(false), "{shape}: {out:?}");
        assert!(structured(&out)["receipt"].is_string(), "{shape}");
        assert!(
            has_concept(&r.s, &content),
            "{shape}: the derive was applied"
        );
        assert_eq!(
            verdict(&out),
            json!({"status": "refused", "reason": "malformed"}),
            "{shape}"
        );
        let said = texts(&out);
        let line = said.last().expect("a text line");
        assert!(
            line.starts_with("feedback: refused (malformed): "),
            "{line}"
        );
    }
    // None of them used the handle up.
    let out = answer(
        &r.s,
        "the last fact",
        json!({"recall_id": live, "effect": "none"}),
    )
    .await;
    assert_eq!(verdict(&out), json!({"status": "accepted"}));
    assert!(
        texts(&out).iter().all(|t| !t.starts_with("feedback:")),
        "an accepted feedback adds no text: {out:?}"
    );
    // `null` is no feedback at all.
    let out = answer(&r.s, "a fact with a null", serde_json::Value::Null).await;
    assert!(structured(&out).get("feedback").is_none());
    let lines = r.events(2 + shapes.len() as u64);
    assert_eq!(
        kinds(&lines)
            .iter()
            .filter(|k| **k == "feedback_refused")
            .count(),
        shapes.len()
    );
    r.s.mem.close().await.expect("close");
}

/// The derive's own answer with a feedback is the answer without one, plus
/// the `feedback` key (and, for a refusal, one text line at the end).
#[tokio::test]
async fn the_verdict_is_the_only_difference_in_the_answer() {
    let r = rig("same").await;
    let plain = server("fb-same").await;
    let live = recall_id(&recall_of(&r.s, json!({"query": "anything"})).await);
    for (i, feedback) in [
        json!({"recall_id": live, "effect": "none"}),
        json!({"recall_id": "r00000000", "effect": "none"}),
    ]
    .into_iter()
    .enumerate()
    {
        let content = format!("the same fact {i}");
        let with = answer(&r.s, &content, feedback).await;
        let without = sent(
            &plain,
            "lambo_derive",
            json!({
                "agent_id": "agent-a",
                "concepts": [{"content": content, "concept_type": "observation"}],
            }),
        )
        .await;
        let mut with_structured = structured(&with).clone();
        let mut without_structured = structured(&without).clone();
        let v = with_structured.as_object_mut().unwrap().remove("feedback");
        assert!(v.is_some());
        // The receipt id is drawn per call.
        for s in [&mut with_structured, &mut without_structured] {
            s["receipt"] = json!("r");
        }
        assert_eq!(with_structured, without_structured);
        let (with_texts, without_texts) = (texts(&with), texts(&without));
        let scrub = |t: &str| {
            t.replace(structured(&with)["receipt"].as_str().unwrap(), "r")
                .replace(structured(&without)["receipt"].as_str().unwrap(), "r")
        };
        let extra = usize::from(i == 1);
        assert_eq!(with_texts.len(), without_texts.len() + extra);
        for (a, b) in with_texts.iter().zip(&without_texts) {
            assert_eq!(scrub(a), scrub(b));
        }
        assert_eq!(with.is_error, without.is_error);
        // Take the settled receipts, so the next answers carry none.
        for s in [&r.s, &plain] {
            sent(s, "lambo_stats", json!({"agent_id": "agent-a"})).await;
        }
    }
    r.s.mem.close().await.expect("close");
    plain.mem.close().await.expect("close");
}

/// A call that is itself refused still says what became of its feedback:
/// by the router (parameters that do not parse) and by the tool (a bad
/// parameter) in the error result, and any other error of the dispatch in
/// its data.
#[tokio::test]
async fn a_refused_call_still_reports_its_feedback() {
    let r = rig("refused").await;
    let first = recall_id(&recall_of(&r.s, json!({"query": "anything"})).await);
    let second = recall_id(&recall_of(&r.s, json!({"query": "anything else"})).await);

    let refused = wire(
        &r.s,
        "lambo_derive",
        json!({
            "agent_id": "agent-a",
            "concepts": [{"content": "never written", "concept_type": "logic"}],
            "bogus": 1,
            "feedback": {"recall_id": first, "effect": "none"},
        }),
    )
    .await
    .expect_refusal("the router refuses the unknown field");
    assert!(
        refused.message.contains("unknown field `bogus`"),
        "the refusal is the router's own, about the other field: {}",
        refused.message
    );
    assert_eq!(
        refused.data,
        Some(json!({"feedback": {"status": "accepted"}}))
    );
    assert!(!has_concept(&r.s, "never written"));

    // Any other error of the dispatch comes back as it was, with the verdict
    // in its data.
    let third = recall_id(&recall_of(&r.s, json!({"query": "a third"})).await);
    let serde_json::Value::Object(args) = json!({
        "agent_id": "agent-a",
        "concepts": [],
        "feedback": {"recall_id": third, "effect": "none"},
    }) else {
        unreachable!()
    };
    let failed =
        r.s.carrying("lambo_derive", Some(args), |args| async move {
            assert!(!args.unwrap().contains_key("feedback"));
            Err(rmcp::ErrorData::internal_error("the dispatch failed", None))
        })
        .await
        .expect_err("the dispatch's own error");
    assert_eq!(failed.message, "the dispatch failed");
    assert_eq!(
        failed.data,
        Some(json!({"feedback": {"status": "accepted"}}))
    );

    let out = wire(
        &r.s,
        "lambo_recall",
        json!({
            "agent_id": "agent-a",
            "query": "   ",
            "feedback": {"recall_id": second, "effect": "none"},
        }),
    )
    .await
    .expect("the tool ran");
    assert_eq!(out.is_error, Some(true), "{out:?}");
    assert_eq!(verdict(&out), json!({"status": "accepted"}));
    assert!(structured(&out).get("recall_id").is_none());

    // A refused agent id owns no handle, and its call is refused as before.
    let out = wire(
        &r.s,
        "lambo_recall",
        json!({
            "agent_id": "",
            "query": "anything",
            "feedback": {"recall_id": first, "effect": "none"},
        }),
    )
    .await
    .expect("the tool ran");
    assert_eq!(out.is_error, Some(true));
    assert_eq!(
        verdict(&out),
        json!({"status": "refused", "reason": "unknown_recall"})
    );

    // Three exposures, three accepted, one refused; the two failed recalls
    // were issued nothing.
    let lines = r.events(7);
    assert_eq!(
        kinds(&lines),
        [
            "exposure",
            "exposure",
            "feedback",
            "exposure",
            "feedback",
            "feedback",
            "feedback_refused"
        ]
    );
    assert_eq!(lines[2]["carried_by"], json!("lambo_derive"));
    assert_eq!(lines[5]["carried_by"], json!("lambo_recall"));
    r.s.mem.close().await.expect("close");
}

/// A panic in the judgement is contained: the derive is applied, carries no
/// verdict, and the next feedback is judged as usual.
#[tokio::test]
async fn a_panic_in_the_judgement_leaves_the_call_alone() {
    let r = rig("panic").await;
    let live = recall_id(&recall_of(&r.s, json!({"query": "anything"})).await);
    r.log
        .panic_next
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let out = answer(
        &r.s,
        "written through a panic",
        json!({"recall_id": live, "effect": "none"}),
    )
    .await;
    assert_eq!(out.is_error, Some(false), "{out:?}");
    assert!(has_concept(&r.s, "written through a panic"));
    assert!(structured(&out).get("feedback").is_none());
    let out = answer(
        &r.s,
        "written after it",
        json!({"recall_id": live, "effect": "none"}),
    )
    .await;
    assert_eq!(verdict(&out), json!({"status": "accepted"}));
    r.s.mem.close().await.expect("close");
}

/// A panic at the issue is contained too: the recall answers as it does with
/// feedback off, without a handle, and the next one carries a handle.
#[tokio::test]
async fn a_panic_at_the_issue_leaves_the_recall_alone() {
    let r = rig("issue-panic").await;
    derive_one(&r.s, "the retry queue drains oldest first").await;
    r.log
        .panic_next_issue
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let out = recall_of(&r.s, json!({"query": "retry queue"})).await;
    assert_eq!(node_ids(&out).len(), 1, "{out:?}");
    assert!(structured(&out).get("recall_id").is_none(), "{out:?}");
    assert!(texts(&out).iter().all(|t| !t.contains("recall_id")));

    let next = recall_of(&r.s, json!({"query": "retry queue"})).await;
    let live = recall_id(&next);
    let lines = r.events(1);
    assert_eq!(lines[0]["recall_id"], json!(live));
    r.s.mem.close().await.expect("close");
}

/// An event file that cannot be written costs lines, which are counted in
/// `lambo_stats`, and no call.
#[tokio::test]
async fn an_unwritable_event_file_drops_and_counts() {
    let dir = crate::test_util::ScratchDir::new("lambo-380-unwritable");
    let log = FeedbackLog::open(dir.join("no-such-dir").join("feedback.jsonl"));
    let s = server("fb-unwritable")
        .await
        .with_feedback(Arc::clone(&log));
    let stats = sent(&s, "lambo_stats", json!({"agent_id": "agent-a"})).await;
    assert_eq!(structured(&stats)["feedback_dropped_lines"], json!(0));
    let live = recall_id(&recall_of(&s, json!({"query": "anything"})).await);
    let out = answer(&s, "a fact", json!({"recall_id": live, "effect": "none"})).await;
    assert_eq!(verdict(&out), json!({"status": "accepted"}));
    assert!(has_concept(&s, "a fact"));
    let deadline = Instant::now() + Duration::from_secs(10);
    while log.events().counters().dropped() < 2 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    let stats = sent(&s, "lambo_stats", json!({"agent_id": "agent-a"})).await;
    assert_eq!(structured(&stats)["feedback_dropped_lines"], json!(2));
    s.mem.close().await.expect("close");
}

// ---------------------------------------------------------------------------
// What was shown
// ---------------------------------------------------------------------------

/// Three facts on one subject, recalled in a stable order, with the context
/// blocks of that recall.
async fn three_ranked(r: &Rig) -> (Vec<String>, Vec<String>) {
    for content in [
        "the retry queue retry budget is five retry attempts per retry window",
        "the retry queue drains oldest first",
        "a queue of retry jobs is bounded",
    ] {
        derive_one(&r.s, content).await;
    }
    let out = recall_of(&r.s, json!({"query": "retry queue", "top_k": 3})).await;
    let ids = node_ids(&out);
    assert_eq!(ids.len(), 3, "{out:?}");
    let context = structured(&out)["context"].as_str().unwrap();
    let blocks: Vec<String> = context.split("\n\n").map(str::to_string).collect();
    assert_eq!(blocks.len(), 3, "{context}");
    (ids, blocks)
}

/// A budget that fits exactly the first block.
fn first_block_only(blocks: &[String]) -> usize {
    crate::recall::format::default_token_count(&blocks[0])
}

/// A hit the budget cut is shown when its warning line was sent: the handle's
/// block names it, the pick is accepted, and the event says `warned`.
#[tokio::test]
async fn pick_of_a_warned_cut_hit_is_accepted() {
    let r = rig("warned").await;
    let (ids, blocks) = three_ranked(&r).await;
    let reserved = sent(
        &r.s,
        "lambo_reserve",
        json!({"agent_id": "agent-b", "node_id": ids[2], "ttl_seconds": 600}),
    )
    .await;
    assert_eq!(reserved.is_error, Some(false), "{reserved:?}");

    let out = recall_of(
        &r.s,
        json!({"query": "retry queue", "top_k": 3, "max_tokens": first_block_only(&blocks)}),
    )
    .await;
    // What was sent: the first block alone, the cut hit's warning line, and
    // the handle's block naming that hit.
    assert_eq!(node_ids(&out), ids, "the same order");
    let said = texts(&out);
    assert_eq!(said[0], blocks[0]);
    let warning = said
        .iter()
        .find(|t| t.starts_with("warnings:"))
        .expect("a warnings block");
    assert!(warning.contains("Reserved by agent-b"), "{warning}");
    let handle = recall_id(&out);
    assert_eq!(
        said.last().unwrap(),
        &format!(
            "recall_id: {handle} (warned, not shown: {})",
            short(&ids[2])
        )
    );

    // The warning stands on no hit, so the instructions send the agent to that
    // line, and the id it finds there is the pick.
    let info = r.s.get_info().instructions.expect("instructions");
    assert!(info.contains(PICK_FOR_A_WARNING), "{info}");
    let line = said.iter().find(|t| t.starts_with("recall_id: ")).unwrap();
    let listed = line.split("warned, not shown: ").nth(1).unwrap();
    let picked = answer(
        &r.s,
        "the warning stopped an edit",
        json!({"recall_id": handle, "pick": listed.trim_end_matches(')'), "effect": "avoided_error"}),
    )
    .await;
    assert_eq!(verdict(&picked), json!({"status": "accepted"}));

    let lines = r.events(3);
    let exposure = &lines[1];
    assert_eq!(exposure["kind"], json!("exposure"));
    assert_eq!(exposure["returned"], json!(3));
    assert_eq!(
        exposure["shown"],
        json!([
            {"pos": 0, "session": "fb-warned", "node_id": ids[0], "how": "whole", "also": []},
            {"pos": 2, "session": "fb-warned", "node_id": ids[2], "how": "warned", "also": []},
        ])
    );
    assert_eq!(
        lines[2]["pick"],
        json!({
            "session": "fb-warned",
            "node_id": ids[2],
            "hit": {"pos": 2, "session": "fb-warned", "node_id": ids[2], "how": "warned"},
        })
    );
    r.s.mem.close().await.expect("close");
}

/// A hit the budget cut without a warning line was not shown: it is in the
/// structured hits, and a pick of it is refused and counted.
#[tokio::test]
async fn pick_of_a_silent_cut_hit_is_refused() {
    let r = rig("silent").await;
    let (ids, blocks) = three_ranked(&r).await;
    let out = recall_of(
        &r.s,
        json!({"query": "retry queue", "top_k": 3, "max_tokens": first_block_only(&blocks)}),
    )
    .await;
    assert_eq!(node_ids(&out), ids);
    let handle = recall_id(&out);
    let said = texts(&out);
    assert_eq!(said, [blocks[0].clone(), format!("recall_id: {handle}")]);

    let refused = answer(
        &r.s,
        "a pick of a hit that was cut",
        json!({"recall_id": handle, "pick": short(&ids[1]), "effect": "changed_plan"}),
    )
    .await;
    assert_eq!(
        verdict(&refused),
        json!({"status": "refused", "reason": "not_shown"})
    );
    // The handle is still open for the hit that was shown.
    let accepted = answer(
        &r.s,
        "a pick of the hit that was shown",
        json!({"recall_id": handle, "pick": ids[0], "effect": "changed_plan"}),
    )
    .await;
    assert_eq!(verdict(&accepted), json!({"status": "accepted"}));

    let lines = r.events(4);
    assert_eq!(lines[1]["shown"].as_array().unwrap().len(), 1);
    assert_eq!(lines[1]["shown"][0]["how"], json!("whole"));
    assert_eq!(lines[2]["kind"], json!("feedback_refused"));
    assert_eq!(lines[2]["reason"], json!("not_shown"));
    assert_eq!(lines[3]["pick"]["hit"]["pos"], json!(0));
    r.s.mem.close().await.expect("close");
}

/// What the instructions and the refusal of a pick say to pick for a warning.
const PICK_FOR_A_WARNING: &str = "for a warning, pick the hit it was printed on or, when that \
     hit was cut, the id that the recall_id line lists as warned";

/// The refusal of a pick that names two hits does not send the caller away
/// from an id that can be picked: one id in two sessions names one hit where
/// the two are one hit and its merged copy.
#[test]
fn the_refusals_of_a_pick_say_what_can_be_picked() {
    let text = crate::mcp::server::feedback::refusal_text;
    let ambiguous = text(crate::feedback::Refusal::AmbiguousPick);
    assert!(
        ambiguous.contains("send the full node id. A node id that stands under two hits cannot be"),
        "{ambiguous}"
    );
    assert!(!ambiguous.contains("session"), "{ambiguous}");
    let not_shown = text(crate::feedback::Refusal::NotShown);
    assert!(not_shown.contains(PICK_FOR_A_WARNING), "{not_shown}");
}

/// An id printed inside a warning is not the pick, whether the warning is in
/// the hit's block or in a line of its own: the refusal says to pick the hit
/// the warning was printed on, and that pick is accepted.
#[tokio::test]
async fn an_id_inside_a_warning_is_not_the_pick() {
    const REMOVED: &str = "list-all was removed in v0.22";
    let r = rig("inside").await;
    derive_one(&r.s, "alpha endpoint lists all memos").await;
    let id_of = |content: &str| {
        let graph = r.s.mem.graph().read();
        let concept = graph.concepts().find(|c| c.content == content);
        concept.expect("stored").id.0.to_string()
    };
    let cited = id_of("alpha endpoint lists all memos");
    for (agent, content, key) in [
        ("agent-a", "zeta client pages through results", "depends_on"),
        ("agent-b", REMOVED, "against"),
    ] {
        let mut concept = json!({"content": content, "concept_type": "logic"});
        concept[key] = json!([short(&cited)]);
        let out = sent(
            &r.s,
            "lambo_derive",
            json!({"agent_id": agent, "concepts": [concept]}),
        )
        .await;
        assert_eq!(out.is_error, Some(false), "{out:?}");
    }
    let against = id_of(REMOVED);
    r.s.mem.settle_daemon().await;

    let out = recall_of(&r.s, json!({"query": "zeta client pages", "top_k": 1})).await;
    let ids = node_ids(&out);
    assert_eq!(ids, [id_of("zeta client pages through results")]);
    let said = texts(&out).join("\n");
    let handle = recall_id(&out);
    let mut printed = 0;
    for inside in [&cited, &against] {
        if !said.contains(&short(inside)) {
            continue;
        }
        printed += 1;
        let refused = answer(
            &r.s,
            &format!("a pick of {inside}"),
            json!({"recall_id": handle, "pick": short(inside), "effect": "avoided_error"}),
        )
        .await;
        assert_eq!(
            verdict(&refused),
            json!({"status": "refused", "reason": "not_shown"})
        );
        let line = texts(&refused).pop().unwrap();
        assert!(
            line.contains("not the id of a hit that recall showed")
                && line.contains(PICK_FOR_A_WARNING),
            "{line}"
        );
    }
    assert_eq!(printed, 2, "the warning prints both ids: {said}");
    let accepted = answer(
        &r.s,
        "a pick of the hit the warning was on",
        json!({"recall_id": handle, "pick": short(&ids[0]), "effect": "avoided_error"}),
    )
    .await;
    assert_eq!(verdict(&accepted), json!({"status": "accepted"}));
    r.s.mem.close().await.expect("close");
}

/// The first block cut to the budget is shown as `truncated`, and nothing
/// after it is shown.
#[tokio::test]
async fn the_truncated_first_block_is_shown() {
    let r = rig("truncated").await;
    let long = format!("pagination ledger {}", "entry detail ".repeat(250));
    derive_one(&r.s, &long).await;
    derive_one(&r.s, "the pagination ledger is append only").await;
    let out = recall_of(
        &r.s,
        json!({"query": "pagination ledger entry detail", "max_tokens": 200}),
    )
    .await;
    let ids = node_ids(&out);
    assert_eq!(
        structured(&out)["hits"][0]["truncated_in_context"],
        json!(true)
    );
    assert!(texts(&out)[0].contains("[truncated: "));
    let handle = recall_id(&out);
    let picked = answer(
        &r.s,
        "the long one helped",
        json!({"recall_id": handle, "pick": short(&ids[0]), "effect": "confirmed_plan"}),
    )
    .await;
    assert_eq!(verdict(&picked), json!({"status": "accepted"}));
    let lines = r.events(2);
    assert_eq!(
        lines[0]["shown"],
        json!([{"pos": 0, "session": "fb-truncated", "node_id": ids[0], "how": "truncated", "also": []}])
    );
    assert_eq!(lines[1]["pick"]["hit"]["how"], json!("truncated"));
    r.s.mem.close().await.expect("close");
}

/// Every `also <id>` of the context text, block by block: the block's own
/// short id, then the ids printed beside it with the session each names.
fn printed_also(context: &str, own_session: &str) -> Vec<(String, Vec<(String, String)>)> {
    let hex = |s: &str| -> Option<String> {
        let id: String = s.chars().take(8).collect();
        (id.len() == 8 && id.chars().all(|c| c.is_ascii_hexdigit())).then_some(id)
    };
    context
        .split("\n\n")
        .map(|block| {
            let label = block.lines().next().unwrap();
            let own = label
                .split(", id ")
                .nth(1)
                .and_then(hex)
                .unwrap_or_else(|| panic!("a block names its id: {label}"));
            let from = label
                .split(", from ")
                .nth(1)
                .map(|rest| rest.split([',', ')']).next().unwrap().to_string());
            let also = label
                .split(", also ")
                .skip(1)
                .map(|item| {
                    let id = hex(item).unwrap_or_else(|| panic!("also <id>: {item}"));
                    let rest = &item[8..];
                    let session = match rest.strip_prefix(" in ") {
                        Some(named) => named.split([',', ')']).next().unwrap().to_string(),
                        None => from.clone().unwrap_or_else(|| own_session.to_string()),
                    };
                    (session, id)
                })
                .collect();
            (own, also)
        })
        .collect()
}

/// The `also` lists of an exposure line, in the shape of [`printed_also`].
fn recorded_also(exposure: &serde_json::Value) -> Vec<(String, Vec<(String, String)>)> {
    exposure["shown"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| {
            let also = hit["also"]
                .as_array()
                .unwrap()
                .iter()
                .map(|a| {
                    (
                        a["session"].as_str().unwrap().to_string(),
                        short(a["node_id"].as_str().unwrap()),
                    )
                })
                .collect();
            (short(hit["node_id"].as_str().unwrap()), also)
        })
        .collect()
}

/// `also` holds exactly the ids the label printed: the first three members
/// skipped as redundant, and not the one behind `+1 more`. Read off the text
/// that was sent.
#[tokio::test]
async fn also_holds_exactly_the_ids_that_were_printed() {
    let config = crate::Config {
        recall_selection: crate::recall::redundancy::RecallSelection {
            skip_redundant: true,
            ..Default::default()
        },
        ..crate::Config::default()
    };
    let r = on(server_with_config("fb-also", config).await, "also");
    const TEXT: &str = "the pagination cursor is opaque to clients";
    for concept_type in ["observation", "entity"] {
        sent(
            &r.s,
            "lambo_derive",
            json!({
                "agent_id": "agent-a",
                "concepts": [{"content": TEXT, "concept_type": concept_type}],
            }),
        )
        .await;
    }
    // Three more with the same text, as an older store can hold them: the
    // wire makes two at most.
    {
        let mut g = r.s.mem.graph().write();
        let first = g
            .concepts()
            .find(|c| c.content == TEXT && c.concept_type == ConceptType::Observation)
            .cloned()
            .expect("the derived observation");
        let from = g
            .edges()
            .find(|e| e.target == first.id && e.edge_type == crate::types::EdgeType::Derives)
            .map(|e| e.source)
            .expect("its interaction");
        for _ in 0..3 {
            let mut copy = first.clone();
            copy.id = NodeId::new();
            g.insert_concept(copy, from).expect("a copy");
        }
    }
    r.s.mem.settle_daemon().await;
    derive_one(&r.s, "pagination pages hold fifty rows").await;
    let out = recall_of(
        &r.s,
        json!({"query": "pagination cursor clients", "top_k": 6}),
    )
    .await;
    let context = texts(&out)[0].clone();
    let skipped: Vec<String> = structured(&out)["hits"][0]["skipped_redundant"]
        .as_array()
        .expect("the kept hit skipped members")
        .iter()
        .map(|s| s["node_id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(skipped.len(), 4, "{out:?}");
    assert!(context.contains(", +1 more"), "{context}");

    let handle = recall_id(&out);
    let lines = r.events(1);
    let printed = printed_also(&context, "fb-also");
    assert_eq!(recorded_also(&lines[0]), printed);
    assert_eq!(
        printed[0].1,
        skipped[..3]
            .iter()
            .map(|id| ("fb-also".to_string(), short(id)))
            .collect::<Vec<_>>()
    );

    // The one behind `+1 more` was not shown.
    let hidden = answer(
        &r.s,
        "a pick behind the more",
        json!({"recall_id": handle, "pick": skipped[3], "effect": "misleading"}),
    )
    .await;
    assert_eq!(
        verdict(&hidden),
        json!({"status": "refused", "reason": "not_shown"})
    );
    // A printed one was, and the line records it beside the hit it stands
    // under.
    let kept = node_ids(&out)[0].clone();
    let picked = answer(
        &r.s,
        "a pick of a printed copy",
        json!({"recall_id": handle, "pick": short(&skipped[1]), "effect": "misleading"}),
    )
    .await;
    assert_eq!(verdict(&picked), json!({"status": "accepted"}));
    let lines = r.events(3);
    assert_eq!(lines[2]["pick"]["node_id"], json!(skipped[1]));
    assert_eq!(lines[2]["pick"]["hit"]["node_id"], json!(kept));
    r.s.mem.close().await.expect("close");
}

/// A first block cut down to its content head prints no label, so no
/// `also` id was shown; cut with its label kept, the id was.
#[tokio::test]
async fn a_truncated_block_lists_also_only_with_its_label() {
    let config = crate::Config {
        recall_selection: crate::recall::redundancy::RecallSelection {
            skip_redundant: true,
            ..Default::default()
        },
        ..crate::Config::default()
    };
    let r = on(server_with_config("fb-also-cut", config).await, "also-cut");
    let text = format!("pagination ledger {}", "entry detail ".repeat(250));
    for concept_type in ["observation", "entity"] {
        sent(
            &r.s,
            "lambo_derive",
            json!({
                "agent_id": "agent-a",
                "concepts": [{"content": text, "concept_type": concept_type}],
            }),
        )
        .await;
    }
    let ask = |max_tokens: usize| {
        recall_of(
            &r.s,
            json!({"query": "pagination ledger entry detail", "max_tokens": max_tokens}),
        )
    };
    let bare = ask(30).await;
    let labelled = ask(200).await;
    let skipped = structured(&bare)["hits"][0]["skipped_redundant"][0]["node_id"]
        .as_str()
        .expect("the kept hit skipped the other")
        .to_string();
    for out in [&bare, &labelled] {
        assert_eq!(
            structured(out)["hits"][0]["truncated_in_context"],
            json!(true)
        );
    }
    let also = format!(", also {}", short(&skipped));
    assert!(!texts(&bare)[0].contains("(score"), "{bare:?}");
    assert!(!texts(&bare)[0].contains(&also));
    assert!(texts(&labelled)[0].contains(&also), "{labelled:?}");

    let lines = r.events(2);
    assert_eq!(lines[0]["shown"][0]["how"], json!("truncated"));
    assert_eq!(lines[0]["shown"][0]["also"], json!([]));
    assert_eq!(
        lines[1]["shown"][0]["also"],
        json!([{"session": "fb-also-cut", "node_id": skipped}])
    );
    let pick =
        |handle: String| json!({"recall_id": handle, "pick": short(&skipped), "effect": "unsure"});
    let hidden = answer(&r.s, "a pick of an id not printed", pick(recall_id(&bare))).await;
    assert_eq!(
        verdict(&hidden),
        json!({"status": "refused", "reason": "not_shown"})
    );
    let printed = answer(&r.s, "a pick of a printed id", pick(recall_id(&labelled))).await;
    assert_eq!(verdict(&printed), json!({"status": "accepted"}));
    r.s.mem.close().await.expect("close");
}

/// A layered recall: a layer's hit keeps the layer as its session, in the
/// exposure and in the pick, and a merged copy is listed with its own.
#[tokio::test]
async fn layered_pick_keeps_its_session() {
    use super::layered::{layered, vector_general, GENERAL_RULING, PROJECT_FACT};
    const SHARED: &str = "worktree branches are deleted after the merge";
    let own = server("fb-layer-proj").await;
    let general = vector_general().await;
    for (s, content) in [(&own, PROJECT_FACT), (&own, SHARED), (&general, SHARED)] {
        derive_one(s, content).await;
    }
    super::layered::derive(&general, GENERAL_RULING).await;
    crate::test_util::seed_layer_match(general.memory(), SHARED, "worktree branches").await;
    let (stacked, _source) = layered(&own, &general);
    let r = on(stacked, "layered");

    let out = recall_of(&r.s, json!({"query": "worktree branches"})).await;
    let hits = structured(&out)["hits"].as_array().unwrap().clone();
    let of = |session: &str, content: &str| {
        hits.iter()
            .find(|h| h["session"] == json!(session) && h["content"] == json!(content))
            .map(|h| h["node_id"].as_str().unwrap().to_string())
    };
    let ruling = of("general", GENERAL_RULING).expect("the layer's own hit");
    let shared = of("fb-layer-proj", SHARED).expect("the nearer copy is the hit");
    assert_eq!(of("general", SHARED), None, "the layer's copy was merged");

    let context = texts(&out)[0].clone();
    let handle = recall_id(&out);
    let lines = r.events(1);
    let exposure = &lines[0];
    assert_eq!(exposure["session"], json!("fb-layer-proj"));
    let printed = printed_also(&context, "fb-layer-proj");
    assert_eq!(recorded_also(exposure), printed);
    let copy = printed
        .iter()
        .find(|(own, _)| *own == short(&shared))
        .map(|(_, also)| also.clone())
        .expect("the shared hit's block");
    assert_eq!(copy.len(), 1, "{context}");
    assert_eq!(
        copy[0].0, "general",
        "the copy names its session: {context}"
    );
    let sessions: Vec<&str> = exposure["shown"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["session"].as_str().unwrap())
        .collect();
    assert!(sessions.contains(&"general") && sessions.contains(&"fb-layer-proj"));

    let picked = answer(
        &r.s,
        "the general ruling changed the plan",
        json!({"recall_id": handle, "pick": short(&ruling), "effect": "changed_plan"}),
    )
    .await;
    assert_eq!(verdict(&picked), json!({"status": "accepted"}));
    let lines = r.events(2);
    let pick = &lines[1]["pick"];
    assert_eq!(pick["session"], json!("general"));
    assert_eq!(pick["node_id"], json!(ruling));
    assert_eq!(pick["hit"]["session"], json!("general"));
    assert_eq!(lines[1]["session"], json!("fb-layer-proj"));

    // A scoped recall of the layer is this session's recall of the layer's
    // hits.
    let out = recall_of(
        &r.s,
        json!({"query": "worktree branches", "scope": "general"}),
    )
    .await;
    recall_id(&out);
    let lines = r.events(3);
    assert_eq!(lines[2]["session"], json!("fb-layer-proj"));
    assert_eq!(lines[2]["scope"], json!("general"));
    assert!(lines[2]["shown"]
        .as_array()
        .unwrap()
        .iter()
        .all(|h| h["session"] == json!("general")));
    assert_ne!(lines[2]["policy"]["config"], json!(null));
    r.s.mem.close().await.expect("close");
    general.mem.close().await.expect("close");
}

/// A hit the budget cut, whose merged copy in a layer is reserved: the copy's
/// line was sent, so the agent was warned of that memory. The handle's block
/// lists the id of the hit itself, and that pick is accepted.
#[tokio::test]
async fn the_line_of_a_merged_copy_warns_of_the_hit() {
    use super::layered::{layered, vector_general};
    const SHARED: &str = "worktree branches are deleted after the merge";
    let own = server("fb-copy-proj").await;
    let general = vector_general().await;
    for (s, content) in [
        (
            &own,
            "worktree branches worktree branches worktree branches",
        ),
        (&own, SHARED),
        (&general, SHARED),
    ] {
        derive_one(s, content).await;
    }
    crate::test_util::seed_layer_match(general.memory(), SHARED, "worktree branches").await;
    let copy = {
        let graph = general.mem.graph().read();
        let copy = graph.concepts().find(|c| c.content == SHARED);
        copy.expect("the layer's copy").id.0.to_string()
    };
    let reserved = sent(
        &general,
        "lambo_reserve",
        json!({"agent_id": "agent-b", "node_id": copy, "ttl_seconds": 600}),
    )
    .await;
    assert_eq!(reserved.is_error, Some(false), "{reserved:?}");
    let (stacked, _source) = layered(&own, &general);
    let r = on(stacked, "copy");

    let whole = recall_of(&r.s, json!({"query": "worktree branches"})).await;
    let hits = structured(&whole)["hits"].as_array().unwrap().clone();
    assert_eq!(hits.len(), 2, "{whole:?}");
    assert!(hits.iter().all(|h| h["session"] == json!("fb-copy-proj")));
    assert_eq!(
        hits[1]["content"],
        json!(SHARED),
        "the shared one is second"
    );
    let shared = hits[1]["node_id"].as_str().unwrap();
    let first = texts(&whole)[0].split("\n\n").next().unwrap().to_string();

    let budget = crate::recall::format::default_token_count(&first);
    let out = recall_of(
        &r.s,
        json!({"query": "worktree branches", "max_tokens": budget}),
    )
    .await;
    let said = texts(&out);
    assert_eq!(said[0], first, "the shared hit is cut");
    assert!(said[1].contains("Reserved by agent-b"), "{said:?}");
    let handle = recall_id(&out);
    assert_eq!(
        said.last().unwrap(),
        &format!("recall_id: {handle} (warned, not shown: {})", short(shared))
    );
    let picked = answer(
        &r.s,
        "the reservation stopped an edit",
        json!({"recall_id": handle, "pick": short(shared), "effect": "avoided_error"}),
    )
    .await;
    assert_eq!(verdict(&picked), json!({"status": "accepted"}));
    r.s.mem.close().await.expect("close");
    general.mem.close().await.expect("close");
}

/// The policy hash of a handle covers its layers and their weights, and is
/// taken again when a handle that has already recalled gets other layers.
#[tokio::test]
async fn the_policy_hash_covers_the_layers() {
    use super::layered::{layered, vector_general, Fixed};
    use crate::mcp::server::layers::{LayerHandle, LayerSource, ServerLayers};
    let general = vector_general().await;
    let r = rig("policy").await;
    // First, so the hash of the handle without layers is already taken.
    recall_of(&r.s, json!({"query": "anything"})).await;
    let (stacked, _source) = layered(&r.s, &general);
    recall_of(&stacked, json!({"query": "anything"})).await;
    let (again, _source) = layered(&r.s, &general);
    recall_of(&again, json!({"query": "anything"})).await;
    let source: Arc<dyn LayerSource> = Arc::new(Fixed(parking_lot::Mutex::new(Some(Arc::clone(
        general.memory(),
    )))));
    let heavier = r.s.clone().with_layers(ServerLayers {
        handles: vec![LayerHandle::new(
            "general",
            crate::recall::layered::DEFAULT_LAYER_WEIGHT * 2.0,
            None,
            Arc::downgrade(&source),
        )],
        authority: None,
    });
    recall_of(&heavier, json!({"query": "anything"})).await;

    let lines = r.events(4);
    let [plain, layered, same, heavier] = [0, 1, 2, 3].map(|i| &lines[i]["policy"]["config"]);
    assert!(plain.is_string(), "{plain}");
    assert_ne!(plain, layered, "the layers are part of the policy");
    assert_eq!(layered, same, "the same layers are the same policy");
    assert_ne!(layered, heavier, "and so is a layer's weight");
    r.s.mem.close().await.expect("close");
    general.mem.close().await.expect("close");
}

// ---------------------------------------------------------------------------
// Handles
// ---------------------------------------------------------------------------

/// Recalls made at once each get their own handle and their own line, and
/// several pending handles are answered apart, in any order, each once.
#[tokio::test]
async fn concurrent_recalls_and_several_pending_handles() {
    let r = rig("pending").await;
    derive_one(&r.s, "the retry queue drains oldest first").await;
    let one = |i: usize| {
        let s = &r.s;
        async move {
            let out = recall_of(s, json!({"query": format!("retry queue {i}")})).await;
            (recall_id(&out), node_ids(&out))
        }
    };
    let issued = tokio::join!(
        one(0),
        one(1),
        one(2),
        one(3),
        one(4),
        one(5),
        one(6),
        one(7)
    );
    let issued = [
        issued.0, issued.1, issued.2, issued.3, issued.4, issued.5, issued.6, issued.7,
    ];
    let handles: BTreeSet<&str> = issued.iter().map(|(h, _)| h.as_str()).collect();
    assert_eq!(handles.len(), 8, "eight handles, all different");
    for handle in &handles {
        assert!(Handle::parse(handle).is_some(), "{handle}");
    }
    let lines = r.events(8);
    let exposed: BTreeSet<&str> = lines
        .iter()
        .map(|l| l["recall_id"].as_str().unwrap())
        .collect();
    assert_eq!(exposed, handles);

    for (i, (handle, ids)) in issued.iter().enumerate().rev() {
        let feedback =
            json!({"recall_id": handle, "pick": short(&ids[0]), "effect": "confirmed_plan"});
        let out = answer(&r.s, &format!("answer {i}"), feedback.clone()).await;
        assert_eq!(verdict(&out), json!({"status": "accepted"}), "{handle}");
        // The same again is a duplicate and writes nothing; another answer
        // is refused, and the first one stands.
        let again = answer(&r.s, &format!("answer {i} again"), feedback).await;
        assert_eq!(verdict(&again), json!({"status": "duplicate"}));
        let other = answer(
            &r.s,
            &format!("answer {i} changed"),
            json!({"recall_id": handle, "effect": "none"}),
        )
        .await;
        assert_eq!(
            verdict(&other),
            json!({"status": "refused", "reason": "already_answered"})
        );
    }
    let lines = r.events(8 + 16);
    assert_eq!(
        kinds(&lines).iter().filter(|k| **k == "feedback").count(),
        8
    );
    r.s.mem.close().await.expect("close");
}

/// A recall with no hits is issued a handle too, and takes `none`.
#[tokio::test]
async fn a_recall_with_no_hits_takes_none() {
    let r = rig("empty").await;
    let out = recall_of(&r.s, json!({"query": "nothing is stored yet"})).await;
    assert!(node_ids(&out).is_empty());
    let handle = recall_id(&out);
    let picked = answer(
        &r.s,
        "a pick of nothing",
        json!({"recall_id": handle, "pick": "ab12cd34", "effect": "unsure"}),
    )
    .await;
    assert_eq!(
        verdict(&picked),
        json!({"status": "refused", "reason": "not_shown"})
    );
    let none = answer(
        &r.s,
        "nothing helped",
        json!({"recall_id": handle, "effect": "none"}),
    )
    .await;
    assert_eq!(verdict(&none), json!({"status": "accepted"}));
    let lines = r.events(3);
    assert_eq!(lines[0]["shown"], json!([]));
    assert_eq!(lines[0]["returned"], json!(0));
    assert_eq!(lines[2]["pick"], json!(null));
    assert_eq!(lines[2]["effect"], json!("none"));
    r.s.mem.close().await.expect("close");
}

/// A client that sends neither field gets its answers as before, plus the
/// handle: one last text block and one structured key.
#[tokio::test]
async fn a_client_that_sends_nothing_is_served_as_before() {
    let plain = server("fb-old-client").await;
    derive_one(&plain, "the retry queue drains oldest first").await;
    let r = on(LamboServer::new(Arc::clone(plain.memory())), "old-client");
    let args = json!({"agent_id": "agent-a", "query": "retry queue"});
    sent(&plain, "lambo_stats", json!({"agent_id": "agent-a"})).await;
    let before = sent(&plain, "lambo_recall", args.clone()).await;
    let mut after = sent(&r.s, "lambo_recall", args).await;
    let handle = recall_id(&after);
    assert_eq!(
        after
            .content
            .pop()
            .and_then(|c| c.as_text().map(|t| t.text.clone())),
        Some(format!("recall_id: {handle}"))
    );
    after
        .structured_content
        .as_mut()
        .and_then(|v| v.as_object_mut())
        .unwrap()
        .remove("recall_id");
    assert_eq!(after, before);
    let wrote = derive_one(&r.s, "an old client's derive").await;
    assert!(structured(&wrote).get("feedback").is_none());
    r.s.mem.close().await.expect("close");
}

/// `intent` never reaches the recall: a known one is recorded, another value
/// is recorded as absent with a warning, and the hits are the same.
#[tokio::test]
async fn intent_is_recorded_and_changes_nothing() {
    let r = rig("intent").await;
    derive_one(&r.s, "the retry queue drains oldest first").await;
    let plain = recall_of(&r.s, json!({"query": "retry queue"})).await;
    let known = recall_of(
        &r.s,
        json!({"query": "retry queue", "intent": "verify_claim"}),
    )
    .await;
    let null = recall_of(&r.s, json!({"query": "retry queue", "intent": null})).await;
    let odd = recall_of(&r.s, json!({"query": "retry queue", "intent": "browsing"})).await;
    let number = recall_of(&r.s, json!({"query": "retry queue", "intent": 4})).await;
    for out in [&known, &null, &odd, &number] {
        assert_eq!(structured(out)["hits"], structured(&plain)["hits"]);
        assert_eq!(structured(out)["context"], structured(&plain)["context"]);
    }
    for out in [&plain, &known, &null] {
        assert_eq!(structured(out)["warnings"], json!([]));
    }
    for out in [&odd, &number] {
        let warnings = structured(out)["warnings"].as_array().unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(
            warnings[0].as_str().unwrap().starts_with(
                "recall: intent is not one of check_constraint, resume_work, find_precedent, \
                 verify_claim, other;"
            ),
            "{warnings:?}"
        );
    }
    let lines = r.events(5);
    let intents: Vec<&serde_json::Value> = lines.iter().map(|l| &l["intent"]).collect();
    assert_eq!(
        intents,
        [
            &json!(null),
            &json!("verify_claim"),
            &json!(null),
            &json!(null),
            &json!(null)
        ]
    );
    r.s.mem.close().await.expect("close");
}

/// Another caller's handle is answered exactly as one that never existed:
/// another agent id, another session of the same serve, or no such handle.
#[tokio::test]
async fn another_callers_handle_reads_as_one_never_issued() {
    let r = rig("foreign").await;
    let other = server("fb-foreign-b")
        .await
        .with_feedback(Arc::clone(&r.log));
    derive_one(&r.s, "the retry queue drains oldest first").await;
    let out = recall_of(&r.s, json!({"query": "retry queue"})).await;
    let handle = recall_id(&out);
    let pick = short(&node_ids(&out)[0]);
    let never = if handle == "r00000000" {
        "r00000001"
    } else {
        "r00000000"
    };

    let ask = |s: &LamboServer, agent: &str, id: &str| {
        let s = s.clone();
        let args = json!({
            "agent_id": agent,
            "action": "checked a handle",
            "feedback": {"recall_id": id, "pick": pick, "effect": "confirmed_plan"},
        });
        async move {
            let out = sent(&s, "lambo_record_action", args).await;
            assert_eq!(out.is_error, Some(false), "{out:?}");
            (verdict(&out), texts(&out).pop().unwrap())
        }
    };
    let unknown = ask(&r.s, "agent-b", never).await;
    assert_eq!(
        unknown.0,
        json!({"status": "refused", "reason": "unknown_recall"})
    );
    assert!(unknown
        .1
        .starts_with("feedback: refused (unknown_recall): "));
    assert_eq!(
        ask(&r.s, "agent-b", &handle).await,
        unknown,
        "another agent"
    );
    assert_eq!(
        ask(&other, "agent-a", &handle).await,
        unknown,
        "another session"
    );
    assert_eq!(ask(&other, "agent-a", never).await, unknown);
    assert_eq!(ask(&r.s, "agent-a", never).await, unknown);
    // The file tells them apart; the caller never can. And the owner's own
    // answer is still taken.
    let lines = r.events(6);
    let reasons: Vec<&str> = lines[1..]
        .iter()
        .map(|l| l["reason"].as_str().unwrap())
        .collect();
    assert_eq!(
        reasons,
        ["unknown", "foreign", "foreign", "unknown", "unknown"]
    );
    assert_eq!(
        ask(&r.s, "agent-a", &handle).await.0,
        json!({"status": "accepted"})
    );
    r.s.mem.close().await.expect("close");
    other.mem.close().await.expect("close");
}

/// A new table (a restart, another holder) knows no handle from before.
#[tokio::test]
async fn a_new_table_knows_no_old_handle() {
    let plain = server("fb-restart").await;
    let first = on(LamboServer::new(Arc::clone(plain.memory())), "restart-1");
    let handle = recall_id(&recall_of(&first.s, json!({"query": "anything"})).await);
    let second = on(LamboServer::new(Arc::clone(plain.memory())), "restart-2");
    let out = answer(
        &second.s,
        "late feedback",
        json!({"recall_id": handle, "effect": "none"}),
    )
    .await;
    assert_eq!(
        verdict(&out),
        json!({"status": "refused", "reason": "unknown_recall"})
    );
    assert!(has_concept(&second.s, "late feedback"));
    plain.mem.close().await.expect("close");
}

/// With the call ledger on too, its recall line carries the handle; without
/// feedback it carries none.
#[tokio::test]
async fn the_ledgers_recall_line_names_the_handle() {
    let dir = ledger_dir("380-recall-id");
    let ledgered = server_with_ledger("fb-ledger", &dir.join("calls.jsonl")).await;
    let ledger = Arc::clone(ledgered.ledger().expect("ledger"));
    sent(
        &ledgered,
        "lambo_recall",
        json!({"agent_id": "agent-a", "query": "anything"}),
    )
    .await;
    let r = on(ledgered, "ledger");
    let out = recall_of(&r.s, json!({"query": "anything", "intent": "other"})).await;
    let lines = read_ledger(&ledger, 2);
    assert!(lines[0].get("recall_id").is_none(), "{}", lines[0]);
    assert_eq!(lines[1]["recall_id"], json!(recall_id(&out)));
    assert!(lines[1].get("intent").is_none() && lines[1].get("feedback").is_none());
    ledger.shutdown();
    r.s.mem.close().await.expect("close");
}

// ---------------------------------------------------------------------------
// Nothing else moves
// ---------------------------------------------------------------------------

/// The same calls on two sessions built alike, one with `intent` and
/// `feedback` on its calls and one without: the same concepts, edges,
/// canonization states, access counts and recall results.
#[tokio::test]
async fn feedback_changes_nothing_else() {
    async fn run(with: bool) -> serde_json::Value {
        let r = rig(if with {
            "noninterference-with"
        } else {
            "noninterference-without"
        })
        .await;
        let s = &r.s;
        let add = |mut args: serde_json::Value,
                   intent: Option<&str>,
                   feedback: Option<serde_json::Value>| {
            if with {
                if let Some(intent) = intent {
                    args["intent"] = json!(intent);
                }
                if let Some(feedback) = feedback {
                    args["feedback"] = feedback;
                }
            }
            args
        };
        for content in [
            "the lease heartbeat renews every fifteen seconds",
            "a lease is lost after three missed heartbeat renewals",
            "the flush loop drains the tail before a lease release",
        ] {
            derive_one(s, content).await;
        }
        let mut recalls = Vec::new();
        let first = recall_of(
            s,
            add(
                json!({"query": "lease heartbeat"}),
                Some("check_constraint"),
                None,
            ),
        )
        .await;
        let ids = node_ids(&first);
        let handle = recall_id(&first);
        recalls.push(first);
        // Feedback on each of the three carriers: accepted, refused,
        // malformed, and for another recall.
        let second = recall_of(
            s,
            add(
                json!({"query": "flush loop lease release"}),
                Some("nonsense"),
                Some(
                    json!({"recall_id": handle, "pick": short(&ids[0]), "effect": "changed_plan"}),
                ),
            ),
        )
        .await;
        let second_handle = recall_id(&second);
        recalls.push(second);
        sent(
            s,
            "lambo_derive",
            add(
                json!({
                    "agent_id": "agent-a",
                    "concepts": [{
                        "content": "the renewal interval must stay under the lease TTL",
                        "concept_type": "constraint",
                        "depends_on": [short(&ids[0])],
                    }],
                }),
                None,
                Some(json!({"recall_id": handle, "pick": short(&ids[1]), "effect": "misleading"})),
            ),
        )
        .await;
        sent(
            s,
            "lambo_record_action",
            add(
                json!({
                    "agent_id": "agent-a",
                    "action": "shortened the heartbeat interval",
                    "modifies": ["src/lease.rs"],
                    "depends_on": [short(&ids[0])],
                }),
                None,
                Some(json!({"recall_id": second_handle, "effect": "none"})),
            ),
        )
        .await;
        sent(
            s,
            "lambo_derive",
            add(
                json!({
                    "agent_id": "agent-a",
                    "concepts": [{"content": "a lease release is logged", "concept_type": "observation"}],
                }),
                None,
                Some(json!(["not", "an", "object"])),
            ),
        )
        .await;
        recalls.push(
            recall_of(
                s,
                add(json!({"query": "lease heartbeat renewals"}), None, None),
            )
            .await,
        );
        if with {
            assert_eq!(r.log.events().counters().dropped(), 0);
            let kinds_seen: BTreeSet<String> = r
                .events(7)
                .iter()
                .map(|l| l["kind"].as_str().unwrap().to_string())
                .collect();
            assert_eq!(kinds_seen.len(), 3, "the run exercised every kind of line");
        }
        s.mem.close().await.expect("close");

        // What the session holds, by content: ids and times differ by run.
        let g = s.mem.graph().read();
        let name = |id: NodeId| match g.node(id) {
            Some(crate::types::Node::Concept(c)) => format!("concept: {}", c.content),
            Some(other) => format!("{:?}", std::mem::discriminant(other)),
            None => "missing".to_string(),
        };
        let mut concepts: Vec<serde_json::Value> = g
            .concepts()
            .map(|c| {
                json!({
                    "content": c.content,
                    "type": c.concept_type,
                    "status": c.canonization_status,
                    "access_count": c.access_count,
                    "accessed": c.last_accessed.is_some(),
                })
            })
            .collect();
        concepts.sort_by_key(|c| c["content"].as_str().unwrap().to_string());
        let mut edges: Vec<String> = g
            .edges()
            .map(|e| format!("{} -{:?}-> {}", name(e.source), e.edge_type, name(e.target)))
            .collect();
        edges.sort();
        let recalls: Vec<serde_json::Value> = recalls
            .iter()
            .map(|out| {
                let hits: Vec<serde_json::Value> = structured(out)["hits"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|h| {
                        json!({
                            "content": h["content"],
                            "type": h["concept_type"],
                            "canonical": h["is_canonical"],
                            "blast_radius": h["blast_radius"],
                        })
                    })
                    .collect();
                json!(hits)
            })
            .collect();
        json!({
            "concepts": concepts,
            "edges": edges,
            "recalls": recalls,
            "nodes": g.node_count(),
        })
    }
    let (with, without) = (run(true).await, run(false).await);
    assert!(with["concepts"].as_array().unwrap().len() >= 6, "{with}");
    assert!(
        with["concepts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["access_count"].as_i64().unwrap() > 0),
        "the recalls were counted: {with}"
    );
    assert_eq!(with, without);
}

// ---------------------------------------------------------------------------
// The event file
// ---------------------------------------------------------------------------

/// The event file, end to end: distinctive text in every place a caller or
/// a memory can put it, and none of it on disk. Every key of every line is
/// one the kind allows, every value is an id, an enumerated word, a count or
/// a text `safe` passed, and no number has a fraction (no score). What a
/// caller put in `feedback` and `intent` is not in the process log either, at
/// any level.
#[tokio::test]
async fn the_event_file_holds_no_text() {
    use super::layered::{layered, vector_general};
    const MARKS: [&str; 14] = [
        "QUERYMARK",
        "MEMORYMARK",
        "NAMEMARK",
        "WARNMARK",
        "AGENTMARK",
        "SCOPEMARK",
        "NOTEMARK",
        "PICKMARK",
        "RIDMARK",
        "EFFECTMARK",
        "RAWMARK",
        "INTENTMARK",
        "TAGMARK",
        "LAYERMARK",
    ];
    // This runtime runs on this thread, so the capture sees every call.
    let (logs, _guard) = crate::test_util::capture_logs(tracing::Level::TRACE);
    let own = server("fb-private").await;
    let general = vector_general().await;
    let (stacked, _source) = layered(&own, &general);
    let r = on(stacked, "private");
    let s = &r.s;
    // A memory with a name, another that a warning line will quote, and one
    // in the layer.
    sent(
        s,
        "lambo_derive",
        json!({
            "agent_id": "agent with AGENTMARK prose",
            "concepts": [
                {"content": "MEMORYMARK the lease heartbeat renews often", "concept_type": "logic",
                 "name": "namemark-heartbeat-rule"},
                {"content": "WARNMARK the lease heartbeat is slow", "concept_type": "logic"},
            ],
        }),
    )
    .await;
    derive_one(
        &general,
        "LAYERMARK lease heartbeat ruling for every project",
    )
    .await;
    crate::test_util::seed_layer_match(
        general.memory(),
        "LAYERMARK lease heartbeat ruling for every project",
        "lease heartbeat",
    )
    .await;
    let seen = recall_of(s, json!({"query": "lease heartbeat"})).await;
    let ids = node_ids(&seen);
    // A reservation under a prose agent id: its warning line quotes the id.
    sent(
        s,
        "lambo_reserve",
        json!({"agent_id": "WARNMARK holder", "node_id": ids[0], "ttl_seconds": 600}),
    )
    .await;

    let query = "[work project=lambo repo=https://TAGMARK:token@example.com/x \
                 ticket=TAGMARK@example.com objective=/Users/TAGMARK/notes] \
                 QUERYMARK what renews the lease heartbeat";
    let out = recall_of(
        s,
        json!({
            "agent_id": "agent with AGENTMARK prose",
            "query": query,
            "intent": "INTENTMARK browsing",
        }),
    )
    .await;
    assert!(
        texts(&out).join("\n").contains("WARNMARK holder"),
        "{out:?}"
    );
    assert!(
        texts(&out)[0].contains("namemark-heartbeat-rule"),
        "{out:?}"
    );
    let handle = recall_id(&out);
    // A scope that is refused, and one that is prose-free but recorded.
    let refused = wire(
        s,
        "lambo_recall",
        json!({"agent_id": "agent-a", "query": "lease", "scope": "SCOPEMARK prose scope"}),
    )
    .await
    .unwrap();
    assert_eq!(refused.is_error, Some(true));
    recall_of(s, json!({"query": "QUERYMARK lease", "scope": "general"})).await;

    let feedbacks = [
        json!("RAWMARK a sentence instead of an object"),
        json!({"recall_id": handle, "effect": "none", "note": "NOTEMARK it helped a lot"}),
        json!({"recall_id": "RIDMARK", "effect": "none"}),
        json!({"recall_id": handle, "effect": "EFFECTMARK"}),
        json!({"recall_id": handle, "effect": "unsure", "pick": "PICKMARK"}),
        json!({"recall_id": handle, "effect": "unsure", "pick": "PICKMARK", "RAWMARK": {"RAWMARK": 1}}),
        json!({"recall_id": handle, "effect": "changed_plan", "pick": short(&ids[0])}),
    ];
    for (i, feedback) in feedbacks.iter().enumerate() {
        let tool = ["lambo_derive", "lambo_record_action", "lambo_recall"][i % 3];
        let mut args = json!({
            "agent_id": "agent with AGENTMARK prose",
            "feedback": feedback,
        });
        match tool {
            "lambo_derive" => {
                args["concepts"] = json!([{"content": format!("MEMORYMARK note {i}"), "concept_type": "observation"}]);
            }
            "lambo_record_action" => args["action"] = json!(format!("MEMORYMARK act {i}")),
            _ => args["query"] = json!("QUERYMARK lease heartbeat"),
        }
        let out = sent(s, tool, args).await;
        assert_eq!(out.is_error, Some(false), "{out:?}");
    }
    // One more from a caller with no usable agent id.
    wire(
        s,
        "lambo_derive",
        json!({"agent_id": 7, "concepts": [], "feedback": {"recall_id": handle, "effect": "none"}}),
    )
    .await
    .expect_refusal("the router refuses the agent id");

    tracing::info!("the capture is on");
    let logged = logs.contents();
    assert!(logged.contains("the capture is on"));
    for mark in [
        "NOTEMARK",
        "PICKMARK",
        "RIDMARK",
        "EFFECTMARK",
        "RAWMARK",
        "INTENTMARK",
        handle.as_str(),
    ] {
        assert!(!logged.contains(mark), "{mark} reached the process log");
    }

    // 3 exposures at first, 2 more from the feedbacks carried by recalls,
    // and 8 feedback lines.
    let text = r.file(3 + 2 + 8);
    for mark in MARKS {
        assert!(
            !text.contains(mark),
            "{mark} reached the event file:\n{text}"
        );
        assert!(
            !text.to_lowercase().contains(&mark.to_lowercase()),
            "{mark} reached the event file in another case:\n{text}"
        );
    }
    for word in [
        "heartbeat",
        "lease",
        "renews",
        "example.com",
        "Users",
        "prose",
    ] {
        assert!(
            !text.contains(word),
            "{word} reached the event file:\n{text}"
        );
    }

    let hashed = |v: &str| v.len() == 23 && v.starts_with("sha256:");
    let plain = |v: &str| {
        (1..=128).contains(&v.len())
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.:/#-".contains(&b))
    };
    let safe_text = |v: &serde_json::Value| v.as_str().is_some_and(|v| hashed(v) || plain(v));
    let node = |v: &serde_json::Value| v.as_str().is_some_and(|v| v.parse::<uuid::Uuid>().is_ok());
    let handle_text =
        |v: &serde_json::Value| v.as_str().is_some_and(|v| Handle::parse(v).is_some());
    let one_of =
        |v: &serde_json::Value, words: &[&str]| v.as_str().is_some_and(|v| words.contains(&v));
    let hows = ["whole", "truncated", "warned"];
    let tools = ["lambo_recall", "lambo_derive", "lambo_record_action"];
    let effects: Vec<&str> = Effect::ALL.iter().map(|e| e.as_str()).collect();
    let intents: Vec<&str> = Intent::ALL.iter().map(|i| i.as_str()).collect();
    let keys = |v: &serde_json::Value| -> Vec<String> {
        let mut keys: Vec<String> = v.as_object().expect("an object").keys().cloned().collect();
        keys.sort();
        keys
    };
    let hit_ok = |hit: &serde_json::Value, with_also: bool| {
        let want: &[&str] = if with_also {
            &["also", "how", "node_id", "pos", "session"]
        } else {
            &["how", "node_id", "pos", "session"]
        };
        assert_eq!(keys(hit), want, "{hit}");
        assert!(hit["pos"].is_u64() && node(&hit["node_id"]) && safe_text(&hit["session"]));
        assert!(one_of(&hit["how"], &hows), "{hit}");
    };
    let id_ok = |id: &serde_json::Value| {
        assert!(node(&id["node_id"]) && safe_text(&id["session"]), "{id}");
    };
    let work_ok = |work: &serde_json::Value| {
        if work.is_null() {
            return;
        }
        assert_eq!(keys(work), ["objective", "project", "repo", "ticket"]);
        for (_, v) in work.as_object().unwrap() {
            assert!(v.is_null() || safe_text(v), "{work}");
        }
    };
    fn no_fraction(v: &serde_json::Value) {
        match v {
            serde_json::Value::Number(n) => assert!(n.is_u64(), "a number with a fraction: {n}"),
            serde_json::Value::Array(a) => a.iter().for_each(no_fraction),
            serde_json::Value::Object(o) => o.values().for_each(no_fraction),
            _ => {}
        }
    }
    let mut seen_kinds = BTreeSet::new();
    let mut hashed_agents = 0;
    for line in text.lines() {
        let line: serde_json::Value = serde_json::from_str(line).expect("a JSON line");
        no_fraction(&line);
        assert_eq!(line["v"], json!(1));
        assert!(crate::time::Timestamp::parse_strict(line["ts"].as_str().unwrap()).is_ok());
        assert!(
            line["agent_id"].is_null() || safe_text(&line["agent_id"]),
            "{line}"
        );
        hashed_agents += usize::from(line["agent_id"].as_str().is_some_and(hashed));
        assert!(safe_text(&line["session"]), "{line}");
        let kind = line["kind"].as_str().unwrap().to_string();
        match kind.as_str() {
            "exposure" => {
                assert_eq!(
                    keys(&line),
                    [
                        "agent_id",
                        "intent",
                        "kind",
                        "max_tokens",
                        "policy",
                        "recall_id",
                        "returned",
                        "scope",
                        "session",
                        "shown",
                        "top_k",
                        "ts",
                        "v",
                        "work",
                    ]
                );
                assert!(handle_text(&line["recall_id"]));
                assert!(line["intent"].is_null() || one_of(&line["intent"], &intents));
                assert!(line["scope"].is_null() || safe_text(&line["scope"]));
                work_ok(&line["work"]);
                assert_eq!(keys(&line["policy"]), ["config", "git_sha", "version"]);
                assert_eq!(line["policy"]["version"], json!(crate::ledger::VERSION));
                assert_eq!(line["policy"]["git_sha"], json!(crate::ledger::GIT_SHA));
                let config = line["policy"]["config"].as_str().unwrap();
                assert!(config.len() == 64 && config.bytes().all(|b| b.is_ascii_hexdigit()));
                for hit in line["shown"].as_array().unwrap() {
                    hit_ok(hit, true);
                    hit["also"].as_array().unwrap().iter().for_each(&id_ok);
                }
            }
            "feedback" => {
                assert_eq!(
                    keys(&line),
                    [
                        "agent_id",
                        "carried_by",
                        "effect",
                        "intent",
                        "kind",
                        "pick",
                        "recall_id",
                        "session",
                        "ts",
                        "v",
                        "work",
                    ]
                );
                assert!(handle_text(&line["recall_id"]) && one_of(&line["effect"], &effects));
                assert!(one_of(&line["carried_by"], &tools));
                assert!(line["intent"].is_null() || one_of(&line["intent"], &intents));
                work_ok(&line["work"]);
                if !line["pick"].is_null() {
                    assert_eq!(keys(&line["pick"]), ["hit", "node_id", "session"]);
                    id_ok(&line["pick"]);
                    hit_ok(&line["pick"]["hit"], false);
                }
            }
            "feedback_refused" => {
                let allowed = [
                    "agent_id",
                    "carried_by",
                    "effect",
                    "kind",
                    "reason",
                    "recall_id",
                    "session",
                    "ts",
                    "v",
                ];
                assert!(
                    keys(&line).iter().all(|k| allowed.contains(&k.as_str())),
                    "{line}"
                );
                assert!(one_of(
                    &line["reason"],
                    &[
                        "malformed",
                        "unknown",
                        "foreign",
                        "already_answered",
                        "expired",
                        "not_shown",
                        "ambiguous_pick",
                    ]
                ));
                assert!(one_of(&line["carried_by"], &tools));
                assert!(line.get("recall_id").is_none_or(handle_text));
                assert!(line.get("effect").is_none_or(|e| one_of(e, &effects)));
            }
            other => panic!("an unknown kind of line: {other}"),
        }
        seen_kinds.insert(kind);
    }
    assert_eq!(seen_kinds.len(), 3);
    assert!(
        hashed_agents >= 8,
        "the prose agent id was hashed on its lines"
    );
    // The tag's plain value passed; its three unsafe ones were hashed.
    let tagged: serde_json::Value = text
        .lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
        .find(|l| l["kind"] == json!("exposure") && !l["work"].is_null())
        .expect("the tagged recall");
    assert_eq!(tagged["work"]["project"], json!("lambo"));
    for key in ["repo", "ticket", "objective"] {
        assert!(hashed(tagged["work"][key].as_str().unwrap()), "{tagged}");
    }
    assert_eq!(tagged["intent"], json!(null));
    r.s.mem.close().await.expect("close");
    general.mem.close().await.expect("close");
}

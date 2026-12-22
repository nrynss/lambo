//! The published text of a timestamp at each place Lambo writes or reads one,
//! pinned across the move from `chrono` to `jiff` (#362).
//!
//! Every expected value is a row of
//! [`TEXT_PINS`](crate::test_util::timestamps::TEXT_PINS) or
//! [`READ_PINS`](crate::test_util::timestamps::READ_PINS): string literals and
//! whole seconds, with no timestamp type in them. The tests for functions this
//! module cannot reach sit beside those functions and read the same tables:
//! the SQLite codec (`store::sqlite`), `lambo_stats`' `gc` object and the tools
//! (`mcp::server::tests::timestamps`), the heartbeat's `refused_takeover` line
//! (`mcp::serve`), the ledger's `ts` (`ledger`), `session verify`'s summary
//! (`cli::session`), `stats --store` (`cli::stats`), the web feed
//! (`cli::serve_web`), inspect's `last demotion` line (`canon::explain`) and the
//! `session split` digests over a snapshot's JSON (`session::tests`).

use std::time::Duration;

use serde_json::{json, Value};

use crate::test_util::props;
use crate::test_util::timestamps::{
    epoch_parts, full_snapshot, instant, read_of, Read, BASE_SECS, READ_PINS, TEXT_PINS,
    YEAR_9999_END_SECS,
};
use crate::types::{AgentId, LamboError, Reservation};

fn reservation(secs: i64, nanos: u32) -> Reservation {
    Reservation {
        session_id: props::sid(),
        node_id: props::cid(900),
        agent_id: AgentId::from("agent-c"),
        expires_at: instant(secs, nanos),
    }
}

/// Deserializes one type from JSON and gives the instant at each of its
/// timestamp fields; `None` when serde refuses the JSON.
type ReadInstants = fn(Value) -> Option<Vec<(i64, u32)>>;

/// One serde type and the timestamp fields its JSON holds.
struct SerdeRow {
    name: &'static str,
    /// The JSON of a value whose every timestamp field is `(secs, nanos)`.
    write: fn(i64, u32) -> Value,
    /// Each timestamp field, as a JSON pointer.
    fields: &'static [&'static str],
    /// The instants in the order of `fields`. `None` for a type that is only
    /// serialized.
    read: Option<ReadInstants>,
}

fn json_of(value: impl serde::Serialize) -> Value {
    serde_json::to_value(value).unwrap()
}

/// Every type with a timestamp field that Lambo writes as JSON or reads from
/// it, except four whose tests sit where a value is at hand: the canon
/// reports' `at` (below), `ActiveSessionLease` and `SessionHealth`
/// (`cli::stats`) and the MCP parameters' `event_time`
/// (`mcp::server::tests::timestamps`).
///
/// The timestamp type may not write its own published spelling after the
/// switch, so each field may carry its own serde attribute, and a field missed
/// there fails its own pointer here.
fn serde_rows() -> Vec<SerdeRow> {
    use crate::embed::canary::{Fingerprint, PairQuantiles, PairsRetry};
    use crate::types::{Concept, Edge, GraphSnapshot, Mutation};
    fn of_concept(c: &Concept) -> [(i64, u32); 3] {
        [
            epoch_parts(c.created_at),
            epoch_parts(c.last_accessed.unwrap()),
            epoch_parts(c.last_demotion_time.unwrap()),
        ]
    }
    fn of_edge(e: &Edge) -> [(i64, u32); 3] {
        [
            epoch_parts(e.created_at),
            epoch_parts(e.last_reinforced),
            epoch_parts(e.event_time.unwrap()),
        ]
    }
    vec![
        SerdeRow {
            name: "GraphSnapshot",
            write: |secs, nanos| json_of(full_snapshot(instant(secs, nanos))),
            fields: &[
                "/created_at",
                "/closed_at",
                "/interactions/0/created_at",
                "/interactions/0/event_time",
                "/concepts/0/created_at",
                "/concepts/0/last_accessed",
                "/concepts/0/last_demotion_time",
                "/edges/0/created_at",
                "/edges/0/last_reinforced",
                "/edges/0/event_time",
                "/reservations/0/expires_at",
                "/canonization_events/0/last_demotion_time",
                "/canonization_events/0/occurred_at",
                "/write_intents/0/created_at",
                "/write_intents/0/outcome/consumed_at",
                "/gc_mark/last_gc_at",
                "/retired_aliases/0/retired_at",
                "/retired_aliases/0/concept/created_at",
                "/retired_aliases/0/concept/last_accessed",
                "/retired_aliases/0/concept/last_demotion_time",
                "/retired_aliases/0/edges/0/created_at",
                "/retired_aliases/0/edges/0/last_reinforced",
                "/retired_aliases/0/edges/0/event_time",
            ],
            read: Some(|v| {
                let s: GraphSnapshot = serde_json::from_value(v).ok()?;
                let (i, event) = (&s.interactions[0], &s.canonization_events[0]);
                let (intent, retired) = (&s.write_intents[0], &s.retired_aliases[0]);
                let mut at = vec![
                    epoch_parts(s.created_at.unwrap()),
                    epoch_parts(s.closed_at.unwrap()),
                    epoch_parts(i.created_at),
                    epoch_parts(i.event_time.unwrap()),
                ];
                at.extend(of_concept(&s.concepts[0]));
                at.extend(of_edge(&s.edges[0]));
                at.extend([
                    epoch_parts(s.reservations[0].expires_at),
                    epoch_parts(event.last_demotion_time.unwrap()),
                    epoch_parts(event.occurred_at),
                    epoch_parts(intent.created_at),
                    epoch_parts(intent.outcome.as_ref().unwrap().consumed_at),
                    epoch_parts(s.gc_mark.last_gc_at.unwrap()),
                    epoch_parts(retired.retired_at),
                ]);
                at.extend(of_concept(&retired.concept));
                at.extend(of_edge(&retired.edges[0]));
                Some(at)
            }),
        },
        SerdeRow {
            name: "Mutation::RecordAccess",
            write: |secs, nanos| {
                json_of(Mutation::RecordAccess {
                    session_id: props::sid(),
                    id: props::cid(901),
                    access_count: 1,
                    last_accessed: instant(secs, nanos),
                })
            },
            fields: &["/last_accessed"],
            read: Some(|v| match serde_json::from_value(v).ok()? {
                Mutation::RecordAccess { last_accessed, .. } => {
                    Some(vec![epoch_parts(last_accessed)])
                }
                other => panic!("read back as {other:?}"),
            }),
        },
        // What `store_meta` keeps as JSON text for one embedding contract.
        SerdeRow {
            name: "Fingerprint",
            write: |secs, nanos| {
                json_of(Fingerprint {
                    version: 1,
                    kind: "fixture".into(),
                    model: None,
                    dim: 2,
                    pinned_at: instant(secs, nanos),
                    vectors: Vec::new(),
                    random_pair: PairQuantiles {
                        pairs: 1,
                        p50: 0.0,
                        p90: 0.0,
                        p99: 0.0,
                        max: 0.0,
                    },
                    merge_threshold: None,
                    verified_at: Some(instant(secs, nanos)),
                    related_pairs_retry: Some(PairsRetry {
                        source_sha256: "00".into(),
                        failures: 1,
                        next_attempt_at: instant(secs, nanos),
                        last_error: "down".into(),
                    }),
                })
            },
            fields: &[
                "/pinned_at",
                "/verified_at",
                "/related_pairs_retry/next_attempt_at",
            ],
            read: Some(|v| {
                let f: Fingerprint = serde_json::from_value(v).ok()?;
                Some(vec![
                    epoch_parts(f.pinned_at),
                    epoch_parts(f.verified_at.unwrap()),
                    epoch_parts(f.related_pairs_retry.unwrap().next_attempt_at),
                ])
            }),
        },
        SerdeRow {
            name: "GateProgress",
            write: |secs, nanos| {
                json_of(crate::canon::GateProgress {
                    policy: crate::canon::PromotionPolicy::Solo,
                    gates: None,
                    in_cooldown: true,
                    cooldown_until: Some(instant(secs, nanos)),
                })
            },
            fields: &["/cooldown_until"],
            read: None,
        },
        SerdeRow {
            name: "VerifyParams",
            write: |secs, nanos| {
                json_of(crate::session::VerifyParams {
                    top_k: 1,
                    max_tokens: 1,
                    traversal_depth: 1,
                    at: instant(secs, nanos),
                })
            },
            fields: &["/at"],
            read: Some(|v| {
                let p: crate::session::VerifyParams = serde_json::from_value(v).ok()?;
                Some(vec![epoch_parts(p.at)])
            }),
        },
        #[cfg(feature = "recall-elastic")]
        SerdeRow {
            name: "IndexDoc",
            write: |secs, nanos| {
                json_of(crate::store::tiered::index::IndexDoc {
                    session_id: "s".into(),
                    node_id: "n".into(),
                    canonical_key: "k".into(),
                    content: "c".into(),
                    concept_type: "Logic".into(),
                    created_at: instant(secs, nanos),
                    embedding: Vec::new(),
                    v: 1,
                })
            },
            fields: &["/created_at"],
            read: Some(|v| {
                let d: crate::store::tiered::index::IndexDoc = serde_json::from_value(v).ok()?;
                Some(vec![epoch_parts(d.created_at)])
            }),
        },
    ]
}

/// How many strings in `v`, at any depth, are exactly `text`.
fn strings_equal_to(v: &Value, text: &str) -> usize {
    match v {
        Value::String(s) => usize::from(s == text),
        Value::Array(items) => items.iter().map(|i| strings_equal_to(i, text)).sum(),
        Value::Object(map) => map.values().map(|i| strings_equal_to(i, text)).sum(),
        _ => 0,
    }
}

/// Serde JSON writes `Z` and a fraction of 0, 3, 6 or 9 digits, on every
/// timestamp field of every type, and the fields listed are all there are.
#[test]
fn every_serde_timestamp_field_writes_z_and_a_padded_fraction() {
    for row in serde_rows() {
        for pin in TEXT_PINS {
            let v = (row.write)(pin.secs, pin.nanos);
            for field in row.fields {
                assert_eq!(
                    v.pointer(field),
                    Some(&json!(pin.auto_z)),
                    "{} {field}",
                    row.name
                );
            }
            assert_eq!(
                strings_equal_to(&v, pin.auto_z),
                row.fields.len(),
                "{} has a timestamp field this table does not list: {v}",
                row.name
            );
        }
    }
    // As a string, the way a store's JSON column and a snapshot file hold it.
    let pin = TEXT_PINS[1];
    assert!(serde_json::to_string(&reservation(pin.secs, pin.nanos))
        .unwrap()
        .contains("\"expires_at\":\"2026-12-22T10:00:00.500Z\""),);
}

/// Every published spelling reads back as the instant it was written from, cut
/// where the spelling cuts it, and every field accepts and refuses what the
/// lenient reader of stored text does. An instant past the timestamp range is
/// kept in an `event_time` and read as the end of the range in every other
/// field, so stored JSON written before #362 still loads. The other fields of
/// the value are left as they were.
#[test]
fn every_serde_timestamp_field_reads_like_the_lenient_reader() {
    // Each text, and what an `event_time` and any other field make of it.
    let mut inputs: Vec<(&str, Read, Read)> = READ_PINS
        .iter()
        .map(|p| (p.input, p.event_lenient(), p.stored_lenient()))
        .collect();
    // Each range row is in the table, so both answers are exercised on every
    // field of their kind.
    for pin in crate::test_util::timestamps::STORED_PINS {
        assert!(
            inputs.contains(&(pin.input, pin.event, pin.clamped)),
            "{pin:?}"
        );
    }
    for pin in TEXT_PINS {
        let millis = pin.nanos / 1_000_000 * 1_000_000;
        inputs.extend(
            [
                (pin.offset, pin.nanos),
                (pin.auto_z, pin.nanos),
                (pin.secs_z, 0),
                (pin.millis_z, millis),
                (pin.display, pin.nanos),
            ]
            .map(|(text, nanos)| {
                let at = Read::At(pin.secs, nanos);
                (text, at, at)
            }),
        );
    }
    for row in serde_rows() {
        let Some(read) = row.read else { continue };
        let base = (row.write)(BASE_SECS, 0);
        for (n, field) in row.fields.iter().enumerate() {
            let with = |value: Value| {
                let mut v = base.clone();
                *v.pointer_mut(field).unwrap() = value;
                read(v)
            };
            for (input, event, stamp) in &inputs {
                let want = if field.ends_with("/event_time") {
                    event
                } else {
                    stamp
                };
                let got = with(json!(input));
                let mut all = vec![(BASE_SECS, 0); row.fields.len()];
                let want = match *want {
                    Read::At(secs, nanos) => {
                        all[n] = (secs, nanos);
                        Some(all)
                    }
                    Read::Refused => None,
                };
                assert_eq!(got, want, "{} {field} {input:?}", row.name);
            }
            // A timestamp is text: a number of seconds is refused.
            assert_eq!(with(json!(BASE_SECS)), None, "{} {field}", row.name);
        }
    }
    // A null in a required field is not read as any instant.
    let mut v = json_of(full_snapshot(instant(0, 0)));
    v["interactions"][0]["created_at"] = Value::Null;
    assert!(serde_json::from_value::<crate::types::GraphSnapshot>(v).is_err());
}

/// `canon --at` and `session verify --at`: the strict reader, after trimming
/// the argument.
#[test]
fn the_at_argument_accepts_and_refuses_like_the_strict_reader_after_trimming() {
    for pin in READ_PINS {
        // Outer whitespace is trimmed away, which leaves a plain form here.
        let want = if pin.input.trim() == pin.input {
            pin.strict
        } else {
            pin.lenient
        };
        let got = crate::cli::canon::parse_at(pin.input);
        if let Err(e) = &got {
            assert_eq!(e.exit_code(), 2, "{:?}", pin.input);
        }
        assert_eq!(read_of(got), want, "--at {:?}", pin.input);
    }
    for pin in TEXT_PINS {
        let read = |text: &str| read_of(crate::cli::canon::parse_at(text));
        assert_eq!(read(pin.offset), Read::At(pin.secs, pin.nanos));
        assert_eq!(read(pin.auto_z), Read::At(pin.secs, pin.nanos));
        assert_eq!(
            read(&format!("  {}\n", pin.auto_z)),
            Read::At(pin.secs, pin.nanos)
        );
        assert_eq!(read(pin.display), Read::Refused);
    }
}

/// Recall's warning lines cut the fraction and write `Z`.
#[test]
fn recall_warning_lines_write_whole_seconds_and_z() {
    use crate::recall::format::{contradiction_warning, reservation_warning, superseded_warning};
    for pin in TEXT_PINS {
        let by = props::cid(7);
        let id = crate::recall::format::short_id(by);
        assert_eq!(
            contradiction_warning(by, &AgentId::from("agent-b"), pin.at(), None),
            format!("⚠ Contradicted at {} by agent-b (id {id})", pin.secs_z)
        );
        assert_eq!(
            superseded_warning(by, pin.at(), None),
            format!("⤓ Superseded at {} (id {id})", pin.secs_z)
        );
        assert_eq!(
            reservation_warning(&reservation(pin.secs, pin.nanos)),
            format!("Reserved by agent-c until {}", pin.secs_z)
        );
    }
}

/// The soft-lock refusal names the expiry in the display form.
#[test]
fn the_soft_lock_refusal_names_the_expiry_in_the_display_form() {
    for pin in TEXT_PINS {
        let mut g = props::graph_of([]);
        let node = props::origin();
        // Reserved 60 s before the pinned instant, for 60 s.
        let held = crate::graph::reserve::reserve(
            &mut g,
            node,
            &AgentId::from("alice"),
            Duration::from_secs(60),
            instant(pin.secs - 60, pin.nanos),
        )
        .unwrap();
        assert_eq!(epoch_parts(held.expires_at), (pin.secs, pin.nanos));
        let err = crate::graph::reserve::reserve(
            &mut g,
            node,
            &AgentId::from("bob"),
            Duration::from_secs(60),
            instant(pin.secs - 30, 0),
        )
        .unwrap_err();
        match err {
            LamboError::SoftLock(msg) => assert_eq!(
                msg,
                format!(
                    "node {node} already reserved by alice until {}",
                    pin.display
                )
            ),
            other => panic!("expected SoftLock, got {other:?}"),
        }
    }
}

/// The erasure tombstone expires at the last second of year 9999. No
/// timestamp holds that instant (#362), so it is `LeaseExpiry::Never`: every
/// spelling of it is the text it always was, a store reads that text back as
/// `Never`, and as input the same text is refused.
#[test]
fn the_tombstone_expiry_is_the_last_second_of_year_9999_in_every_spelling() {
    use crate::store::lease::LeaseExpiry;
    let at = crate::store::erase::tombstone_expires_at();
    assert_eq!(at, LeaseExpiry::Never);
    assert_eq!(
        crate::store::lease_expiry::NEVER_EPOCH_SECS,
        YEAR_9999_END_SECS
    );
    assert_eq!(json_of(at), json!("9999-12-31T23:59:59Z"));
    assert_eq!(at.to_z_text(), "9999-12-31T23:59:59Z");
    assert_eq!(at.to_millis_z_text(), "9999-12-31T23:59:59.000Z");
    assert_eq!(at.to_offset_text(), "9999-12-31T23:59:59+00:00");
    assert_eq!(at.to_string(), "9999-12-31 23:59:59 UTC");
    for text in ["9999-12-31T23:59:59.000Z", "9999-12-31T23:59:59Z"] {
        assert_eq!(LeaseExpiry::read_stored(text), Ok(LeaseExpiry::Never));
    }
    // It never lapses, at any clock reading a timestamp holds.
    for now in [instant(BASE_SECS, 0), crate::time::Timestamp::MAX] {
        assert!(at.is_after(now));
    }
    // As `--at` the text is past the range, and the refusal names the limit.
    let err = crate::cli::canon::parse_at("9999-12-31T23:59:59.000Z").unwrap_err();
    assert_eq!(err.exit_code(), 2);
    assert!(
        err.to_string()
            .contains("after the latest supported instant, 9999-12-30T22:00:00.999999999Z"),
        "{err}"
    );
}

/// The CLI's readers over a planted session: `saints` and the missing-vector
/// listing write an offset, `stats --store` writes what serde writes, and
/// `inspect` of a retired alias writes the display form.
#[cfg(feature = "fixtures")]
#[tokio::test]
async fn the_cli_readers_write_a_planted_timestamp_as_pinned() {
    use crate::test_util::timestamps::planted;
    for (n, pin) in TEXT_PINS.iter().enumerate() {
        let session = format!("cli-ts-pin-{n}");
        let p = planted(&session, pin.at());
        let store = crate::MemoryStore::new();
        store.seed(p.snapshot).unwrap();

        let saints = crate::cli::saints::run(&store, &session).await.unwrap();
        assert!(
            saints.contains(&format!("  since {}\n", pin.offset)),
            "{saints}"
        );

        let stats = crate::cli::stats::run_with_missing_vectors(&store, &session, true)
            .await
            .unwrap();
        assert!(
            stats.ends_with(&format!("{} kind=text created_at={}", p.saint, pin.offset)),
            "{stats}"
        );

        let health = crate::cli::stats::run_store(&store, false).await.unwrap();
        assert!(
            health.ends_with(&format!("\n  last_write: {}", pin.auto_z)),
            "{health}"
        );
        let health: Value =
            serde_json::from_str(&crate::cli::stats::run_store(&store, true).await.unwrap())
                .unwrap();
        assert_eq!(health["sessions"][0]["last_write_at"], json!(pin.auto_z));

        let inspect = crate::cli::inspect::run(&store, &session, &p.alias.0.to_string(), 1)
            .await
            .unwrap();
        assert!(
            inspect.contains(&format!("\nretired at: {}\narchived", pin.display)),
            "{inspect}"
        );
    }
}

/// The canon reports: `at=` with an offset as text, and what serde writes as
/// JSON. The dry run itself is the fair-test fixture's; only its clock field
/// is replaced, since the renderers read nothing else of it.
#[cfg(feature = "store-memory")]
#[tokio::test]
async fn the_canon_reports_write_their_clock_as_pinned() {
    use crate::canon::alias_preview::{alias_preview, render_alias_preview, PairInput};
    use crate::canon::dry_run::{dry_run_all, render_report, DryRunParams};
    use crate::canon::PromotionPolicy;
    use crate::test_util::fair_test as fair;
    let mut params = DryRunParams::new(PromotionPolicy::Swarm, fair::now());
    params.min_quiet_cycles = 5;
    params.max_cycles = 500;
    let policies = [PromotionPolicy::Swarm];
    let mut report = dry_run_all(fair::snapshot(true), &policies, &params)
        .await
        .unwrap();
    let mut preview = alias_preview(fair::snapshot(true), &PairInput::Detect, &policies, &params)
        .await
        .unwrap();
    for pin in TEXT_PINS {
        report.at = pin.at();
        preview.at = pin.at();
        let at = format!(" at={} concepts=", pin.offset);
        assert!(render_report(&report).contains(&at), "{pin:?}");
        assert!(
            render_alias_preview(&preview, false).contains(&at),
            "{pin:?}"
        );
        assert_eq!(json_of(&report)["at"], json!(pin.auto_z));
        assert_eq!(json_of(&preview)["at"], json!(pin.auto_z));
    }
    // Both reports are read back from JSON too, like every serde field.
    let (report_json, preview_json) = (json_of(&report), json_of(&preview));
    for pin in READ_PINS {
        let mut v = report_json.clone();
        v["at"] = json!(pin.input);
        let read = serde_json::from_value::<crate::canon::dry_run::DryRunReport>(v);
        assert_eq!(
            read_of(read.map(|r| r.at)),
            pin.stored_lenient(),
            "{:?}",
            pin.input
        );
        let mut v = preview_json.clone();
        v["at"] = json!(pin.input);
        let read = serde_json::from_value::<crate::canon::alias_preview::AliasPreviewReport>(v);
        assert_eq!(
            read_of(read.map(|r| r.at)),
            pin.stored_lenient(),
            "{:?}",
            pin.input
        );
    }
    // A clock before the data is named in the refusal, with an offset. The
    // row before 1970 is before any fixture.
    let early = TEXT_PINS[6];
    params.now = early.at();
    let report = dry_run_all(fair::snapshot(true), &policies, &params)
        .await
        .unwrap();
    let clock = report
        .invariants
        .iter()
        .find(|i| i.name == "clock_after_the_data")
        .unwrap();
    assert!(
        clock
            .detail
            .starts_with(&format!("--at {} is earlier than the data: ", early.offset)),
        "{}",
        clock.detail
    );
}

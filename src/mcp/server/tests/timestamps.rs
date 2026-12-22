//! Timestamp text in MCP responses and requests (#362): `lambo_stats`' `gc`
//! object, `lambo_saints`, `lambo_inspect` of a retired alias,
//! `lambo_reserve`, and the `event_time` argument. Expected values are rows of
//! `crate::test_util::timestamps`, which name no timestamp type.

use super::params::{DeriveImageParams, DeriveParams, RecordActionParams};
use super::*;
use crate::memory::GcStats;
use crate::test_util::timestamps::{is_offset_spelling, read_of, Read, READ_PINS, TEXT_PINS};

/// `gc.last_gc_at`, as text and as JSON: `+00:00` and a padded fraction.
#[test]
fn stats_writes_last_gc_at_with_an_offset_and_a_padded_fraction() {
    for pin in TEXT_PINS {
        let g = GcStats {
            last_gc_at: Some(pin.at()),
            last_gc_epoch: 4,
            last_sweep: None,
        };
        assert_eq!(
            gc_summary_line(&g),
            format!(
                "gc: last_gc_at={} last_gc_epoch=4 last_sweep=none (this process)",
                pin.offset
            )
        );
        assert_eq!(gc_stats_json(&g)["last_gc_at"], json!(pin.offset));
    }
    let never = GcStats {
        last_gc_at: None,
        last_gc_epoch: 0,
        last_sweep: None,
    };
    assert!(gc_summary_line(&never).starts_with("gc: last_gc_at=never "));
    assert!(gc_stats_json(&never)["last_gc_at"].is_null());
}

/// A planted session, served: `lambo_saints` writes `created_at` with an
/// offset in both halves, and `lambo_inspect` of a retired alias writes
/// `retired at` in the display form and `retired_at` as serde does.
#[cfg(feature = "fixtures")]
#[tokio::test]
async fn saints_and_a_retired_alias_write_their_timestamps_as_pinned() {
    use crate::test_util::timestamps::planted;
    for (n, pin) in TEXT_PINS.iter().enumerate() {
        let session = format!("mcp-ts-pin-{n}");
        let p = planted(&session, pin.at());
        let store = MemoryStore::new();
        store.seed(p.snapshot).unwrap();
        let s = server_with_parts(
            &session,
            Arc::new(store),
            Arc::new(FixtureEmbedder::new()),
            fixture_contract(),
            Config::default(),
        )
        .await;

        let saints = call(&s, "lambo_saints", json!({"agent_id": "agent-a"})).await;
        assert_eq!(saints.is_error, Some(false), "{saints:?}");
        let text = text_of(&saints);
        assert!(
            text.contains(&format!("  since {}\n", pin.offset)),
            "{text}"
        );
        let payload = saints.structured_content.expect("payload");
        assert_eq!(
            payload["saints"][0]["created_at"],
            json!(pin.offset),
            "{payload}"
        );

        let inspect = call(
            &s,
            "lambo_inspect",
            json!({"agent_id": "agent-a", "focus": p.alias.0.to_string()}),
        )
        .await;
        assert_eq!(inspect.is_error, Some(false), "{inspect:?}");
        let text = text_of(&inspect);
        assert!(
            text.contains(&format!("\nretired at: {}\narchived", pin.display)),
            "{text}"
        );
        let payload = inspect.structured_content.expect("payload");
        assert_eq!(
            payload["retired_alias"]["retired_at"],
            json!(pin.auto_z),
            "{payload}"
        );
    }
}

/// `lambo_reserve` stamps the expiry itself, so only its spelling is pinned:
/// an offset, and a fraction of 0, 3, 6 or 9 digits.
#[tokio::test]
async fn reserve_writes_the_expiry_with_an_offset_in_both_halves() {
    let s = server("mcp-ts-reserve").await;
    let node = derive_created(
        &s,
        "agent-a",
        json!([{"content": "auth middleware", "concept_type": "entity"}]),
    )
    .await
    .remove(0);
    let out = call(
        &s,
        "lambo_reserve",
        json!({"agent_id": "agent-a", "node_id": node}),
    )
    .await;
    assert_eq!(out.is_error, Some(false), "{out:?}");
    let payload = out.structured_content.clone().expect("payload");
    let expires = payload["expires_at"].as_str().expect("expires_at");
    assert!(is_offset_spelling(expires), "{expires}");
    assert!(
        text_of(&out).contains(&format!("reserved {node} until {expires} for agent")),
        "{}",
        text_of(&out)
    );
}

/// `event_time` on the three write tools reads like every serde timestamp
/// field.
#[test]
fn event_time_accepts_and_refuses_like_the_lenient_reader() {
    for pin in READ_PINS {
        let derive = serde_json::from_value::<DeriveParams>(json!({
            "agent_id": "a", "concepts": [], "event_time": pin.input
        }))
        .map(|p| p.event_time.expect("given").0);
        assert_eq!(read_of(derive), pin.lenient, "lambo_derive {:?}", pin.input);
        let action = serde_json::from_value::<RecordActionParams>(json!({
            "agent_id": "a", "action": "merged", "event_time": pin.input
        }))
        .map(|p| p.event_time.expect("given").0);
        assert_eq!(
            read_of(action),
            pin.lenient,
            "lambo_record_action {:?}",
            pin.input
        );
        let image = serde_json::from_value::<DeriveImageParams>(json!({
            "agent_id": "a", "caption": "c", "concept_type": "entity",
            "event_time": pin.input
        }))
        .map(|p| p.event_time.expect("given").0);
        assert_eq!(
            read_of(image),
            pin.lenient,
            "lambo_derive_image {:?}",
            pin.input
        );
    }
    // #362: a date outside the timestamp range is refused, and the refusal
    // names the limit it is past.
    for (text, limit) in [
        (
            "9999-12-31T23:59:59Z",
            "after the latest supported instant, 9999-12-30T22:00:00.999999999Z",
        ),
        (
            "+010000-01-01T00:00:00Z",
            "after the latest supported instant, 9999-12-30T22:00:00.999999999Z",
        ),
        (
            "-9999-01-01T00:00:00Z",
            "before the earliest supported instant, -009999-01-02T01:59:59Z",
        ),
    ] {
        let err = serde_json::from_value::<DeriveParams>(json!({
            "agent_id": "a", "concepts": [], "event_time": text
        }))
        .unwrap_err()
        .to_string();
        assert!(err.contains(limit), "{text}: {err}");
        let err = serde_json::from_value::<RecordActionParams>(json!({
            "agent_id": "a", "action": "merged", "event_time": text
        }))
        .unwrap_err()
        .to_string();
        assert!(err.contains(limit), "{text}: {err}");
    }
    for pin in TEXT_PINS {
        for text in [pin.offset, pin.auto_z] {
            let p: DeriveParams = serde_json::from_value(json!({
                "agent_id": "a", "concepts": [], "event_time": text
            }))
            .unwrap();
            assert_eq!(
                read_of(p.event_time.map(|t| t.0).ok_or(())),
                Read::At(pin.secs, pin.nanos)
            );
        }
    }
    // Absent and null both mean a live fact; a number is refused.
    for args in [
        json!({"agent_id": "a", "concepts": []}),
        json!({"agent_id": "a", "concepts": [], "event_time": null}),
    ] {
        let p: DeriveParams = serde_json::from_value(args).unwrap();
        assert!(p.event_time.is_none());
    }
    assert!(serde_json::from_value::<DeriveParams>(json!({
        "agent_id": "a", "concepts": [], "event_time": 1_797_933_600
    }))
    .is_err());
}

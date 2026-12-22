//! Value codecs for the SQLite adapter: the fixed-width timestamp text form,
//! node ids, serde-spelled enums, the session embedding-contract columns and the
//! backend error wrapper. Pure functions shared by every SQLite submodule; no
//! statement runs here.
//!
//! The timestamp form is the round-trip contract described in the adapter's
//! module doc ("Dialect notes"): `YYYY-MM-DDTHH:MM:SS.SSSZ`, so RFC 3339
//! ordering equals lexicographic ordering in SQL, and [`about_time_order`] for
//! the signed years of an `event_time`.

use crate::store::lease_expiry::LeaseExpiry;
use crate::time::{EventTime, Grammar, SignedDuration, Timestamp};
use std::time::Duration;

use crate::types::{EmbeddingContract, NodeId, StoreError};

pub(super) fn db_err(context: &str, e: sqlx::Error) -> StoreError {
    StoreError::Backend(format!("{context}: {e}"))
}

/// Rebuild the session's [`EmbeddingContract`] from the three nullable columns.
///
/// Shared by `load_session` and the checked candidate read so both classify a corrupt
/// row identically (STORE-7 parity with Cockroach's `session_embedding_from_parts`): a
/// row with `embedding_kind` XOR `embedding_dim` set — which direct SQL can manufacture —
/// is a corruption error, never a silent `None`. `embedding_model` alone is legal (an
/// embedder with no model identifier).
pub(super) fn session_embedding_from_parts(
    kind: Option<String>,
    model: Option<String>,
    dim: Option<i64>,
    session_id: &str,
) -> Result<Option<EmbeddingContract>, StoreError> {
    match (kind, dim) {
        (Some(kind), Some(dim)) => Ok(Some(EmbeddingContract {
            kind,
            model,
            dim: usize::try_from(dim).map_err(|_| {
                StoreError::Backend(format!(
                    "sessions row for {session_id} has negative embedding_dim"
                ))
            })?,
        })),
        (None, None) => Ok(None),
        (Some(_), None) => Err(StoreError::Backend(format!(
            "sessions row for {session_id} has embedding_kind without embedding_dim"
        ))),
        (None, Some(_)) => Err(StoreError::Backend(format!(
            "sessions row for {session_id} has embedding_dim without embedding_kind"
        ))),
    }
}

/// Fixed ISO-8601 UTC serialization (T3.1 contract):
/// `YYYY-MM-DDTHH:MM:SS.SSSZ` — 24 chars, ms always present, `Z` suffix.
pub(super) fn ts_to_text(ts: Timestamp) -> String {
    ts.to_millis_z_text()
}

/// Read a TEXT timestamp column, in the strict grammar. Text that names an
/// instant past the timestamp range (up to `9999-12-31T23:59:59.999Z`, in a row
/// edited by hand: these columns are stamped by Lambo's clock) reads as the end
/// of the range; the row is not rewritten by being read. Only text that is not
/// a timestamp is an error. An `event_time` column is read by
/// [`text_to_event`].
pub(super) fn text_to_ts(s: &str) -> Result<Timestamp, StoreError> {
    Timestamp::read_stored(s, Grammar::Strict)
        .map_err(|e| StoreError::Backend(format!("invalid stored timestamp {s:?}: {e}")))
}

/// [`ts_to_text`] for an `event_time`: the same 24 characters, or a signed year
/// for a date outside years 0000 to 9999 (`-0752-04-21T00:00:00.000Z`).
pub(super) fn event_to_text(at: EventTime) -> String {
    at.to_millis_z_text()
}

/// Read an `event_time` column: every text [`event_to_text`] writes, a signed
/// year and an instant past the timestamp range included, as the instant it
/// names (#362). Before, a signed year was accepted and stored, and then
/// refused here, so the session never opened again.
pub(super) fn text_to_event(s: &str) -> Result<EventTime, StoreError> {
    EventTime::read_stored(s, Grammar::Strict)
        .map_err(|e| StoreError::Backend(format!("invalid stored timestamp {s:?}: {e}")))
}

/// The name [`about_time_order`] is registered under on every connection.
pub(super) const ABOUT_TIME_COLLATION: &str = "LAMBO_ABOUT_TIME";

/// The order of two about-time texts, for the SQL that compares them. Texts in
/// years 0000 to 9999 have one width, so their text order is their time order;
/// a signed year (`-0752-...`, `+10000-...`) sorts wrongly as text and is
/// compared as the instant it names. Text that is no timestamp sorts after
/// every one that is; loading the session refuses it.
pub(super) fn about_time_order(a: &str, b: &str) -> std::cmp::Ordering {
    let signed = |s: &str| s.starts_with(['+', '-']);
    if !signed(a) && !signed(b) {
        return a.cmp(b);
    }
    let key = |s: &str| {
        let at = EventTime::read_stored(s, Grammar::Strict).ok();
        (at.is_none(), at)
    };
    key(a).cmp(&key(b)).then_with(|| a.cmp(b))
}

/// Read a `session_leases.expires_at` column: an expiry past the timestamp
/// range, the erasure tombstone's included, is [`LeaseExpiry::Never`].
pub(super) fn text_to_expiry(s: &str) -> Result<LeaseExpiry, StoreError> {
    LeaseExpiry::read_stored(s)
        .map_err(|e| StoreError::Backend(format!("invalid stored timestamp {s:?}: {e}")))
}

/// Cutoff timestamp for age filters, computed in Rust (SQLite has no INTERVAL)
/// and bound as the fixed TEXT so lex comparison in SQL is valid. An age too
/// long for the duration type, or one that reaches before the earliest
/// timestamp, is an error and never a panic.
pub(super) fn cutoff_text(now: Timestamp, age: Duration) -> Result<String, StoreError> {
    let d = SignedDuration::try_from(age)
        .map_err(|e| StoreError::Backend(format!("age duration out of range: {e}")))?;
    now.checked_sub(d).map(ts_to_text).map_err(|_| {
        StoreError::Backend(format!(
            "age duration out of range: {age:?} reaches before the earliest timestamp"
        ))
    })
}

pub(super) fn node_id(s: &str, what: &str) -> Result<NodeId, StoreError> {
    uuid::Uuid::parse_str(s)
        .map(NodeId)
        .map_err(|e| StoreError::Backend(format!("invalid stored {what} {s:?}: {e}")))
}

pub(super) fn node_id_str(s: &str) -> Result<NodeId, StoreError> {
    node_id(s, "node id")
}

pub(super) fn enum_to_text<T: serde::Serialize>(v: &T, what: &str) -> Result<String, StoreError> {
    let value = serde_json::to_value(v)
        .map_err(|e| StoreError::Backend(format!("serialize {what}: {e}")))?;
    match value {
        serde_json::Value::String(s) => Ok(s),
        other => Err(StoreError::Backend(format!(
            "serialize {what}: expected string, got {other:?}"
        ))),
    }
}

pub(super) fn text_to_enum<T: serde::de::DeserializeOwned>(
    s: &str,
    what: &str,
) -> Result<T, StoreError> {
    serde_json::from_value(serde_json::Value::String(s.to_string()))
        .map_err(|e| StoreError::Backend(format!("invalid stored {what} {s:?}: {e}")))
}

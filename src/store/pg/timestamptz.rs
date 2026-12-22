//! `TIMESTAMPTZ` on the wire, for [`Timestamp`], [`EventTime`] and
//! [`LeaseExpiry`] (#362).
//!
//! sqlx binds and reads a `TIMESTAMPTZ` through a time library's type
//! (`chrono` until #362). Lambo's [`Timestamp`] does it here instead, so the
//! columns, the SQL and the bytes on the wire are what they were: a signed
//! 64-bit count of microseconds from `2000-01-01T00:00:00Z`.
//!
//! * **Writing** cuts the nanoseconds to whole microseconds toward
//!   `2000-01-01`, as sqlx's chrono encoder did.
//! * **Reading** never fails on a value the column can hold. PostgreSQL's
//!   range runs to year 294276 and has `infinity` and `-infinity`; an instant
//!   outside [`Timestamp`]'s range reads as the nearest end of it (a lease's
//!   as [`LeaseExpiry::Never`]). An `event_time` column is an [`EventTime`],
//!   which holds every value chrono's decoder read; past year 262142, where
//!   that decoder refused or panicked, it reads as the end of its own range.
//!
//! The type is declared by OID (1184, `timestamptz`, the same on PostgreSQL
//! and CockroachDB): sqlx keeps its own `TIMESTAMPTZ` constant private to the
//! time-library integrations.

use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::postgres::types::Oid;
use sqlx::postgres::{PgArgumentBuffer, PgTypeInfo, PgValueFormat, PgValueRef};
use sqlx::{Decode, Encode, Postgres, Type};

use crate::store::lease_expiry::{LeaseExpiry, NEVER_EPOCH_SECS};
use crate::time::{EventTime, Grammar, OutOfRange, Timestamp};

/// `timestamptz` in `pg_type`.
const TIMESTAMPTZ_OID: Oid = Oid(1184);

/// `2000-01-01T00:00:00Z`, PostgreSQL's timestamp epoch, in Unix seconds.
const PG_EPOCH_SECS: i64 = 946_684_800;

/// The column value for `at`: microseconds from the PostgreSQL epoch, the
/// sub-microsecond digits cut toward that epoch.
pub(super) fn to_pg_micros(at: impl Into<EventTime>) -> i64 {
    let (secs, nanos) = at.into().epoch_parts();
    let from_epoch = i128::from(secs - PG_EPOCH_SECS) * 1_000_000_000 + i128::from(nanos);
    // Every `EventTime` is within 8.4e18 microseconds of the epoch.
    (from_epoch / 1_000) as i64
}

/// The instant a column value names. `infinity` and the years past
/// [`EventTime`]'s range are its nearest end.
pub(super) fn event_from_pg_micros(micros: i64) -> EventTime {
    EventTime::saturating_new(
        PG_EPOCH_SECS + micros.div_euclid(1_000_000),
        micros.rem_euclid(1_000_000) as u32 * 1_000,
    )
}

/// The tombstone's `9999-12-31T23:59:59Z` as a column value.
const NEVER_PG_MICROS: i64 = (NEVER_EPOCH_SECS - PG_EPOCH_SECS) * 1_000_000;

/// The text form PostgreSQL sends under the simple query protocol with
/// `DateStyle = ISO`: `2026-12-22 10:00:00.123456+00`. Lambo reads rows over
/// the extended protocol, which is binary; this keeps the other path total.
fn from_pg_text(text: &str) -> Result<EventTime, BoxDynError> {
    // PostgreSQL drops zero offset minutes; the reader wants them.
    let bytes = text.as_bytes();
    let hour_only = bytes.len() >= 3
        && matches!(bytes[bytes.len() - 3], b'+' | b'-')
        && bytes[bytes.len() - 2..].iter().all(u8::is_ascii_digit);
    let owned;
    let text = if hour_only {
        owned = format!("{text}:00");
        &owned
    } else {
        text
    };
    EventTime::read_stored(text, Grammar::Lenient)
        .map_err(|e| format!("unreadable TIMESTAMPTZ text {text:?}: {e}").into())
}

fn decode_instant(value: PgValueRef<'_>) -> Result<EventTime, BoxDynError> {
    match value.format() {
        PgValueFormat::Binary => {
            let micros = <i64 as Decode<Postgres>>::decode(value)?;
            Ok(event_from_pg_micros(micros))
        }
        PgValueFormat::Text => from_pg_text(value.as_str()?),
    }
}

/// A stored instant past the range reads as the nearest end of it.
fn clamp(read: EventTime) -> Timestamp {
    match Timestamp::try_from(read) {
        Ok(at) => at,
        Err(OutOfRange::After) => Timestamp::MAX,
        Err(OutOfRange::Before) => Timestamp::MIN,
    }
}

impl Type<Postgres> for Timestamp {
    fn type_info() -> PgTypeInfo {
        PgTypeInfo::with_oid(TIMESTAMPTZ_OID)
    }
}

impl Encode<'_, Postgres> for Timestamp {
    fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        <i64 as Encode<Postgres>>::encode(to_pg_micros(*self), buf)
    }

    fn size_hint(&self) -> usize {
        std::mem::size_of::<i64>()
    }
}

impl<'r> Decode<'r, Postgres> for Timestamp {
    fn decode(value: PgValueRef<'r>) -> Result<Self, BoxDynError> {
        decode_instant(value).map(clamp)
    }
}

impl Type<Postgres> for EventTime {
    fn type_info() -> PgTypeInfo {
        PgTypeInfo::with_oid(TIMESTAMPTZ_OID)
    }
}

impl Encode<'_, Postgres> for EventTime {
    fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        <i64 as Encode<Postgres>>::encode(to_pg_micros(*self), buf)
    }

    fn size_hint(&self) -> usize {
        std::mem::size_of::<i64>()
    }
}

impl<'r> Decode<'r, Postgres> for EventTime {
    fn decode(value: PgValueRef<'r>) -> Result<Self, BoxDynError> {
        decode_instant(value)
    }
}

impl Type<Postgres> for LeaseExpiry {
    fn type_info() -> PgTypeInfo {
        PgTypeInfo::with_oid(TIMESTAMPTZ_OID)
    }
}

impl Encode<'_, Postgres> for LeaseExpiry {
    fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        let micros = match self {
            LeaseExpiry::At(at) => to_pg_micros(*at),
            LeaseExpiry::Never => NEVER_PG_MICROS,
        };
        <i64 as Encode<Postgres>>::encode(micros, buf)
    }

    fn size_hint(&self) -> usize {
        std::mem::size_of::<i64>()
    }
}

impl<'r> Decode<'r, Postgres> for LeaseExpiry {
    fn decode(value: PgValueRef<'r>) -> Result<Self, BoxDynError> {
        Ok(match Timestamp::try_from(decode_instant(value)?) {
            Ok(at) => LeaseExpiry::At(at),
            Err(OutOfRange::After) => LeaseExpiry::Never,
            Err(OutOfRange::Before) => LeaseExpiry::At(Timestamp::MIN),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded<'q, T: Encode<'q, Postgres>>(value: T) -> Vec<u8> {
        let mut buf = PgArgumentBuffer::default();
        let _ = value.encode(&mut buf).unwrap();
        buf.to_vec()
    }

    /// The instant a column value names, or which end of [`Timestamp`]'s range
    /// it is past.
    fn from_pg_micros(micros: i64) -> Result<Timestamp, OutOfRange> {
        Timestamp::try_from(event_from_pg_micros(micros))
    }

    /// The bytes sqlx's chrono encoder sent: big-endian microseconds from
    /// 2000-01-01, cut toward that epoch.
    #[test]
    fn a_timestamp_is_bound_as_microseconds_from_2000() {
        let at = |secs, nanos| Timestamp::new(secs, nanos).unwrap();
        for (instant, micros) in [
            (at(PG_EPOCH_SECS, 0), 0i64),
            (at(PG_EPOCH_SECS, 1_999), 1),
            (at(PG_EPOCH_SECS + 1, 500_000_000), 1_500_000),
            // 2026-12-22T10:00:00.123456789Z.
            (at(1_797_933_600, 123_456_789), 851_248_800_123_456),
            // Before 2000 the cut is toward 2000, as chrono's was.
            (at(PG_EPOCH_SECS - 1, 999_999_500), 0),
            (at(PG_EPOCH_SECS - 1, 999_998_500), -1),
            (at(0, 0), -946_684_800_000_000),
            (at(-1, 999_500_000), -946_684_800_000_500),
        ] {
            assert_eq!(to_pg_micros(instant), micros, "{instant:?}");
            assert_eq!(encoded(instant), micros.to_be_bytes(), "{instant:?}");
            assert_eq!(encoded(LeaseExpiry::At(instant)), micros.to_be_bytes());
        }
        assert_eq!(
            <Timestamp as Type<Postgres>>::type_info(),
            PgTypeInfo::with_oid(Oid(1184))
        );
    }

    #[test]
    fn a_column_value_reads_back_to_the_microsecond() {
        for micros in [0, 1, -1, 851_248_800_123_456, -946_684_800_000_500] {
            let at = from_pg_micros(micros).unwrap();
            assert_eq!(to_pg_micros(at), micros);
        }
        assert_eq!(
            from_pg_micros(851_248_800_123_456).unwrap().to_z_text(),
            "2026-12-22T10:00:00.123456Z"
        );
        assert_eq!(
            from_pg_micros(-946_684_800_000_500).unwrap().to_z_text(),
            "1969-12-31T23:59:59.999500Z"
        );
    }

    /// The tombstone is written as the value chrono's `9999-12-31T23:59:59Z`
    /// was, and a column past the range is read without an error: an instant
    /// clamps, a lease is `Never`.
    #[test]
    fn values_past_the_range_are_read_and_the_tombstone_is_unchanged() {
        assert_eq!(NEVER_PG_MICROS, 252_455_615_999_000_000);
        assert_eq!(encoded(LeaseExpiry::Never), NEVER_PG_MICROS.to_be_bytes());
        assert_eq!(from_pg_micros(NEVER_PG_MICROS), Err(OutOfRange::After));
        // `infinity`, `-infinity`, and the ends of PostgreSQL's own range.
        for micros in [i64::MAX, 9_223_371_331_199_999_999] {
            assert_eq!(from_pg_micros(micros), Err(OutOfRange::After));
            assert_eq!(clamp(event_from_pg_micros(micros)), Timestamp::MAX);
            assert_eq!(event_from_pg_micros(micros), EventTime::MAX);
        }
        assert_eq!(from_pg_micros(i64::MIN), Err(OutOfRange::Before));
        assert_eq!(clamp(event_from_pg_micros(i64::MIN)), Timestamp::MIN);
        assert_eq!(event_from_pg_micros(i64::MIN), EventTime::MIN);
        // PostgreSQL's earliest timestamp, 4714-11-24 BC, is inside the range.
        assert_eq!(
            from_pg_micros(-211_813_488_000_000_000)
                .unwrap()
                .to_z_text(),
            "-4713-11-24T00:00:00Z"
        );
        // The last microsecond in range is an instant, the next is not.
        let last = to_pg_micros(Timestamp::MAX);
        assert_eq!(
            from_pg_micros(last).unwrap().to_z_text(),
            "9999-12-30T22:00:00.999999Z"
        );
        assert_eq!(from_pg_micros(last + 1), Err(OutOfRange::After));
    }

    /// An `event_time` past the timestamp range is read as the instant it
    /// names and bound again as the same column value, so neither reading nor
    /// reinforcing an edge moves it.
    #[test]
    fn an_event_time_past_the_range_goes_through_unchanged() {
        for (micros, text) in [
            (NEVER_PG_MICROS, "9999-12-31T23:59:59Z"),
            (252_455_616_000_000_000, "+10000-01-01T00:00:00Z"),
            (284_012_611_200_000_000, "+11000-01-01T00:00:00Z"),
            (-211_813_488_000_000_000, "-4713-11-24T00:00:00Z"),
            (851_248_800_123_456, "2026-12-22T10:00:00.123456Z"),
        ] {
            let at = event_from_pg_micros(micros);
            assert_eq!(at.to_z_text(), text);
            assert_eq!(encoded(at), micros.to_be_bytes(), "{text}");
        }
        for end in [EventTime::MIN, EventTime::MAX] {
            assert_eq!(
                event_from_pg_micros(to_pg_micros(end)).epoch_parts().0,
                end.epoch_parts().0
            );
        }
        assert_eq!(
            <EventTime as Type<Postgres>>::type_info(),
            PgTypeInfo::with_oid(Oid(1184))
        );
    }

    #[test]
    fn the_text_format_is_read_too() {
        let read = |text: &str| from_pg_text(text).unwrap().to_z_text();
        assert_eq!(
            read("2026-12-22 10:00:00.123456+00"),
            "2026-12-22T10:00:00.123456Z"
        );
        assert_eq!(read("2026-12-22 10:00:00+00"), "2026-12-22T10:00:00Z");
        assert_eq!(read("2026-12-22 15:30:00+05:30"), "2026-12-22T10:00:00Z");
        assert_eq!(read("2026-12-22 05:00:00-05"), "2026-12-22T10:00:00Z");
        assert_eq!(read("9999-12-31 23:59:59+00"), "9999-12-31T23:59:59Z");
        assert!(from_pg_text("infinity").is_err());
        assert!(from_pg_text("0044-03-15 12:00:00+00 BC").is_err());
    }
}

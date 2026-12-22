//! When a lease lapses: an instant, or never (#362).
//!
//! Every lease row has an `expires_at`. A writer's is `now + ttl`, stamped by
//! the store's clock. The erasure tombstone's
//! ([`crate::store::erase::tombstone_expires_at`]) is the last second of year
//! 9999, `9999-12-31T23:59:59Z`, which is after the latest instant a
//! [`Timestamp`] holds (`9999-12-30T22:00:00.999999999Z`). Stores written
//! before the timestamp type changed already hold that text, and it is still
//! what an erase writes, so it has to be read, compared and printed without
//! becoming a `Timestamp`. [`LeaseExpiry::Never`] is that value.
//!
//! Reading is the conservative way round: **any** stored expiry after
//! [`Timestamp::MAX`] is `Never`. No clock reading can reach such an expiry,
//! so the lease it guards is not one a takeover may ever pass, and a session
//! erased before the change stays erased. `Never` is written back as the
//! tombstone's own text, whatever the row held.

use std::fmt;

use crate::time::{OutOfRange, ParseError, SignedDuration, Timestamp};

/// `9999-12-31T23:59:59Z` as seconds from the Unix epoch.
pub const NEVER_EPOCH_SECS: i64 = 253_402_300_799;

/// When a lease lapses if not refreshed.
///
/// Ordered: every [`LeaseExpiry::At`] is before [`LeaseExpiry::Never`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LeaseExpiry {
    /// At this instant.
    At(Timestamp),
    /// Never: the erasure tombstone's `9999-12-31T23:59:59Z`, and any stored
    /// expiry past the timestamp range.
    Never,
}

impl LeaseExpiry {
    /// `true` while the lease is live at `now`: the expiry is after it. A
    /// `Never` lease is live at every `now`.
    pub fn is_after(self, now: Timestamp) -> bool {
        match self {
            LeaseExpiry::At(at) => at > now,
            LeaseExpiry::Never => true,
        }
    }

    /// The expiry minus `now`: what is left of the lease, negative once it has
    /// lapsed. For `Never` this is the distance to `9999-12-31T23:59:59Z`,
    /// which is what the subtraction gave before the type changed.
    pub fn until(self, now: Timestamp) -> SignedDuration {
        match self {
            LeaseExpiry::At(at) => at.duration_since(now),
            LeaseExpiry::Never => {
                let (secs, nanos) = now.epoch_parts();
                SignedDuration::new(NEVER_EPOCH_SECS - secs, -(nanos as i32))
            }
        }
    }

    /// The instant, when there is one.
    pub fn at(self) -> Option<Timestamp> {
        match self {
            LeaseExpiry::At(at) => Some(at),
            LeaseExpiry::Never => None,
        }
    }

    /// Read a SQLite `expires_at` column: the strict grammar, like every TEXT
    /// timestamp there.
    pub fn read_stored(text: &str) -> Result<LeaseExpiry, ParseError> {
        match Timestamp::parse_strict(text) {
            Ok(at) => Ok(LeaseExpiry::At(at)),
            Err(ParseError::Range(OutOfRange::After)) => Ok(LeaseExpiry::Never),
            // A row cannot name a year below 0000 in this grammar; kept total.
            Err(ParseError::Range(OutOfRange::Before)) => Ok(LeaseExpiry::At(Timestamp::MIN)),
            Err(e) => Err(e),
        }
    }

    /// The SQLite column text: `Z` and exactly three fraction digits.
    pub fn to_millis_z_text(self) -> String {
        match self {
            LeaseExpiry::At(at) => at.to_millis_z_text(),
            LeaseExpiry::Never => "9999-12-31T23:59:59.000Z".to_string(),
        }
    }

    /// `Z`, the fraction at 0, 3, 6 or 9 digits: what serde writes.
    pub fn to_z_text(self) -> String {
        match self {
            LeaseExpiry::At(at) => at.to_z_text(),
            LeaseExpiry::Never => "9999-12-31T23:59:59Z".to_string(),
        }
    }

    /// `+00:00`, the fraction at 0, 3, 6 or 9 digits.
    pub fn to_offset_text(self) -> String {
        match self {
            LeaseExpiry::At(at) => at.to_offset_text(),
            LeaseExpiry::Never => "9999-12-31T23:59:59+00:00".to_string(),
        }
    }
}

impl From<Timestamp> for LeaseExpiry {
    fn from(at: Timestamp) -> Self {
        LeaseExpiry::At(at)
    }
}

/// The display form, `YYYY-MM-DD HH:MM:SS[.fff] UTC`.
impl fmt::Display for LeaseExpiry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LeaseExpiry::At(at) => at.fmt(f),
            LeaseExpiry::Never => f.write_str("9999-12-31 23:59:59 UTC"),
        }
    }
}

/// The `Z` spelling, as a [`Timestamp`] writes it.
impl serde::Serialize for LeaseExpiry {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_z_text())
    }
}

impl PartialEq<Timestamp> for LeaseExpiry {
    fn eq(&self, other: &Timestamp) -> bool {
        *self == LeaseExpiry::At(*other)
    }
}

impl PartialOrd<Timestamp> for LeaseExpiry {
    fn partial_cmp(&self, other: &Timestamp) -> Option<std::cmp::Ordering> {
        Some(self.cmp(&LeaseExpiry::At(*other)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tombstone_text_reads_as_never_and_writes_back_unchanged() {
        for text in ["9999-12-31T23:59:59.000Z", "9999-12-31T23:59:59Z"] {
            assert_eq!(LeaseExpiry::read_stored(text), Ok(LeaseExpiry::Never));
        }
        let never = LeaseExpiry::Never;
        assert_eq!(never.to_millis_z_text(), "9999-12-31T23:59:59.000Z");
        assert_eq!(never.to_z_text(), "9999-12-31T23:59:59Z");
        assert_eq!(never.to_offset_text(), "9999-12-31T23:59:59+00:00");
        assert_eq!(never.to_string(), "9999-12-31 23:59:59 UTC");
        assert_eq!(serde_json::to_value(never).unwrap(), "9999-12-31T23:59:59Z");
    }

    /// Any stored expiry past the range is `Never`; the last one inside it is
    /// an instant.
    #[test]
    fn an_expiry_past_the_range_is_never() {
        for text in [
            "9999-12-30T22:00:01.000Z",
            "9999-12-31T00:00:00.000Z",
            "9999-12-31T23:59:59.999Z",
        ] {
            assert_eq!(LeaseExpiry::read_stored(text), Ok(LeaseExpiry::Never));
        }
        assert_eq!(
            LeaseExpiry::read_stored("9999-12-30T22:00:00.999Z"),
            Ok(LeaseExpiry::At(
                Timestamp::new(253_402_207_200, 999_000_000).unwrap()
            ))
        );
        assert!(LeaseExpiry::read_stored("never").is_err());
        assert!(LeaseExpiry::read_stored("+010000-01-01T00:00:00.000Z").is_err());
    }

    #[test]
    fn never_is_live_at_every_instant_and_after_every_expiry() {
        for now in [Timestamp::MIN, Timestamp::UNIX_EPOCH, Timestamp::MAX] {
            assert!(LeaseExpiry::Never.is_after(now));
            assert!(LeaseExpiry::Never > now);
            assert!(LeaseExpiry::Never > LeaseExpiry::At(now));
            assert!(!LeaseExpiry::At(now).is_after(now));
            assert!(LeaseExpiry::At(now) <= now);
        }
        // What is left of a tombstone is the distance to year 9999's end.
        let now = Timestamp::new(1_797_933_600, 250_000_000).unwrap();
        assert_eq!(
            LeaseExpiry::Never.until(now),
            SignedDuration::new(NEVER_EPOCH_SECS - 1_797_933_600 - 1, 750_000_000)
        );
        assert_eq!(
            LeaseExpiry::At(now).until(Timestamp::from_second(1_797_933_600).unwrap()),
            SignedDuration::from_millis(250)
        );
    }
}

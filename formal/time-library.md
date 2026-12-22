# The time library in the models

Three models read time through a library's range and its duration type: `LamboProofs/Conflict/Detect.lean`, `LamboProofs/Conflict/Contradiction.lean` and `LamboProofs/Policy/Sessions.lean`. The Rust they describe uses jiff 1 behind `crate::time` (`src/time.rs`), since issue #362 moved it off chrono 0.4. This page says what the models assume of the library, why the move changed no verdict, and which call the Rust makes at each modelled site, so that a later change to one of them can be checked against the model.

## What the models read of the library

Time is whole seconds, as an integer. A library enters as a `TimeLib` (`Conflict/Detect.lean`): the earliest instant `lo` and the latest `hi` a timestamp holds, the longest duration `dmax` its signed duration holds, and the fact `reach` that such a duration spans the whole range (`hi - lo ≤ dmax`). The models never use a library's name beyond these numbers.

| Limit | jiff 1, as `crate::time` |
|---|---|
| `lo`, the earliest instant | `jiffLo = -377705023201`, which is `Timestamp::MIN` (`-009999-01-02T01:59:59Z`) |
| `hi`, the latest instant | `jiffHi = 253402207200`, which is `Timestamp::MAX` cut to the second (`9999-12-30T22:00:00Z`; the instant itself ends in `.999999999`) |
| `dmax`, the longest duration | `jiffDurMax = 9223372036854775807`, the seconds of `SignedDuration::MAX` (`i64::MAX` seconds) |
| `reach` | `jiff : TimeLib`, by `decide` |

`formal_constants_tests::conflict` pins all three against the Rust: `Timestamp::MIN.as_second()`, `Timestamp::MAX.as_second()` and `SignedDuration::MAX.as_secs()`. It also checks that `SignedDuration::try_from` first refuses a `Duration` at `dmax + 1` seconds, that the checked subtraction first refuses one second below `lo`, and that the checked addition first refuses one second above `hi`.

chrono's range was much the wider (years -262143 to 262142, against -9999 to 9999) and its duration the narrower (`i64::MAX` milliseconds, against `i64::MAX` seconds). Both satisfied `reach` with room to spare, and that is the only relation between the two limits the models need, which is why the models are stated for any `TimeLib` and did not change with the library.

One stored value is not a `Timestamp`: an `event_time`, the one date a caller gives. A store written under chrono can hold one that no `Timestamp` holds, so a stored `event_time`, and the `about_time` that falls back to the write time, is an `EventTime` (`src/time.rs`): whole seconds and nanoseconds over chrono's years, -262143 to 262142. The models take every instant as an integer, which it is.

## Why the limits do not show

A window or a minimum age reaches the models as an `Option Nat`: the `Duration`'s whole seconds, or `none` when the signed duration cannot hold it (`durationOf`). Two theorems say the conversion limit never matters. `Conflict.windowStart_durationOf` proves that the start of the recency window is `max lo (now - window)` for every `Duration`, for any `TimeLib` and any `now` in its range. `Conflict.cutoff_durationOf` proves that a minimum age too long for the signed duration gives the cutoff a representable one gives, which is none. Both rest on `reach`: a duration the library cannot hold is longer than its whole timestamp range, so the subtraction would have underflowed anyway. The Rust's two ways of reaching the lower end are one case.

Two more say the lower end itself never matters on data the library holds. `Conflict.conflictAtFixed_lo_irrelevant` proves that the conflict verdict, its agents, its writer and its age are the same for any two lower ends at or below every edge's latest write. `Conflict.contradictionAt_lo_irrelevant` proves the same of the contradiction verdict for any two lower ends at or below every evidence edge's write time. So the instant `window_start` falls back to is never what decides a verdict, and moving `lo` from chrono's lower end up to `jiffLo` changed none on a graph whose timestamps jiff can hold. The dates these two theorems bound are write times, which Lambo's clock stamps. A store reads one written outside the range by hand as the nearest end of it (`Timestamp::read_stored`), so every loaded edge's write time is at or above `lo`. What the move changed is confined to inputs no stored evidence can reach: a minimum age between about 12,000 and 264,000 years had a cutoff under chrono that no evidence was old enough to pass, and has no cutoff now, and both make no evidence eligible.

`Policy/Sessions.lean` takes `gap` as a number and does not model its replacement by `SignedDuration::MAX` when it does not fit. That is sound for the same reason: the starts are `EventTime`s, whose whole range is about 1.7e13 seconds, so no two of them are `dmax` apart and every start after the first falls inside a gap that long whether or not it was replaced.

## The calls at each modelled site

The table gives, for each definition, the Rust it models and the call that Rust makes. The notes after the table say which nearby calls it must not be replaced by.

| Lean | Rust | The call |
|---|---|---|
| `durationOf` | the conversion at the head of every row below | `SignedDuration::try_from(d)` |
| `windowStart`, window too long | `signed_window` in `src/daemon/conflict.rs` (and its twin in `src/daemon/events.rs`) | `SignedDuration::try_from(window).unwrap_or(SignedDuration::MAX)` |
| `windowStart`, the subtraction | `window_start` in the same two files | `now.checked_sub(w).unwrap_or(Timestamp::MIN)` |
| `qualifies` | the `qualifying` test of `conflict_at_with` | `last_write <= now && start <= last_write` on `Timestamp` |
| `lastWrite` | `edge.last_reinforced.max(edge.created_at)` | `Ord::max` on `Timestamp` |
| `Hit.secondsAgo` | `seconds_ago` in `conflict_at_with` | `now.duration_since(last_write).as_secs().max(0) as u64` |
| `cutoff` | `contradiction_at_with` in `src/daemon/contradiction.rs` | `SignedDuration::try_from(min_age).ok().and_then(\|age\| now.checked_sub(age).ok())` |
| `eligible` | the evidence guard of `contradiction_at_with` | `edge.created_at <= cutoff` on `Timestamp` |
| `declaredAt`, `aboutTime`, `baselineOf` | `declared_at`, `Edge::about_time` and the baseline | `about_time().capped_at(created)`: `EventTime::capped_at`, the earlier of the two as a `Timestamp` |
| `sessionCount`, the gap | `separated_session_count` in `src/canon/event_time.rs` | `SignedDuration::try_from(gap).unwrap_or(SignedDuration::MAX)` |
| `sessionCount`, the test | the loop of `separated_session_count` | `t.duration_since(a) < gap` on `EventTime` |

The subtraction must be `Timestamp::checked_sub` with a `SignedDuration`. The `-` operator panics below `Timestamp::MIN`, which is why `window_start` exists, and `crate::time::Timestamp` has `+` and `-` only under `#[cfg(test)]`, so production code cannot reach them. `Timestamp::saturating_sub` gives the same instant as `checked_sub(..).unwrap_or(Timestamp::MIN)`; the table names the checked form because it is the one `cutoff` also needs, where saturating would be wrong: a cutoff saturated to `Timestamp::MIN` is `some lo` where the model says `none`, and an edge at exactly `Timestamp::MIN` (which is what a stored write time below the range reads as) would then become eligible. A jiff `Span` must not stand in for the `SignedDuration`: its limits and its rounding are its own, and the models describe neither.

The difference of two instants must be `Timestamp::duration_since`, or `EventTime::duration_since` for two about-times, each of which is exact over its whole range and returns a `SignedDuration`. jiff's `since` and `until` return a rounded `Span` and are not what `secondsAgo` or the session test describe; `crate::time::Timestamp` does not expose them. `SignedDuration::as_secs` drops the fraction toward zero, so `seconds_ago` is the whole seconds elapsed.

Two more functions follow the `cutoff` pattern and are outside these models: `cutoff` in `src/store/evidence.rs` and `age_cutoff` in `src/canon/stage1.rs` (`formal/models.toml` says the Solo terms' model leaves that one out). They make the same two calls.

Three store adapters compute the same `now - age` for Stage 2 and Stage 3, also outside these models, and answer an age they cannot subtract with a `StoreError` ("age duration out of range") where the model says `none`: `cutoff_text` in `src/store/sqlite/codec.rs`, `MemoryStore::cutoff` in `src/store/memory.rs` and `cutoff` in `src/store/pg/codec.rs`. Each calls `SignedDuration::try_from(age)` and then `now.checked_sub(d)`, and turns an error of either into that `StoreError`. The second error starts at an age of about 12,000 years, where chrono allowed about 264,000.

## What the narrower range changed

None of it is in the three models. `src/test_util/timestamps.rs` lists every accepted and refused text and the tests that read it pin the answers.

Text is read only by Lambo's own two readers in `src/time.rs`, which keep the grammars chrono 0.4 had, and never by jiff's parser, which accepts and refuses different text. What is written is unchanged, digit for digit, in every store, log and response.

The erasure tombstone's expiry is `9999-12-31T23:59:59Z`, which is after `Timestamp::MAX` (`9999-12-30T22:00:00.999999999Z`). A lease expiry is therefore a `LeaseExpiry` (`src/store/lease_expiry.rs`): an instant, or `Never`. The tombstone is written and read as the same text and is `Never`, and so is any stored expiry after `Timestamp::MAX`, so no session erased earlier becomes writable and no such row is rewritten. `Lease.lean` does not model the tombstone.

An `event_time` and a `--at` argument after `9999-12-30T22:00:00.999999999Z` or before `-009999-01-02T01:59:59Z` are refused with an error that names the limit, where chrono accepted years 0000 to 9999 in full and, through serde, signed years outside that. There is no leap second: second `60` is read as second `59` with the same fraction, where chrono kept the extra second.

A store that already holds an `event_time` outside the range keeps it. In SQLite that is one in the last 26 hours of year 9999 or in a signed year; in a Postgres `TIMESTAMPTZ` column, a wider band. It is read as an `EventTime`, compared and subtracted as the instant the row names, and written back as the same text or column value when its row is written again, as reinforcing an edge does. This matters because the Solo recurrence term is not capped at the write time: `supporting_interaction_times` hands `about_time` to the session count as it is, and two event times a day apart must stay two sessions wherever they lie. Reading them as the nearest end of the range would make them one. The other verdicts read `min(event_time, created_at)`, which `EventTime::capped_at` gives exactly for every date from `Timestamp::MIN` on; an earlier one counts as `Timestamp::MIN` there. No store that opened under chrono can show that last case, because the SQLite reader refused every signed year and a `TIMESTAMPTZ` starts in 4714 BC. That start is after `Timestamp::MIN`, so Postgres and CockroachDB refuse an earlier `event_time` at the flush although it is accepted as input, as they did under chrono.

SQLite compares about-times as text, which is time order only while the years have four digits. A signed year is ordered by the collation `LAMBO_ABOUT_TIME` (`about_time_order` in `src/store/sqlite/codec.rs`), so the structural queries agree with the in-memory store on it.

A reservation's expiry is `now + ttl` and is refused with `ReserveError` when that is not representable (`reserve` in `src/graph/reserve.rs`, a checked addition). That bound fell from year 262142 to year 9999; `Reserve.lean` does not model the refusal. The canonization dry run advances its clock with a checked addition (`src/canon/dry_run.rs`) and stops with an error where it would step past the range.

The re-promotion cooldown ends at `last_demotion + cooldown`, computed in three places: `in_repromotion_cooldown` in `src/canon/stage3.rs`, `cooldown_until` and its companion `in_cooldown` in `src/canon/gate.rs`, and `cooldown_left` in `src/canon/explain.rs`. Each calls `SignedDuration::try_from(cooldown)` and then `t.checked_add(cd)`; `cooldown_left` then takes `until.duration_since(now).as_millis()`. Whether a node is cooling did not change: an end the library cannot hold is after every `now` it can, and all three answer "still cooling" for it, as `Canon.inCooldown` does over unbounded integers. What changed is the text beside that answer. A cooldown that ends after `Timestamp::MAX` has no end time, so `GateProgress.cooldown_until` is null and the seconds left in the admission explanation are infinite, where chrono gave a date and a number up to year 262142. Only a `canonization_repromotion_cooldown` of about 8,000 years or more reaches this; the default is 300 seconds.

## When one of these calls changes

Re-read each of the three models against the changed Rust, fix what no longer describes it, then clear the drift with `python3 -I scripts/formal/check-model-drift.py --bump` for each. A change to the limits themselves fails `formal_constants_tests::conflict` first; `jiff : TimeLib` then has to be re-proved with the new numbers, which is the check that the theorems above still apply.

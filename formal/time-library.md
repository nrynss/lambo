# The time library in the models

Three models read time through a library's range and its duration type: `LamboProofs/Conflict/Detect.lean`, `LamboProofs/Conflict/Contradiction.lean` and `LamboProofs/Policy/Sessions.lean`. The Rust they describe uses chrono 0.4 today. Issue #362 moves it to jiff 1. This page says what the models assume of the library, why they hold for both, and which jiff calls the Rust must make at each modelled site so that the models still describe it after the move. Until that move lands, nothing here says the Rust uses jiff: the "chrono (today)" column is the code as it is, and the "jiff (planned)" column is a requirement on the code to come.

## What the models read of the library

Time is whole seconds, as an integer. A library enters as a `TimeLib` (`Conflict/Detect.lean`): the earliest instant `lo` and the latest `hi` a timestamp holds, the longest duration `dmax` its signed duration holds, and the fact `reach` that such a duration spans the whole range (`hi - lo ≤ dmax`). The models never use a library's name beyond these numbers.

| Limit | chrono 0.4 (today) | jiff 1 (planned) |
|---|---|---|
| `lo`, the earliest instant | `chronoLo = -8334601228800`, which is `DateTime::<Utc>::MIN_UTC` (`-262143-01-01T00:00:00Z`) | `jiffLo = -377705023201`, which is `Timestamp::MIN` (`-009999-01-02T01:59:59Z`) |
| `hi`, the latest instant | `chronoHi = 8210266876799`, which is `DateTime::<Utc>::MAX_UTC` cut to the second (`+262142-12-31T23:59:59Z`) | `jiffHi = 253402207200`, which is `Timestamp::MAX` cut to the second (`9999-12-30T22:00:00Z`) |
| `dmax`, the longest duration | `chronoDurMax = 9223372036854775`, the seconds of `TimeDelta::MAX` (`i64::MAX` milliseconds) | `jiffDurMax = 9223372036854775807`, the seconds of `SignedDuration::MAX` (`i64::MAX` seconds) |
| `reach` | `chrono : TimeLib`, by `decide` | `jiff : TimeLib`, by `decide` |

`formal_constants_tests::conflict` pins the three chrono numbers against chrono itself, and `jiffDurMax` against `i64::MAX`. `jiffLo` and `jiffHi` were read from jiff 1.1.1 (`Timestamp::MIN.as_second()` and `Timestamp::MAX.as_second()`, the bounds `-377705023201..=253402207200` its range errors print) and have no Rust pin, because the crate is not a dependency yet. The move must add those two pins and may then delete the `chrono*` definitions and `chrono : TimeLib`.

jiff's range is much the narrower: years -9999 to 9999 against chrono's -262143 to 262142. Its duration is the wider: `i64::MAX` seconds against `i64::MAX` milliseconds. Both satisfy `reach` with room to spare, and that is the only relation between the two limits the models need.

## Why the models hold for both

A window or a minimum age reaches the models as an `Option Nat`: the `Duration`'s whole seconds, or `none` when the library's signed duration cannot hold it (`durationOf`). Two theorems say the conversion limit never matters. `Conflict.windowStart_durationOf` proves that the start of the recency window is `max lo (now - window)` for every `Duration`, for any `TimeLib` and any `now` in its range. `Conflict.cutoff_durationOf` proves that a minimum age too long for the signed duration gives the cutoff a representable one gives, which is none. Both rest on `reach`: a duration the library cannot hold is longer than its whole timestamp range, so the subtraction would have underflowed anyway. The Rust's two ways of reaching the lower end are one case under chrono and one case under jiff.

Two more say the lower end itself never matters on data the library holds. `Conflict.conflictAtFixed_lo_irrelevant` proves that the conflict verdict, its agents, its writer and its age are the same for any two lower ends at or below every edge's latest write. `Conflict.contradictionAt_lo_irrelevant` proves the same of the contradiction verdict for any two lower ends at or below every evidence edge's write time. So moving `lo` from `chronoLo` up to `jiffLo` changes no verdict on a graph whose timestamps jiff can hold. What it changes is confined to inputs no stored evidence can reach: a minimum age between about 12,000 and 264,000 years has a cutoff under chrono that no evidence is old enough to pass, and no cutoff under jiff, and both make no evidence eligible.

`Policy/Sessions.lean` takes `gap` as a number and does not model its replacement by the duration type's maximum when it does not fit. That stays sound under both libraries for the same reason: by `reach` no two instants are `dmax` apart, so every start after the first falls inside a gap that long whether or not it was replaced.

## The calls at each modelled site

The table gives, for each definition, the Rust it models and the call each library's code makes. A row's jiff call is the one the model describes; the notes after the table say which nearby jiff calls it must not be replaced by.

| Lean | Rust | chrono (today) | jiff (planned) |
|---|---|---|---|
| `durationOf` | the conversion at the head of every row below | `ChronoDuration::from_std(d)` | `SignedDuration::try_from(d)` |
| `windowStart`, window too long | `chrono_window` in `src/daemon/conflict.rs` (and its twin in `src/daemon/events.rs`) | `ChronoDuration::from_std(window).unwrap_or(ChronoDuration::MAX)` | `SignedDuration::try_from(window).unwrap_or(SignedDuration::MAX)` |
| `windowStart`, the subtraction | `window_start` in the same two files | `now.checked_sub_signed(w).unwrap_or(DateTime::<Utc>::MIN_UTC)` | `now.checked_sub(w).unwrap_or(Timestamp::MIN)` |
| `qualifies` | the `qualifying` test of `conflict_at_with` | `last_write <= now && start <= last_write` on `DateTime<Utc>` | the same comparisons on `Timestamp` |
| `lastWrite` | `edge.last_reinforced.max(edge.created_at)` | `Ord::max` on `DateTime<Utc>` | `Ord::max` on `Timestamp` |
| `Hit.secondsAgo` | `seconds_ago` in `conflict_at_with` | `(now - last_write).num_seconds().max(0) as u64` | `now.duration_since(last_write).as_secs().max(0) as u64` |
| `cutoff` | `contradiction_at_with` in `src/daemon/contradiction.rs` | `ChronoDuration::from_std(min_age).ok().and_then(\|age\| now.checked_sub_signed(age))` | `SignedDuration::try_from(min_age).ok().and_then(\|age\| now.checked_sub(age).ok())` |
| `eligible` | the evidence guard of `contradiction_at_with` | `edge.created_at <= cutoff` | the same comparison on `Timestamp` |
| `declaredAt`, `aboutTime`, `baselineOf` | `declared_at`, `Edge::about_time` and the baseline | `event.unwrap_or(created).min(created)` | the same, on `Timestamp` |
| `sessionCount`, the gap | `separated_session_count` in `src/canon/event_time.rs` | `chrono::Duration::from_std(gap).unwrap_or(chrono::Duration::MAX)` | `SignedDuration::try_from(gap).unwrap_or(SignedDuration::MAX)` |
| `sessionCount`, the test | the loop of `separated_session_count` | `t - a < gap` | `t.duration_since(a) < gap` |

The subtraction must be `Timestamp::checked_sub` with a `SignedDuration`. `Timestamp - SignedDuration` (the `Sub` operator) panics below `Timestamp::MIN`, as chrono's `DateTime - TimeDelta` panics today, which is why `window_start` exists. `Timestamp::saturating_sub` with a `SignedDuration` gives the same instant as `checked_sub(..).unwrap_or(Timestamp::MIN)`; the table names the checked form because it is the one `cutoff` also needs, where saturating would be wrong: a cutoff saturated to `Timestamp::MIN` is `some lo` where the model says `none`, and although no stored evidence is at or before `lo` today, an edge written at exactly `Timestamp::MIN` would then become eligible. A `Span` must not stand in for the `SignedDuration`: its limits and its rounding are its own, and the models describe neither.

The difference of two instants must be `Timestamp::duration_since`, which is exact over the whole range and returns a `SignedDuration`. `Timestamp::since` and `Timestamp::until` return a rounded `Span` and are not what `secondsAgo` or the session test describe. `SignedDuration::as_secs` drops the fraction toward zero, as chrono's `num_seconds` does, so `seconds_ago` keeps its value.

Two more functions follow the `cutoff` pattern and are outside these models: `cutoff` in `src/store/evidence.rs` and `age_cutoff` in `src/canon/stage1.rs` (`formal/models.toml` says the Solo terms' model leaves that one out). The same two jiff calls keep them as they are.

Three store adapters compute the same `now - age` for Stage 2 and Stage 3, also outside these models, and answer an age they cannot subtract with a `StoreError` ("age duration out of range") where the model says `none`: `cutoff_text` in `src/store/sqlite/codec.rs`, `MemoryStore::cutoff` in `src/store/memory.rs` and `cutoff` in `src/store/pg/codec.rs`. Today each calls `ChronoDuration::from_std(age)` and then `now.checked_sub_signed(d)`. After the move each must call `SignedDuration::try_from(age)` and then `now.checked_sub(d)`, and turn an error of either into that `StoreError`. The `-` operator would panic instead, and under jiff at an age of about 12,000 years, where chrono allows about 264,000.

## What the narrower range does change

None of it is in the three models. The first two items below are instants a `Timestamp` cannot hold, so what Lambo does with them is an open owner decision of #362, which this page does not settle.

The erasure tombstone's expiry is `9999-12-31T23:59:59Z` (`tombstone_expires_at` in `src/store/erase.rs`), which is after `Timestamp::MAX` (`9999-12-30T22:00:00.999999999Z`). A `Timestamp` cannot hold it, and jiff's parser refuses its text, which every store that has erased a session already contains.

An `event_time` and a `--at` argument are read by chrono today and accept years 0000 to 9999 in full, and through serde also signed years outside that. jiff refuses anything after `9999-12-30T22:00:00.999999999Z` or before `-009999-01-02T01:59:59Z`. It also has no leap second: it reads second `60` as second `59`, where chrono keeps the extra second.

jiff's own parser differs on other inputs too. It accepts a time without seconds, the basic format, a bracketed zone and a comma for the fraction, and refuses more than nine fraction digits, whitespace before or after the text and the ` UTC` display form. A `Timestamp` can hold all of those instants, so a reader written for Lambo can keep today's answers, and it must unless #362 decides otherwise. `src/test_util/timestamps.rs` lists each case with what is accepted and refused today, says which rows wait on the open decisions, and the tests that read it pin today's answers.

A reservation's expiry is `now + ttl` and is refused when that is not representable (`reserve` in `src/graph/reserve.rs`). Under jiff that bound falls from year 262142 to year 9999. The canonization dry run advances its clock with `at += step` (`src/canon/dry_run.rs`), which panics past the same end; a `--at` near the end of year 9999 is far from chrono's limit and at jiff's, so that addition must become a checked one.

The re-promotion cooldown ends at `last_demotion + cooldown`, computed in three places: `in_repromotion_cooldown` in `src/canon/stage3.rs`, `cooldown_until` and its companion `in_cooldown` in `src/canon/gate.rs`, and `cooldown_left` in `src/canon/explain.rs`. Each calls `from_std(cooldown)` and then `t.checked_add_signed(cd)` today, and must call `SignedDuration::try_from(cooldown)` and then `t.checked_add(cd).ok()` after the move; the `+` operator would panic. `cooldown_left` then takes `(until - now).num_milliseconds()`, which becomes `until.duration_since(now).as_millis()`. Whether a node is cooling does not change: an end the library cannot hold is after every `now` it can, and all three answer "still cooling" for it, as `Canon.inCooldown` does over unbounded integers. What changes is the text beside that answer. A cooldown that ends after `Timestamp::MAX` has no end time under jiff, so `GateProgress.cooldown_until` is null and the seconds left in the admission explanation are infinite, where chrono gives a date and a number up to year 262142. Only a `canonization_repromotion_cooldown` of about 8,000 years or more reaches this; the default is 300 seconds.

## When the Rust moves

Re-read each of the three models against the changed Rust, then clear the drift with `python3 -I scripts/formal/check-model-drift.py --bump` for each. Replace the chrono pins in `formal_constants_tests::conflict` with jiff's (`Timestamp::MIN.as_second()`, `Timestamp::MAX.as_second()`, and the first `Duration` that `SignedDuration::try_from` refuses). Change the `window_start` and `cutoff` doc comments in the two models, and the Rust quoted in `Policy/Sessions.lean`, to name only the jiff calls, and delete the "chrono (today)" column here.

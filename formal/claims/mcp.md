# Claims audit: `docs/reference/mcp.mdx`

This file audits the MCP tools reference page against the Lean models in
`formal/LamboProofs/`, the Rust in `src/`, and the tests. The site copy,
`site/src/content/docs/mcp.mdx`, carries the same shared prose and is covered
by the same rows.

## Method

- **Page audited:** `docs/reference/mcp.mdx` at commit `8cede2ae` (`origin/main`
  on 2026-11-22). Every `line` below is a line number in that version of the
  page. The fixes this audit made are on branch `docs/mcp-claims-audit`.
- **Date:** 2026-11-22.
- **Models:** all 28 models were in step with their Rust at that commit:
  `python3 -I scripts/formal/check-model-drift.py` reported no drift.
- **What counts as a claim:** every sentence that promises behaviour an agent or
  operator could rely on: ordering, limits, defaults and counts; when something
  is refused or accepted; error and refusal semantics; what a field means;
  timing ("after", "before", "once", "within"); and anything with always, never,
  must, only, at most, exactly or guarantees. Pure navigation is skipped, and so
  are examples, unless an example asserts behaviour. A sentence whose parts have
  different backing is split into rows with `a`, `b` and `c` suffixes.
- **Quotes:** each `claim` cell quotes the page verbatim, at most 25 words.

Each row has exactly one class:

| Class | Meaning |
|---|---|
| PROVEN | A theorem's statement entails the claim. The row names the theorem and its model file. A related theorem is not enough. The notes say what the model abstracts away that the claim depends on, such as exact arithmetic in place of `f64`, or no concurrency. |
| TESTED | A Rust test asserts the claim. The row names the test. |
| CODE-ONLY | Reading the code confirms the claim, but no theorem or test pins it. The row cites `file:item`. |
| COMMENT-ONLY | Only a doc or module comment says so, and the check against the code was not finished. A comment is not code. The row cites the comment. |
| CONTRADICTED | A theorem or the code says otherwise. The notes say what differs. The resolution is listed in [Contradicted claims](#contradicted-claims). |
| NOT CHECKABLE | The claim is about quality, statistics, history, or the behaviour of other software. The notes say why. |

Where it helps, the notes of a row that is not PROVEN say what theorem or test
could pin it ("Could pin: ...").

A backing cell names a test or a theorem as `name` in `file`, and code as
`file:item` or `file:line`. Paths are relative to the repository root; a bare
`.lean` name is in `formal/LamboProofs/`.

The rows were extracted and checked by five agents, one per range of the page.
That first pass checked a sample of the CONTRADICTED rows and of the cited
theorem statements again by hand before the page was changed, but did not
record how many. An independent review then re-read 50 of the 53
contradictions and sampled 41 PROVEN, 22 CODE-ONLY and 24 TESTED rows; the
other rows rest on the first pass alone. Its findings were worked through by hand on 2026-11-22: 61 rows
were checked again against the code, the tests or the theorem statement (every
row the review named, and every CODE-ONLY row that cited a comment or said its
check was unfinished), and 18 of them changed class. Each of those rows now
cites code, a test or a theorem, so no row is COMMENT-ONLY.

**Anchors (2026-11-23).** Both copies of the page now carry each PROVEN,
TESTED and CODE-ONLY row's backing as invisible MDX anchors next to the
sentence, item or table it backs: `lean:` for PROVEN, `test:` for TESTED,
`code:` for CODE-ONLY, and `const:` where a pinned constant backs a number.
`scripts/docs/check-doc-anchors.py` resolves every anchor in CI and requires
both copies to keep their `lean:`, `const:`, `code:` and `test:` anchors. This
file records the audit as it was done; the anchors are what keep the page
true from here on, and where the two differ, the anchors are current. While
anchoring, each row's backing was checked again against the page as it now
reads, many CODE-ONLY rows gained a test beside their code, and eleven
sentences were corrected where the code said otherwise (Q-05, Q-21, Q-43,
T-46, T-76b, D-48, S-29, S-77, S-87b, S-127, S-128). A review then found
the receipt-state table's anchor citing `Drain.lean` theorems stated over
the worker layer from before #295 (`work`, `workerStep`, under which an
outage answers `failed`) beside the table's `failed` and `pending_replay`
rows, and order theorems over the one-pass `replayD` rather than the
two-pass serve. Those citations are gone: no anchor cites
`outage_failed_but_owed` or `outage_failed_then_applied`; an in-session
error answer (outage, lookup timeout, held write) is backed by tests, code
or a `stepW`-layer theorem only; and the old layer's close theorems
(`close_answer`, `owed_in_log`, `shutdown_no_silent_loss`) back only close
and defer accounting (a sentence about close answers, or a paragraph-level
block whose close sentence they back), and only beside a test (since
replaced, see below). The rows below follow
the anchors (T-42, S-93a, S-93b, S-119, S-134c, S-136d). The same review
had eight more sentences corrected: Q-17 (a query sent over 16 KiB is
refused before dispatch), Q-21 and its Repository-scoped paths twin (a
subject is ambiguous whenever the tied best matches include a scoped path),
Q-105a (the same repository scope, and no `against` or `depends_on`
already joining the pair), Q-146 (erasing is retryable), D-126 (512 bytes
counted before trimming), D-147a (within one server), S-111 (a run of
lookup timeouts also holds writes), and S-136c (the `DELETE` is the same
on CockroachDB).

**Close and crash over the current worker (2026-11-23).** `Drain.lean` now
states the close, crash and shutdown accounting over the current worker
(`stepW`/`runW`, closed by `closeW`) and the current two-pass serve
(`serveR`): `shutdown_no_silent_lossW`, `held_at_closeW`, `outage_holdsW`,
`lookupTimeout_settlesW`, `lookupTimeout_run_holdsW`, `heldErrW_holds`,
`closeW_retry_upgradesW`, `serveR_applied_pending` and
`crash_never_reappliesW`. The old layer's theorems are kept, each labelled as
describing the worker before #295. No anchor now cites an old-layer close,
crash or shutdown theorem (`close_answer`, `owed_in_log`,
`shutdown_no_silent_loss`, `crash_never_reapplies`); `retry_upgrades` stays,
as it is about one entry under `settle_deferred` as it is today. The rows
that cited the old theorems now cite their counterparts (D-63, S-106, S-115,
S-116, S-117, S-119, S-120), and seven rows a counterpart now entails moved
to PROVEN, each keeping its test (D-84, D-91, D-94, S-87b, S-91, S-92,
S-93a).

**#345 and #346 fixed (2026-11-23).** The two Rust defects that model
found are fixed, model first. #345: a close answered `intent_durable` for a
write whose intent a background flush had dead-lettered
(`closeW_vouches_dead_lettered`); the close now answers such a write
`close_unflushed`, and a close whose final flush completes answers
`intent_durable` exactly when the write's intent reached the store (one
whose flush does not complete answers every set-aside write
`close_unflushed`) (`closeD_durable_iff`, `closeD_retryD`,
`shutdown_no_silent_lossD`). #346: the lookup-timeout streak reset at a
write's settle, not its commit (`streak_old_counts_across_commit`); it now
resets at the commit (`streakNew_eq_runSince`, `heldNew_iff`). The page's
two known-gap qualifiers are replaced by the corrected rules, with anchors.
Rows S-93a, S-95a, S-95b, S-106, S-116 and S-117b note the dead-letter
case; D-95a notes the counted streak; D-95b moved from CODE-ONLY to
PROVEN. Review then found the #346 reset still too late (in the worker's
`Ok` arm, after the index mirroring; `streak_okArm_counts_across_commit`)
and moved it into the commit's critical section; it found the exactness
claim needed scoping to a close whose final flush completes (one whose
flush fails answers every set-aside write `close_unflushed`), and that
the set of dead-lettered receipts grew for the life of the process. The
first bound, forgetting a receipt at its write's consume
(a rule the model, with no worker panic, could not fault), was
found by re-review to vouch for a dropped put when a lane worker panics
after its commit and before its settle
(`keptAtConsume_vouches_after_panic`); the set now forgets a receipt at
its write's settle (`settlePrune_exact`), and no claim row depended on the consume-time rule.

**Drain model split (2026-11-23).** `Drain.lean` has since been split by
subsystem into `formal/LamboProofs/Drain/`: `Base.lean`, `Replay.lean`,
`Worker.lean`, `Close.lean`, `Examples.lean` and `History.lean`, all in the
namespace `Lambo.Drain`, so every theorem keeps its name and the `lean:
Drain.<name>` anchors still resolve. The rows name the file that now holds
each theorem. The old layer (the worker before #295 and the replay before
#294) is in `Drain/History.lean`, and the findings about the Rust before a
fix in `Drain/Examples.lean`; the anchor check refuses to resolve either, so
no anchor can cite them; the narrative paragraphs above keep the file name
as it was when they were written.

**Drain in Spec and Proofs form (2026-11-28, #350).** Each of the four
subsystem files is now two: `Drain/Spec/<File>.lean` holds the definitions
and every result as a proposition `Spec.<name>`, and
`Drain/Proofs/<File>.lean` proves it as `theorem <name> : Spec.<name>`.
Every theorem keeps its name, and `check-decl-equivalence.py --spec-form`
confirmed that each proposition unfolds to the statement its theorem had.
The rows name the `Spec` file, and the page's anchors cite the propositions
(`lean: Drain.Spec.<name>`); the anchor check now refuses a theorem or a
lemma of the proofs layer. Three rows change verdict, below; a row whose
theorem was deleted or kept only as a proof's lemma now cites a kept result
that entails its claim.

**D-86 (2026-11-28, #350 review).** D-86 is TESTED, not PROVEN: the claim
is that the server runs the retry in the background, and `retry_enabled` and
`retry_settles_head` show only that a retry is enabled and what it settles,
since the timer is not modelled. The pipeline test that waits for the held
writes to apply with no new write backs it.

**S-136a, S-136d (2026-11-28, #350 review).** Both are TESTED, not PROVEN:
their theorems, `stepQ_unknownFormat` and `stepQ_badId`, were `rfl`
unfoldings of the definition `stepQ` and were deleted, and a definition
proves nothing. The replay tests for a quarantined and a malformed receipt
id back them.

**Drain specification trimmed (2026-11-28, #350).** The replay's step is one
definition, `stepQ`, and the close one, `closeD`: the layers they were built
from, and the propositions that linked a layer to the next, are gone from
the specification (the layers the Rust left behind are in
`Drain/History.lean`). A row that cited a result over a layer now cites the
result over `stepQ` or `closeD` that entails its claim;
`shutdown_no_silent_lossD` is the first half of `shutdown_exactly_one`,
which now speaks of the close with its dead letters, and the rows cite that.
`heldErrW_holds`, the definition `heldErrW` read back through `holdsS`, is
no longer a result: D-94 and S-92 cite `lookupTimeout_settles`, which
entails them. D-95a moves to PROVEN and D-95b, of the same shape, keeps its
class: `timeout_held_iff` hands the timeout that reaches the limit to the
worker as an outage, and `outage_holds` holds the write, so the two entail
both rows, which cite both. S-136a and S-136d stay TESTED: what `stepQ_skip`
and `stepQ_failed` say of an id of another format version and of a malformed
id is the definition `stepQ` read back. S-134a left PROVEN by the same
standard: `loopD_no_overtake` proves that the agent's later writes do not
apply while the write the embedder did not answer is owed, but that this
write waits and that the replay goes on with other agents' writes are the
definitions `stepQ` and `loopD` read back. The #373 review then found it
CONTRADICTED: the third transient answer in a row stops the replay, which
the sentence left out, and the page now says so. D-85 and S-87b, of the same
shape, are TESTED, not PROVEN: `runW_ord`, `outage_holds` and
`held_at_close` prove the order and that a held write answers
`pending_replay`, but that the worker holds an agent's later writes behind
an owed one is `startW`'s `parkQueued` arm, which no result states.

**Timestamps (2026-12-23, #362).** Lambo's dates moved from chrono to jiff,
whose range is narrower, and the page gained two sentences in "What every tool
expects" that this file did not have: an `event_time` outside the range is
refused, and a second written `:60` is read as `:59`. They are rows T-39b and
T-39c, both TESTED, with `test:` anchors on the page. T-39 holds as it was:
Lambo reads the text with its own reader, which accepts and refuses the
formats chrono did. No other row's backing changed: no row cited chrono, and
the theorems the PROVEN rows cite were neither restated nor deleted.

## Summary

728 claims.

| Class | Rows |
|---|---|
| PROVEN | 122 |
| TESTED | 313 |
| CODE-ONLY | 215 |
| COMMENT-ONLY | 0 |
| CONTRADICTED | 54 |
| NOT CHECKABLE | 24 |

| Range (lines at `8cede2ae`) | Rows | PROVEN | TESTED | CODE-ONLY | CONTRADICTED | NOT CHECKABLE |
|---|---|---|---|---|---|---|
| 1-147: transports, forwarding, what every tool expects, errors (T) | 93 | 5 | 49 | 22 | 13 | 4 |
| 149-218: recall legs, arguments, confidence, truncation (R) | 72 | 27 | 17 | 16 | 6 | 6 |
| 219-360: recall warnings, duplicates, supersession, layers (Q) | 172 | 42 | 66 | 54 | 6 | 4 |
| 361-590: derive, derive_image, record_action (D) | 186 | 24 | 105 | 40 | 11 | 6 |
| 591-790: reserve, inspect, stale, saints, stats, limits (S) | 205 | 24 | 76 | 83 | 18 | 4 |

The re-check moved six rows out of PROVEN (T-02, Q-33, Q-53a, Q-63, D-33,
S-17b: the theorem was related but did not entail the claim) and twelve
CODE-ONLY rows to TESTED, where a test was found. Two PROVEN rows keep their
class with a narrower reading of the claim, which their notes state: T-45b
(only `pending` and `pending_replay` can still change) and R-38 (never above
the two-leg value, in exact arithmetic).

The models carry most of the weight in recall (truncation, confidence, the
dependency question, contradiction warnings, the redundancy skip, supersession)
and in the write path's ordering and receipts. The transport, forwarding and
argument-validation claims rest on tests and code.

## Contradicted claims

Every contradiction but one was the page being wrong while the code (and the
model, where one exists) agree, so the page was fixed. One (T-69) is the code
giving a less exact message than the page describes; the page is unchanged and
an issue is drafted in `formal/claims/mcp-issue-drafts.md`. One fix (T-64b) also
has an issue draft, because it is not clear the current behaviour is intended.

The independent review found that some first fixes were themselves wrong or
incomplete (T-13, T-71, D-60, S-98b, S-147, S-161), and that two sibling pages
repeated T-21 and D-14. Those are corrected, and the resolutions below say so.
It also found page sentences that were not rows of their own, fixed on
2026-11-22: parameter errors are tool results (rmcp 3.1.2); a Canonical
concept's reasons line; possibly superseded on a pulled-in contradicting
concept; name keys do not stem identifier-like words; `dropped` and
`write_queue_dropped_closed` also cover a lost lease; `replay_blocked` `other`
also covers store and configuration errors; "admitted", not "acked", where the
Terms table says so; and the `configuration error` row as an example, not a
list.

| id | line | what differs | resolution |
|---|---|---|---|
| T-13 | 23 | A second stdio serve still refuses for any holder it cannot forward to (CLI, other host, unreachable, endpoint not ours) unless the lease lapses within about 15 s (`waiting_fits`), at once when it can derive no endpoint, and over HTTP it can refuse. | Doc fixed. The first fix named a 20 s window and only three holder kinds; corrected after review. |
| T-19a | 33 | A call already inside the holder when it dies is told its outcome is unknown, not that nothing was read or written; both are JSON-RPC errors. | Doc fixed. |
| T-21 | 36 | A second HTTP serve refuses only when it pins just the held session; one pinning several sessions or attaching on demand starts and answers `503` for the held one. | Doc fixed, and the same claim in `end-to-end.mdx` and `cli.mdx` (both copies). |
| T-26 | 47 | The 104-byte socket address includes the NUL, so the path may be at most 103 bytes. | Doc fixed. |
| T-38 | 88 | `lambo_derive_image` also accepts `event_time`. | Doc fixed. |
| T-47 | 95 | `image.data` may be 2,796,204 characters; the text cap is 16 KiB (16,384 bytes). | Doc fixed. |
| T-53 | 103 | Homoglyphs look identical but are two concepts; only the listed characters are folded. | Doc fixed. |
| T-62 | 125 | Unknown tools, a `tools/call` whose `arguments` is `null` or not an object, oversized requests, forwarding failures and HTTP refusals are protocol or HTTP errors, not tool results. | Doc fixed. |
| T-64b | 129 | A value of the wrong type gets serde's type error, which does not name the field. | Doc fixed; issue drafted (intent unclear), to fold into #332. |
| T-69 | 134 | `check_size` runs before the one-line check, so `\r`, NUL and other controls get the generic message, which says tab and newline are allowed. | Doc kept; issue drafted (code bug, or intent unclear). |
| T-71 | 136 | A release refusal names the holder but no expiry. | Doc fixed. The first fix also dropped "and that nothing was reserved or released", which both refusals say (`src/mcp/server/tools/reserve.rs:71`, `:84`); restored after review. |
| T-77 | 142 | A layered call whose credential cannot read a layer can also answer `configuration error`. | Doc fixed ("Only" removed). |
| T-79 | 147 | The image tool is listed on the embedder's image modality or client vectors alone, and can still refuse every call. | Doc fixed. |
| R-03 | 153 | The recent-interactions leg is missing from the list of legs. | Doc fixed. |
| R-05 | 153 | Concepts keep an embedding only under `hybrid` on a store with vector search. | Doc fixed. |
| R-09 | 160 | Every store row omits the recent-interactions leg. | Doc fixed. |
| R-11 | 164 | The Qwen3 Embedding 4B contracts default to reciprocal rank fusion; a named concept's keyword leg is `max(BM25, 1.0)`, not raw. | Doc fixed. |
| R-48 | 209 | "Not left empty" holds only when the marker fits the budget (`fitBlocks_context_ne_nil`). | Doc fixed. |
| R-50 | 209 | The label and warning lines are kept only when that form fits. | Doc fixed. |
| Q-44 | 236 | Removing the contradicting concept drops the warning; the id-only line is unreachable in production. | Doc fixed. |
| Q-50b | 240 | Beside a Canonical or Venerable hit the contradicting concept always carries `companion_of` and holds no slot. | Doc fixed; the matching Rust comment (`companion_of` in `src/recall/detail.rs`) is fixed on this branch too. |
| Q-57 | 242 | The layer prefix is only in `warnings`, not in the context block. | Doc fixed. |
| Q-60 | 244 | A pulled-in contradicting concept still shows its non-hot-list lines. | Doc fixed. |
| Q-83 | 260 | Same as Q-57, for the rests-on line. | Doc fixed. |
| Q-119 | 287 | `possibly_superseded_by` is also absent when the newer concept is not in the result. | Doc fixed. |
| D-05 | 372 | Name normalisation also drops stopwords and invisible characters, folds separators, and splits camelCase (`Canonical.lean` `key_stop_segment`, `key_sep_alike`, `camel_not_lower`). | Doc fixed. |
| D-14 | 376 | Content references match by canonical key, not exactly. | Doc fixed, here and in the `lambo_derive` arguments table, and in `cli.mdx` (`--depends-on`, `--against`; both copies). |
| D-32 | 385 | The `against` list of reference forms omits durable names; content matches by canonical key. | Doc fixed. |
| D-59 | 401 | The piggyback block is headed `write receipts (your earlier writes, now settled):`, at most 8 per response. | Doc fixed. |
| D-60 | 401 | Settled receipts are not fetchable at any time; they expire (`Receipts.lean` `expire_drops_only_old`). | Doc fixed. The first fix said "at least 300 seconds", which eviction can cut short; corrected after review. |
| D-64b | 405 | Across a restart a new write can apply before an owed one (`src/writeq/replay.rs`, `spawn_replay`). | Doc fixed. |
| D-83a | 417 | The embedder is needed only on a store with vector search. | Doc fixed. |
| D-83b | 417 | Same condition. | Doc fixed. |
| D-102 | 417 | The "only" list of `failed` causes omits lookup timeouts, undecodable intents, a lost lease and other in-session errors; at replay a configuration error leaves the write owed (`sessionWide_stops` in `Drain/History.lean`, the replay before #294; now: `stepQ_sessionWide` in `Drain/Spec/Replay.lean`: the step stops, and the loop's stop arm leaves the write owed). | Doc fixed. |
| D-143 | 552 | The MCP library's serde errors quote a wrongly typed value back to the caller. | Doc fixed. |
| D-147b | 562 | Same as D-64b, for actions. | Doc fixed (one sentence covers both). |
| S-13 | 616 | A Canonical concept's line has no `-> <next>`; the reasons can be a line saying every gate holds. | Doc fixed. |
| S-58 | 658 | An unrelated session gets `restart_lost`, not `forbidden`. | Doc fixed. |
| S-62b | 659 | A wait refused by the wait caps, or for a layer that is down, also answers `pending` at once. | Doc fixed. |
| S-63 | 659 | The 16 and 8 wait caps are per session, not per server. | Doc fixed. |
| S-67 | 661 | A degraded, fenced or erased session's lag keeps growing while idle. | Doc fixed. |
| S-97 | 682 | `dropped` also covers the payload cap, a held lane, and a closing session or a lost lease. | Doc fixed, and the `ReceiptAnswer::Dropped` comment in `src/writeq/receipts.rs`. |
| S-98b | 683 | Retention runs from settling; unsettled receipts never expire (`Receipts.lean` `expire_keeps_unsettled`, `evict_keeps_unsettled`). | Doc fixed; same correction as D-60. |
| S-102b | 687 | Same as S-58. | Doc fixed. |
| S-104 | 689 | The key list omits `write_queue_replay_blocked`. | Doc fixed; the `image_config` value is now documented too. |
| S-105 | 691 | Only admitted writes get an intent; a `dropped` write is acked with none. | Doc fixed. |
| S-108 | 691 | The 1024 bound is per session, not per server. | Doc fixed. |
| S-115 | 695 | No *acked* write is lost is false for `dropped` acks; it holds for admitted writes (`shutdown_exactly_one` in `Drain/Spec/Close.lean` with `Flush/Loop.lean` `no_silent_loss_fixed`). | Doc fixed. |
| S-134a | 700 | The replay does not always go on past a transient embedder answer: the third in a row, counted across agents and into the retry pass, with no applied write or embedder refusal between, stops it as `embedder`, and the retry pass does not run (`src/writeq/replay.rs:547-566`; `stepQ`'s `sickThreshold` arm in `Drain/Spec/Replay.lean`). | Doc fixed. Found in the #373 review. |
| S-145 | 737 | The layered text is appended to the same paragraph. | Doc fixed. |
| S-146 | 755 | The schemas do not publish the per-call counts. | Doc fixed. |
| S-147 | 759 | `image.data` may be longer than 16 KiB (2,796,204 characters); `image_id` and the caption are shorter. | Doc fixed. The first fix excepted `image_id` and the caption from the 16 KiB row too; corrected after review. |
| S-161 | 773 | The receipt row is a retention window from settling, cut short by eviction once more than 4096 receipts are held; it is not a cap. | Doc fixed; same correction as D-60. |
| S-167 | 780 | Same: not every limit is a maximum. | Doc fixed. |

## Terms

The page used these terms in more than one sense, or differently from the
model or the code. The fixed page uses each in one sense.

| Term | Before | Now |
|---|---|---|
| ack, admitted, applied | "Acked" stood for both admitted writes and `dropped` ones ("no acked write is lost"); "the acknowledgement admits the write". | The ack answers every write call. An *admitted* write is one the ack did not drop; only admitted writes get an intent and survive a clean shutdown. *Applied* means in the server's graph (the receipt state), not in the store. This matches the drain model (`Drain/*.lean`), whose theorems quantify over admitted jobs. |
| `pending`, `pending_replay` | "If it is still pending" and "every intent stays pending" covered both states. | Both states are named where either can occur. |
| holder, hub | The lease-holding process was called both. | *Holder*, as in `Lease.lean`. |
| session (Lambo) and MCP session | The HTTP connection cap was "concurrently live MCP sessions". | "MCP connections (transport sessions, not Lambo sessions)". |
| server (scope of a bound) | "A server holds 16 waits", "the ceiling across every agent on the server". | Per session, which is where the code keeps the write pipeline. |
| dropped, discarded | `dropped` is a receipt state, and "dropped rather than flushed" also named dead-lettered or degraded losses. | *Dropped* is only the receipt state; flush-side losses are *discarded*. |
| ordinary | "Ordinary query" (not a dependency question), "ordinary hit" (neither Canonical nor Venerable) and "ordinary memory" (status `None`). | *General query*, as `Dispatch.lean` calls it; "a hit that is neither Canonical nor Venerable"; "status `None` (ordinary memory)", the `Canon.lean` status. |
| exact content | Used for references that actually match by canonical key. | "Content, matched by canonical key". |
| stale-citation line | A second name for the rests-on line, clashing with the hot list's Stale condition. | *Rests-on line*. |
| top hit, first block | The truncation rule was headed "top hit" but triggers on the first rendered block. | *First block*, as in `Fit.lean`. |
| scope | Also used for "applies to" in a heading. | Kept for the `scope` argument and layers only. |
| 16 KB | Meant 16,384 bytes. | 16 KiB (16,384 bytes). |
| measured baseline | The code's null median cosine. | Glossed once. |

Not changed, and worth a follow-up: "score" still means both a hit's final
score and a leg's score; "holder" is also used for the owner of a soft lock
("who holds the node"); "merged by similarity" means a new node joined by a
`Semantic` edge, not one node.

## Claims a new theorem should pin

By model. Each is a claim the page makes that today rests on a test or the code.

- **`Drain/Spec/Close.lean`:** that a held write's intent is durable once a flush takes
  it, across a restart (S-87a; `outage_holds` and `held_at_close` now pin
  S-87b and S-91); that a new serve's admissions can overtake writes owed from an earlier one (T-44,
  D-64b, as a counterexample theorem over `serveR` with live admission); the
  `image_config` block reason (S-104, S-135); that every owed row is eventually
  replayed when the embedder answers (S-120).
- **`Receipts.lean`:** the wait caps (16 per session, 8 per agent) and that a
  capped wait answers at once (S-63, S-64); receipt routing by destination, so
  that another agent or a layer-sharing session gets `forbidden` and an
  unrelated pipeline `restart_lost` (S-58, S-102).
- **`Hotlist/Recall.lean`:** that the contradicting concept beside a forced hit is
  emitted and holds no slot (`companion_emitted`; Q-46, Q-50b); the "at most
  twice `top_k`" bound for companions (Q-49); that a hit's score does not read
  its hot-list payload, so a warning moves no hit (Q-53a).
- **`Confidence.lean`:** that a traversal answer leaves `TopLegs` at its default,
  so it has no `confidence` (R-42d).
- **`Fit.lean`:** that `defaultTokenCount` gives a downward-closed fit test, so
  `context` is the longest fitting prefix (R-45b); that `ceil(b / 3.5)` in `f64`
  equals the model's `(2b + 6) / 7` for every byte count a request can carry
  (R-47a).
- **`Canonical.lean`:** that an id-shaped name (a UUID or eight hex characters)
  has no name key (D-08); the invisible-character strip, so that texts differing
  only by allowed invisible characters share a key (T-52).
- **`Conflict/Contradiction.lean`:** the rests-on rule, a hit warned when a concept it cites
  directly is contradicted (Q-71 to Q-85); that `contradictionAt` is unchanged
  by the target's status (Q-33).
- **`Gc.lean`:** `contradictsPromoted` derived from the edges and statuses
  rather than taken as an input (Q-63); that a concept contradicting a
  Venerable or Canonical one stays protected after the warning lapses (Q-64).
- **`Canon.lean`:** that a full Canonical budget evaluates no Stage 3 window,
  not only that it promotes nobody (S-17b).
- **`Cite.lean`:** the refusal step, so that a batch citing and contradicting
  one concept is refused, not only that a batch passing the check does neither
  (D-33).
- **`Reserve.lean`:** that reservations are empty after a restart (S-08).
- **`Flush/Loop.lean`:** the flush-lag bound (S-67, S-68, S-72); the model has no
  clock.
- **`Supersession/Suspected.lean`:** the cosine threshold and the repository-scope
  condition for a suspected pair (Q-105b).
- **New models:** the local endpoint's forwarding and socket rules (T-13, T-22
  to T-30); that one `lambo serve` process is one lease holder, so the store's
  exclusion is the process's (T-02); dependency-question anchor resolution
  (Q-06 to Q-20), which `Dispatch.lean` takes as an input.

## Re-verify on an rmcp bump (#352)

The reference relies on these rmcp behaviors. Rechecked against the 3.17.0
source when the pin moved from 3.11.0 (the first three are unchanged, the
fourth changed and the page was corrected; the last is relied on by code
comments, not by the reference). Check each again when rmcp is upgraded.

- Errors table, first row: "a value of the wrong type is described by its
  type, not by its field" (T-64b). rmcp passes the arguments to a plain
  `serde_json::from_value` (`src/handler/server/tool.rs`, the `Parameters` extractor).
  3.17.0 has no hook on that error; the `serde_path_to_error` it gained in
  3.14 decodes a client's responses only.
- `lambo_derive_image`, *Lambo's refusals never repeat your payload*: "that
  error quotes the value back to the caller" (D-143). Same serde path.
- Errors intro: "Parameter errors are tool results too." rmcp turns an
  argument deserialization failure into an `isError` result
  (`into_tool_argument_error` in `src/handler/server/router/tool.rs`). An
  unknown tool stays a JSON-RPC error ("tool not found", T-62), and so does
  an `arguments` that is `null` or not an object, which never reaches that
  extractor (the first bullet of the next list).
- `lambo_derive_image` intro: "the MCP library logs every request it receives at
  trace level" and "At debug level it logs a request's id and method only,
  except that over stdio, and on the session endpoint, a line it cannot read
  as an MCP message is logged whole" (D-131b). The dispatcher in
  `src/service.rs` logs the id and method at debug ("received request") and
  `?request` at trace ("received request payload"); up to 3.12 it logged
  `?request` at debug. The whole line is `try_parse_with_compatibility` in
  `src/transport/async_rw.rs` ("Failed to parse message").
- Not in the reference, but in the docs of `src/mcp/serve/frames.rs` and
  `src/mcp/proxy/framing.rs`: over stdio and the session endpoint, a last line
  that end of input cuts off before its newline is dropped unanswered
  (`read_line` in `src/transport/async_rw.rs`; 3.1.2 used `read_until` and
  parsed it, 3.11.0 already dropped it). Test:
  `an_unterminated_last_line_is_not_answered` in
  `src/mcp/serve/tests/frames.rs`.

rmcp answers of its own that changed between 3.11.0 and 3.17.0, as found by
reading the source diff. A client can see each one, and a page that describes
one must match. The reference covers two of them: the Errors intro lists the
failures that are not tool results, and was extended for the first bullet, and
`docs/reference/config.mdx` now says when an idle MCP session is closed. The
behavior since 3.17.0 is pinned by
`rmcp_still_answers_as_the_claims_ledger_says` in
`src/mcp/serve/tests/transport.rs` unless a bullet names another test; what
3.11.0 did was read, not run.

- A `tools/call` whose `params` rmcp cannot read is a JSON-RPC error, `-32602`
  "invalid parameters for tools/call" (`validate_peer_request` in
  `src/service/server.rs`): a missing `params` or `name`, an `arguments` that
  is not an object, or a `null` `arguments`, `inputResponses` or
  `requestState`. A `null` used to count as absent, so the tool ran (with a
  `null` `arguments`, to its own missing-field result). The other shapes
  reached the default `on_custom_request`, which answered `-32601` with the
  method as the message.
- A `tools/list` that carries a `cursor` is a JSON-RPC error, `-32602` (the
  list is one page, `reject_cursor`). The cursor used to be ignored. Test:
  `an_early_notification_is_dropped_and_a_list_cursor_is_refused` in
  `src/mcp/serve/tests/frames.rs`.
- Over HTTP, a body that is not a JSON-RPC message is `400` with a JSON-RPC
  error body (`-32700` when it is not JSON, `-32600` otherwise); it was `415`
  with a text body. A `DELETE` naming a session rmcp does not hold is `404`;
  it was `202`. A request that carries `Mcp-Session-Id` or
  `MCP-Protocol-Version` twice is `400` from rmcp
  (`reject_duplicate_singleton_headers`). `lambo serve` answers `404` instead
  when the first `Mcp-Session-Id` is readable but is not an MCP session the
  caller opened: `serve_owned` in `src/mcp/serve/transport.rs` replaces the
  whole header with one unknown id before rmcp sees it.
- Over HTTP, a `GET` with `Last-Event-ID` replays the events after the one
  named (`EventId::next_index` in
  `src/transport/streamable_http_server/session/local.rs`); the named event
  used to be replayed too. The stream of an answered request can be resumed
  until `SessionConfig::completed_cache_ttl` (60 seconds) after the answer;
  it used to be forgotten with the answer, and resuming it gave an empty
  stream.
- Over HTTP, the five-minute idle close of an MCP session no longer applies
  while a client is connected to the session's `GET` stream or to the stream
  of an unanswered request (`SessionConfig::keep_alive` in
  `src/transport/streamable_http_server/session/local.rs`). Such a session
  holds its place under `--max-sessions` until the client disconnects or
  sends `DELETE`. `docs/reference/config.mdx`, "Concurrent sessions", states
  this. Test:
  `an_mcp_session_outlives_the_idle_close_only_while_a_client_listens` in
  `src/mcp/serve/tests/transport.rs` (the `GET` stream; the unanswered
  request is read from source).
- On stdio and the session endpoint, a notification that arrives before
  `initialize` is dropped and the server keeps waiting; it used to end the
  connection (`ExpectedInitializeRequest`). Test: the `frames.rs` one above.

## Claims table

Line numbers are at commit `8cede2ae`. The `section` column names the heading
the claim sits under in the current page, and the bold lead-in under it where
there is one, so a writer can find the claim after the fixes moved the lines.
The S ids were renumbered in page order on 2026-11-22; the other ranges were
already in order.

### Intro and transports

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| T-01 | 6 | (page intro) | "plus `lambo_derive_image` when image embedding or client vectors are enabled (nine tools in total)" | TESTED | `the_router_publishes_exactly_the_eight_core_tools`, `the_image_tool_is_listed_only_where_it_can_work` in `src/mcp/server/tests/schemas.rs`; `src/mcp/server.rs:image_tool_listed` | Text-only deployments list eight. |
| T-02 | 6 | (page intro) | "A running `lambo serve --session <id>` process is the single writer for that session" | TESTED | `a_second_process_on_one_session_is_refused_by_the_lease` in `tests/serve_single_writer_lease.rs`; related `acquire_refused_while_live`, `stale_token_refused`, `holder_token_permitted` in `Lease.lean` | The theorems prove store-level exclusion and fencing (atomic upsert, integer time from the store, no tombstone, no first acquire). That one `lambo serve` process is one lease holder is code in `src/mcp/serve/roles.rs:resolve_role`, so the claim rests on the test. A forwarding serve writes nothing; one HTTP serve may write several sessions. |
| T-03 | 10 | Transports | "Lambo serves over stdio by default, and over HTTP when you ask for it." | CODE-ONLY | `src/main.rs:Commands::Serve` (`transport` default `"stdio"`) | Could pin: clap parse test of `lambo serve --session s`. |
| T-04 | 12 | Transports | "Works with any MCP client through the standard `mcpServers` configuration." | NOT CHECKABLE | none | Third-party client behaviour. |
| T-05 | 13 | Transports | "Streamable HTTP on port `7700`, bound to `127.0.0.1`. Change them with `--port` and `--bind`." | CODE-ONLY | `src/main.rs:Commands::Serve` (`default_value_t = 7700`, `default_value = "127.0.0.1"`); `src/mcp/serve.rs:ServeOptions::new` | Could pin: clap defaults test. |
| T-06 | 15 | Transports | "On loopback the HTTP transport is unauthenticated by default." | TESTED | `loopback_and_stdio_do_not_require_a_token`, `an_unauthenticated_server_still_serves_loopback` in `src/mcp/serve/tests/http_guards.rs`; `src/mcp/serve/http_guards.rs:authorize_bind` | Could pin: general theorem over `serveStartRefused` in `Resolve/Serve.lean`. |
| T-07 | 15 | Transports | "Binding anywhere else fails closed and requires a credential: a bearer token (`--auth-token` or `LAMBO_AUTH_TOKEN`) or a `[[serve.credential]]`." | TESTED | `a_non_loopback_bind_without_a_token_refuses_to_start` in `src/mcp/serve/tests/http_guards.rs`; `serve_refuses_an_unauthenticated_non_loopback_bind` in `src/mcp/serve/tests/refuses_to_start.rs`; `preflight_ok_start_allowed` and `exposed_bind_refused_before_build` in `Resolve/Serve.lean`; `an_exposed_bind_without_a_credential_is_refused_before_any_backend` in `tests/serve_bind_preflight.rs` | Since #316 the refusal is `serve_preflight`'s, exit 2, before any backend is built: no plan preflight passes has a non-loopback HTTP bind without a credential (general), and `serve` and `serve-web` both exit 2 on one (instance). |
| T-08 | 15 | Transports | "It also applies a rate limit per credential" | TESTED | `each_credential_has_its_own_rate_bucket`, `one_credential_flooding_does_not_rate_limit_another` in `src/mcp/serve/tests/http_guards.rs` | Default 50 rps, burst 2x; `--rate-limit-rps 0` disables it. Could pin: new model of `CredentialRates`. |
| T-09 | 15 | Transports | "a ceiling on concurrently live MCP sessions" | TESTED | `the_thirty_third_session_is_refused_honestly`, `a_concurrent_initialize_cannot_overshoot_the_cap` in `src/mcp/serve/tests/http_guards.rs` | Default 32 (`DEFAULT_MAX_SESSIONS`), split per credential. Could pin: new model of `Openings`. |
| T-10 | 15 | Transports | "and a request-body limit" | TESTED | `an_oversized_request_body_is_refused_before_the_service`, `an_oversized_chunked_body_is_refused_before_the_service` in `src/mcp/serve/tests/http_guards.rs` | 4 MiB (`MAX_HTTP_BODY_BYTES`). |
| T-11 | 15 | Transports | "One HTTP serve can also hold several sessions, each at its own URL, `/mcp/s/<session>`; `/mcp` serves the default one." | TESTED | `one_hub_serves_two_pinned_sessions_fenced_proxied_and_released` in `tests/serve_multi_session.rs`; routes in `src/mcp/serve/transport.rs` | `Registry/Step.lean` models attach bookkeeping, not routing. |
| T-12 | 18 | Transports | "once you do, every request must carry `Authorization: Bearer <token>`." | TESTED | `an_unauthenticated_request_is_refused_before_the_session`, `auth_is_checked_before_the_rate_limit_and_the_cap` in `src/mcp/serve/tests/http_guards.rs` |  |

### More than one client on one machine

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| T-13 | 23 | More than one client on one machine | "Starting a second `lambo serve` for the same session no longer fails." | CONTRADICTED | `src/mcp/serve/roles.rs:resolve_role`, `src/mcp/serve/roles.rs:waiting_fits`; `src/mcp/proxy/dialing.rs:NotProxyable` | A second stdio serve that cannot forward to the holder (a CLI writer, a holder on another host, an unreachable holder, an endpoint name that is not ours, an unsafe directory) waits only while `lapses_in + 5 s <= budget left` of the 20 s election budget, so the lease must lapse within about 15 s. It refuses at once when it can derive no endpoint, and over HTTP it can refuse. |
| T-14 | 23 | More than one client on one machine | "The first process to start holds the session and becomes the hub; later ones connect to it over a local socket" | TESTED | `two_clients_over_stdio_both_work_through_one_hub` in `tests/serve_proxy_multi_client.rs` | "First to start" means first to win the lease. |
| T-15 | 25 | More than one client on one machine | "each client gets full read, full write, and read-your-writes on request against one graph" | TESTED | `two_clients_over_stdio_both_work_through_one_hub` in `tests/serve_proxy_multi_client.rs` |  |
| T-16 | 28 | More than one client on one machine | "waiting on that receipt works through the hop exactly as it does in the hub" | TESTED | `two_clients_over_stdio_both_work_through_one_hub` in `tests/serve_proxy_multi_client.rs` (receipt waited on through the proxy reads `applied`) |  |
| T-17 | 29 | More than one client on one machine | "There is nothing to configure" | CODE-ONLY | `src/mcp/endpoint.rs:SessionEndpoint::resolve_in`, `src/mcp/endpoint.rs:store_is_shareable` | Needs a store a second process can open (not memory or in-memory SQLite) on the same host. Could pin: assert in `serve_proxy_multi_client.rs` that no endpoint setting is passed. |
| T-18 | 32 | More than one client on one machine | "Writes still happen in the holder, so `lambo_stats` reports the holder's process" | CODE-ONLY | byte-pipe forwarding in `src/mcp/proxy.rs` | Could pin: assert holder uptime or agent in stats read through a proxy in `serve_proxy_multi_client.rs`. |
| T-19a | 33 | More than one client on one machine | "if the holder dies, forwarded calls return a clear error saying nothing was read or written" | CONTRADICTED | `src/mcp/proxy/disconnect.rs:HUB_LOST_MESSAGE`; `a_call_in_flight_when_the_holder_dies_is_answered_rather_than_lost` in `tests/serve_proxy_multi_client.rs` | A call already with the holder gets "outcome is UNKNOWN" (code -32002); both cases are JSON-RPC errors, not tool results. |
| T-19b | 34 | More than one client on one machine | "memory returns once a `lambo serve` holds the session again" | TESTED | `a_dead_holder_leaves_the_proxy_honest_and_the_lease_unclaimed` in `tests/serve_proxy_multi_client.rs` (asserts "Do not block on memory" and recovery onto a new holder) |  |
| T-20 | 35 | More than one client on one machine | "Forwarding is local-only and applies to the stdio transport" | TESTED | `a_holder_on_another_host_is_not_proxyable` in `src/mcp/proxy/tests/proxyable.rs`; `a_second_process_on_one_session_is_refused_by_the_lease` in `tests/serve_single_writer_lease.rs` (HTTP loser does not forward) |  |
| T-21 | 36 | More than one client on one machine | "a second `--transport http` serve on a held session still refuses to start, and says which process holds it" | CONTRADICTED | `src/mcp/serve/registry.rs:LeaseLossPolicy::for_scope`, `src/mcp/serve/registry.rs:mark_held`; `one_hub_serves_two_pinned_sessions_fenced_proxied_and_released` in `tests/serve_multi_session.rs` | True only for one pinned session with no on-demand attach; otherwise the second serve starts, answers 503 for the held session and retries it. |
| T-22 | 39 | More than one client on one machine | "`$XDG_RUNTIME_DIR/lambo` if that variable is set, otherwise `/tmp/lambo-<uid>`. Those are the only two" | TESTED | `the_shared_endpoint_directory_is_per_uid`, `what_a_client_does_to_tmpdir_cannot_move_the_endpoint` in `src/mcp/endpoint/tests.rs` | "Set" means set and non-empty after trimming `/`; `<uid>` is the effective uid. The TMPDIR test is tautological. |
| T-23 | 43 | More than one client on one machine | "The directory must be mode 700 and owned by you" | TESTED | `a_symlinked_endpoint_directory_is_refused_rather_than_followed`, `a_world_writable_endpoint_directory_is_refused` in `src/mcp/endpoint/tests.rs`; `src/mcp/endpoint.rs:assert_private_dir` | Actual rule: no group or other bits (0500 passes), owner is the euid, not a symlink. The ownership check has no test (needs root). Could pin: a root-only test for ownership. |
| T-24 | 43 | More than one client on one machine | "`lambo serve` creates it that way and refuses both to bind into and to forward into one that is not" | CODE-ONLY | `src/mcp/endpoint.rs:SessionEndpoint::bind` (`DirBuilder` mode 0o700); `src/mcp/proxy/dialing.rs:dial_dir` | Could pin: a dial-side refusal test in `src/mcp/proxy/tests/dialing.rs`. |
| T-25 | 46 | More than one client on one machine | "If you see that refusal, remove the directory or point `XDG_RUNTIME_DIR` at one you own." | CODE-ONLY | `src/mcp/endpoint.rs:assert_private_dir` messages | Could pin: assert message text in `src/mcp/endpoint/tests.rs`. |
| T-26 | 47 | More than one client on one machine | "the limit is 104 bytes for the whole path" | CONTRADICTED | `src/mcp/endpoint.rs:SUN_PATH_MAX`, `src/mcp/endpoint.rs:SessionEndpoint::resolve_in` (`len + 1 > SUN_PATH_MAX`) | 104 bytes includes the NUL terminator, so the path may be at most 103 bytes. |
| T-27 | 48 | More than one client on one machine | "a serve on such a machine still serves its own client normally and logs the reason, and only the forwarding stops working" | TESTED | `a_base_directory_too_long_for_a_socket_still_serves_its_own_client` in `tests/serve_proxy_multi_client.rs`; `src/mcp/endpoint.rs:SessionEndpoint::for_store` |  |
| T-28 | 52 | More than one client on one machine | "forwards to wherever the holder actually published, and refuses only when the *name* differs" | TESTED | `a_holder_reachable_only_at_its_own_directory_is_still_forwarded_to` in `tests/serve_proxy_multi_client.rs`; `a_holder_publishing_the_same_address_in_another_directory_is_proxyable`, `a_holder_publishing_a_different_address_name_is_not_proxyable` in `src/mcp/proxy/tests/proxyable.rs` | "Only" holds for the directory question; it also refuses another host, no endpoint, a relative path and a non-private directory. |
| T-29 | 56 | More than one client on one machine | "Deleting it while a holder is running makes that holder unreachable to other clients until it restarts" | CODE-ONLY | no rebind path in `src/mcp` (endpoint bound once in `src/mcp/serve.rs`) | "No data is at risk" is an argument, not checked. Could pin: integration test that deletes the socket and dials. |
| T-30 | 58 | More than one client on one machine | "Deleting one left behind by a crashed process is always safe; so is leaving it, because the next holder clears it under the session lease." | CODE-ONLY | `src/mcp/endpoint.rs:SessionEndpoint::bind` (unlink on `AddrInUse` after the lease is won); related test `a_superseded_holders_exit_does_not_unlink_the_live_holders_socket` in `src/mcp/endpoint/tests.rs` | Could pin: test binding over a stale socket file, or a new endpoint model alongside `Lease.lean`. |

### HTTP for a machine with several independent clients

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| T-31 | 63 | HTTP for a machine with several independent clients | "it is the right one for a single orchestrator and its subagents" | NOT CHECKABLE | none | Depends on how a client runs subagents. |
| T-32 | 67 | HTTP for a machine with several independent clients | "so a single process owns the session as its writer rather than each client spawning its own stdio `serve` that then has to proxy to the holder" | CODE-ONLY | `src/mcp/serve/roles.rs:resolve_role` | Could pin: covered in part by `two_clients_over_stdio_both_work_through_one_hub`. |
| T-33 | 70 | HTTP for a machine with several independent clients | "The reason for the switch is single-writer, not subagents" | NOT CHECKABLE | none | Rationale; the stdio hub is also a single writer. |
| T-34 | 78 | HTTP for a machine with several independent clients | "a layer that still holds `command` beside the new `url` is rejected even when the endpoint itself responds" | NOT CHECKABLE | none | Third-party client behaviour. |

### What every tool expects

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| T-35 | 85 | What every tool expects | "Every tool takes an `agent_id`" | TESTED | `every_tool_schema_is_an_object_requiring_agent_id` in `src/mcp/server/tests/schemas.rs` |  |
| T-36a | 85 | What every tool expects | "every tool rejects any argument it does not define, so a typo fails rather than being ignored" | TESTED | `unknown_fields_are_refused_by_every_params_struct` in `src/mcp/server/tests/schemas.rs` (Derive, Recall, RecordAction, Reserve, DeriveImage, nested types); `mcp_stdio_publishes_the_spec_tools_and_the_image_tool_and_refuses_a_client_timestamp` in `tests/binary_parity.rs` | Five of nine params types tested. Could pin: see T-36b. |
| T-36b | 85 | What every tool expects | "every tool rejects any argument it does not define, so a typo fails rather than being ignored" | CODE-ONLY | `#[serde(deny_unknown_fields)]` on `InspectParams`, `SaintsParams`, `StaleParams`, `StatsParams` in `src/mcp/server/params.rs` | Could pin: extend `unknown_fields_are_refused_by_every_params_struct` to these four. |
| T-37 | 88 | What every tool expects | "Do not send `created_at` or another client flush timestamp. Lambo stamps flush time itself." | TESTED | `f18_no_tool_schema_accepts_a_client_timestamp`, `unknown_fields_are_refused_by_every_params_struct` in `src/mcp/server/tests/schemas.rs` |  |
| T-38 | 88 | What every tool expects | "Only `lambo_derive` and `lambo_record_action` accept optional `event_time`" | CONTRADICTED | `src/mcp/server/params.rs:DeriveImageParams` (`event_time`); `write_tool_schemas_document_optional_rfc3339_event_time` in `src/mcp/server/tests/schemas.rs` | `lambo_derive_image` also accepts `event_time`. |
| T-39 | 88 | What every tool expects | "an RFC3339 historical about-time, such as a commit or document date" | TESTED | `unknown_fields_are_refused_by_every_params_struct` (`"not-rfc3339"` refused), `write_tool_schemas_document_optional_rfc3339_event_time` in `src/mcp/server/tests/schemas.rs` |  |
| T-39b | 88 | What every tool expects | "one outside that range is refused with an error that names the limit it is past" | TESTED | `event_time_accepts_and_refuses_like_the_lenient_reader` in `src/mcp/server/tests/timestamps.rs`; `an_instant_outside_the_range_is_refused_as_input_and_clamped_as_stored` in `src/time.rs` | Added 2026-12-23 (#362); the sentence is not in the page at `8cede2ae`, so `line` is that of the note it sits in. The range is `-009999-01-02T01:59:59Z` to `9999-12-30T22:00:00.999999999Z`. The schema description of `event_time` still ends "No additional date-range bounds are applied." |
| T-39c | 88 | What every tool expects | "A second written `:60` is read as `:59`, since Lambo keeps no leap second." | TESTED | `a_leap_second_is_read_as_second_59` in `src/time.rs`; `event_time_accepts_and_refuses_like_the_lenient_reader` in `src/mcp/server/tests/timestamps.rs` | Added 2026-12-23 (#362), as T-39b. |
| T-39d | 88 | What every tool expects | "a write with an earlier `event_time` is acknowledged and then refused when it is flushed, so it is not stored" | CODE-ONLY | `src/store/pg/timestamptz.rs:to_pg_micros` (sends the value unchecked); `src/store/error.rs:classify_sqlstate` (class 22 is a rejected value, so the batch is dead-lettered) | Added 2026-12-23 (#362), as T-39b. The earliest date is pinned by `values_past_the_range_are_read_and_the_tombstone_is_unchanged` in `src/store/pg/timestamptz.rs` and the class of 22008 (datetime overflow) by `per_adapter_tables` in `src/store/error.rs`; the refusal itself is the server's and has not been run live. |
| T-40 | 88 | What every tool expects | "Other timestamp arguments are refused by name." | TESTED | `mcp_stdio_publishes_the_spec_tools_and_the_image_tool_and_refuses_a_client_timestamp` in `tests/binary_parity.rs` (asserts "unknown field" and "timestamp") |  |
| T-41a | 91 | What every tool expects | "return once your input is validated and ordered, carrying a receipt id in the ack" | TESTED | `every_write_ack_carries_a_receipt_and_claims_nothing_about_the_write` in `src/mcp/server/tests/receipts.rs` (`lambo_derive`, `lambo_record_action`) | Could pin: see T-41b. |
| T-41b | 91 | What every tool expects | "return once your input is validated and ordered, carrying a receipt id in the ack" | CODE-ONLY | `src/mcp/server/tools/derive_image.rs` ack; acked in `tests/binary_parity.rs` without a receipt assertion | Covers `lambo_derive_image`. Could pin: add it to `every_write_ack_carries_a_receipt_and_claims_nothing_about_the_write`. |
| T-42 | 91 | What every tool expects | "sequential writes from one agent to the same session apply in submission order" | PROVEN | `lane_fifo` in `Receipts.lean`; `runW_ord` in `Drain/Spec/Worker.lean` | No concurrency; each worker step atomic; one lane per agent. |
| T-43a | 91 | What every tool expects | "a write the outage leaves unapplied holds your later writes to that server behind it" | PROVEN | `runW_ord` in `Drain/Spec/Worker.lean`; code `src/writeq/execution.rs` held path, `src/writeq/admission.rs:Lanes::held` | Settled then held writes equal admission order per agent. No concurrency. The hold also starts at the slow-lookup limit, which the doc does not say. |
| T-43b | 91 | What every tool expects | "all answering `pending_replay`" | CODE-ONLY | `src/writeq/receipts.rs:hold_one`; `src/writeq/execution.rs` (held write answers `pending_replay`) | `Receipts.lean` header says `hold_one` is not modelled. A write admitted but not yet taken answers `pending` briefly. Could pin: add the receipt answer to `Drain/Spec/Worker.lean`'s `stepW`. |
| T-43c | 91 | What every tool expects | "the server retries them in the background" | CODE-ONLY | `src/writeq/execution.rs:held_retry_backoff`; enabledness in `retry_settles_head` in `Drain/Spec/Worker.lean` | The theorem shows a retry is always available, not that the timer fires. A write that never embeds holds the agent until a restart. Could pin: a pipeline test that waits out the backoff. |
| T-44 | 91 | What every tool expects | "It does not hold across a restart: what you send the next server can apply before writes the previous one left owed" | CODE-ONLY | `src/writeq/replay.rs:spawn_replay` (`tokio::spawn`: the replay does not pass through admission, and admission does not wait for it) | `sessionW_then_serve_order` in `Drain/Spec/Worker.lean` covers only the old process's writes. Could pin: a counterexample theorem adding live admission to `serveR` in `Drain/Spec/Worker.lean`. |
| T-45a | 91 | What every tool expects | "pass that receipt to [`lambo_stats`](#lambo_stats) with `wait_ms` and confirm `receipt.state` is `applied` or `applied_after_restart`" | TESTED | `waiting_on_a_receipt_through_lambo_stats_restores_read_your_writes` in `src/mcp/server/tests/receipts.rs` |  |
| T-45b | 91 | What every tool expects | "retry waiting if it returns `pending` or `pending_replay`" | PROVEN | `only_two_unsettled`, `settleAll_fixed` in `Receipts.lean` | Read as: these two are the only answers that can still change. `only_two_unsettled` states exactly that, and `settleAll_fixed` that the rest never change; the advice to wait again is guidance on top. `Answer` mirrors `ReceiptAnswer`. |
| T-45c | 91 | What every tool expects | "do not assume the write is visible on unsuccessful or non-applied outcomes" | CODE-ONLY | `src/writeq/receipts.rs:ReceiptAnswer::tag` (12 tags match the doc's list); `Answer` in `Receipts.lean` has the same 12 | Visibility per state is not modelled. Could pin: a test per terminal state asserting recall does not see the write. |
| T-46 | 91 | What every tool expects | "for example if the wait timed out or wait slots were saturated" | CODE-ONLY | `src/writeq/receipts.rs` (`wait_slots.try_acquire_owned`) | Could pin: test that saturates the wait slots. |

### What Lambo accepts in text

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| T-47 | 95 | What Lambo accepts in text | "Any string you send is limited to 16 KB." | CONTRADICTED | `src/surface/image.rs:MAX_IMAGE_B64_LEN`; `src/mcp/server/tools/derive_image.rs` (no `check_size` on `image.data`) | `image.data` may be 2,796,204 characters; the text cap is 16,384 bytes (16 KiB). |
| T-48 | 95 | What Lambo accepts in text | "In both cases it names the offending codepoint and never echoes the raw byte back to you." | TESTED | `control_char_is_refused_by_codepoint`, `invisible_format_characters_are_refused_by_codepoint` in `src/surface/validate.rs`; `control_characters_are_refused_but_tab_and_newline_are_allowed` in `src/mcp/server/tests/errors.rs` | Only for these two refusals; serde errors can quote caller values. |
| T-49 | 97 | What Lambo accepts in text | "Tab and newline are the only ones you may send. Every other control character is refused" | TESTED | `tab_and_newline_are_allowed`, `control_char_is_refused_by_codepoint` in `src/surface/validate.rs`; `control_characters_are_refused_but_tab_and_newline_are_allowed` in `src/mcp/server/tests/errors.rs` | `\r` is refused, so CRLF text fails. |
| T-50 | 98 | What Lambo accepts in text | "Lambo refuses bidi overrides such as `U+202E`, the zero-width family such as `U+200B`, blank-rendering fillers such as `U+3164`, the byte order mark, and tag characters." | TESTED | `invisible_format_characters_are_refused_by_codepoint` in `src/surface/validate.rs`; `src/graph/canonical.rs:INVISIBLE_RANGES` | The refused table is wider (soft hyphen, LRM/RLM, word joiner, braille blank). |
| T-51 | 100 | What Lambo accepts in text | "The zero-width joiner and non-joiner, the variation selectors, and the combining grapheme joiner all pass" | TESTED | `joiners_and_arabic_number_signs_are_still_allowed` in `src/surface/validate.rs` | Mongolian free variation selectors pass too. |
| T-52 | 103 | What Lambo accepts in text | "Lambo keeps the allowed invisible characters in the content it stores, and ignores them when it decides whether two concepts are the same." | TESTED | `characters_this_surface_allows_cannot_fork_a_canonical_key` in `src/surface/validate.rs`; `invisible_characters_cannot_fork_a_canonical_key` in `src/graph/canonical.rs` | `Canonical.lean` does not model the invisible strip. Could pin: model the strip in `Canonical.lean`. |
| T-53 | 103 | What Lambo accepts in text | "Texts that look identical on screen therefore land on the same concept." | CONTRADICTED | `src/graph/canonical.rs:canonical_key` | The key folds only invisibles, case, separators, stopwords and stems; homoglyphs look identical but are two concepts. |
| T-54 | 107 | What Lambo accepts in text | "concept.content contains a disallowed invisible formatting character (U+202E); bidi overrides, zero-width characters, blank fillers, the BOM and tag characters are refused" | CODE-ONLY | `src/surface/validate.rs:check_size` message; field name from `src/mcp/server/tools/write.rs:152` | Example matches verbatim. Could pin: assert the full rendered text in `control_characters_are_refused_but_tab_and_newline_are_allowed`. |

### How agent_id is used

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| T-55 | 113 | How agent_id is used | "your work is recorded in the graph under exactly that id, and your soft locks are held under it" | TESTED | `a_foreign_agent_ids_write_is_recorded_under_the_callers_id` in `src/mcp/server/tests/errors.rs`; `two_clients_over_stdio_both_work_through_one_hub` in `tests/serve_proxy_multi_client.rs` (untrimmed `"agent-b "`) |  |
| T-56 | 113 | How agent_id is used | "The process's own `--agent` is what it holds the session lease and writes its heartbeats under; it is not applied to your calls." | TESTED | `two_clients_over_stdio_both_work_through_one_hub` in `tests/serve_proxy_multi_client.rs` (holder starts `agent-a@`); `src/mcp/server/params.rs:caller_agent` | Lease identity is `agent@host#pid`. |
| T-57 | 115 | How agent_id is used | "over HTTP one bearer token authenticates the server rather than each agent" | CODE-ONLY | `src/mcp/server/params.rs:caller_agent` (takes the id as sent, with no check against the credential); `src/mcp/serve/authority.rs` (a grant names no agent) | The page now says a bearer token authenticates a client, not an agent; the stale `check_agent_id` doc comment is fixed on this branch. |
| T-58 | 118 | How agent_id is used | "`agent_id` refuses newlines, tabs, any other control character, the Unicode line and paragraph separators `U+2028`/`U+2029`, and length over 256" | TESTED | `every_tool_refuses_an_unusable_agent_id` in `src/mcp/server/tests/errors.rs` (boundary of 256 accepted) | Both `lambo_stale` (`stale_impl`) and `lambo_derive_image` (`caller_agent`) run the check too; the test does not cover those two tools. Characters are Unicode scalar values. An empty or blank id is refused too. Could pin: add the two tools to that test. |
| T-59a | 119 | How agent_id is used | "one agent reserving a node another holds gets a conflict" | PROVEN | `reserve_denied`, `active_excludes_others` in `Reserve.lean` | Agent equality is exact id equality; time is an integer. |
| T-59b | 119 | How agent_id is used | "a conflict that names the holder and the expiry, so it can wait or work elsewhere" | TESTED | `two_clients_over_stdio_both_work_through_one_hub` in `tests/serve_proxy_multi_client.rs` (asserts `"agent-b until"`); message in `src/graph/reserve.rs:120` |  |
| T-60 | 120 | How agent_id is used | "Two callers sending the **same** id share one lock and can release each other's." | PROVEN | `reserve_same_agent`, `release_owner_only` in `Reserve.lean` | Identity is the untrimmed id string (`caller_agent`); the model's agent type stands for it. |
| T-61a | 121 | How agent_id is used | "Every write ack (`lambo_derive`, `lambo_derive_image`, `lambo_record_action`) names the id the write is recorded under, in its text and as `agent_id`" | TESTED | `every_write_ack_carries_a_receipt_and_claims_nothing_about_the_write` in `src/mcp/server/tests/receipts.rs` (derive, record_action) | A scoped write appends a scope line after the id line. Could pin: see T-61b. |
| T-61b | 121 | How agent_id is used | "Every write ack (`lambo_derive`, `lambo_derive_image`, `lambo_record_action`) names the id the write is recorded under, in its text and as `agent_id`" | CODE-ONLY | `src/mcp/server/tools/derive_image.rs:296` (`recorded_under`) | Covers `lambo_derive_image`. Could pin: add it to the ack test. |

### Errors

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| T-62 | 125 | Errors | "Errors come back as normal tool results with `isError` set to `true` and a short reason." | CONTRADICTED | rmcp-3.1.2 `src/handler/server/router/tool.rs:566` ("tool not found"); `src/mcp/proxy/disconnect.rs` (codes -32001 to -32003); `src/mcp/serve/http_guards.rs` (401, 408, 413, 429, 503, 400) | Unknown tools, forwarding failures and HTTP guard refusals are protocol or HTTP errors, not tool results. |
| T-63 | 125 | Errors | "Lambo never puts internal detail such as endpoints, connection strings, or driver messages into an error, and logs the full detail server-side instead." | TESTED | `urls_and_raw_error_detail_are_kept_out_of_model_facing_text`, `a_lease_lost_reserve_does_not_disclose_the_operator_override` in `src/mcp/server/tests/errors.rs`; tests in `src/surface/error.rs` | Model-facing results only; operator stderr refusals name paths and hosts. |
| T-64a | 129 | Errors | "The parameter error naming the field, before the tool runs." | TESTED | `mcp_stdio_publishes_the_spec_tools_and_the_image_tool_and_refuses_a_client_timestamp` in `tests/binary_parity.rs` (unknown field named) | Row: missing or unknown argument. A missing field ("missing field `x`") is code-only. Could pin: assert a missing `agent_id` message. |
| T-64b | 129 | Errors | "The parameter error naming the field, before the tool runs." | CONTRADICTED | rmcp-3.1.2 `src/handler/server/tool.rs:241` (plain `serde_json::from_value`) | Row: malformed argument. A wrongly typed value or bad RFC3339 gives serde's type error with no field name, as an `isError` tool result (rmcp `into_tool_argument_error`); read from source, not run. Unchanged in rmcp 3.17.0; re-verify on the next rmcp bump. |
| T-65 | 130 | Errors | "The bound, such as `top_k must be in 1..=100`." | TESTED | test in `src/surface/validate.rs` (asserts `"top_k must be in 1..=100"`); `bad_parameters_are_refused_as_readable_tool_errors` in `src/mcp/server/tests/errors.rs` |  |
| T-66 | 131 | Errors | "The field, the cap, and the size given." | TESTED | `oversized_string_is_refused` in `src/surface/validate.rs`; `oversized_client_strings_are_refused_by_every_tool` in `src/mcp/server/tests/errors.rs` | Tests assert "exceeds" and the cap, not the size. Could pin: assert "(N given)". |
| T-67 | 132 | Errors | "The field, the offending codepoint, and which class of character was refused." | TESTED | `invisible_format_characters_are_refused_by_codepoint`, `control_char_is_refused_by_codepoint` in `src/surface/validate.rs` |  |
| T-68 | 133 | Errors | "The candidate list with node ids, so you can name one exactly." | CODE-ONLY | `src/surface/focus.rs:ambiguous_refusal` (adds the node ids); the test `inspect_refuses_an_ambiguous_focus_and_names_the_candidates` in `src/mcp/server/tests/inspect.rs` checks only the candidates' content | The test asserts each candidate's content; the node ids in the list are code (`ambiguous_refusal`). |
| T-69 | 134 | Errors | "That the id must be one line with no tabs, control or line-separator characters, and the codepoint found." | CONTRADICTED | `src/mcp/server/params.rs:check_agent_id` (`check_size` runs before `breaks_one_line`) | For `\r`, NUL, other C0/C1 controls and invisibles the generic message says tab and newline are allowed, which is false for `agent_id`. |
| T-70 | 135 | Errors | "The cap and the length given." | TESTED | `every_tool_refuses_an_unusable_agent_id` in `src/mcp/server/tests/errors.rs` | Test only asserts "agent_id" appears. Over 16,384 bytes the byte-cap message shows instead. Could pin: assert "at most 256 characters (got N)". |
| T-71 | 136 | Errors | "Who holds the node and until when, and that nothing was reserved or released." | CONTRADICTED | `src/graph/reserve.rs:154` (release refusal text) | A release refusal names the holder but no expiry. |
| T-72 | 137 | Errors | "The class `conflict` and a note that the detail was logged." | TESTED | `a_lease_lost_reserve_does_not_disclose_the_operator_override` in `src/mcp/server/tests/errors.rs` | A scoped layer call gets `layer_lost` text instead in `src/mcp/server/response.rs:layer_lost`. |
| T-73 | 138 | Errors | "The class of failure, such as `store error`, and a note that the detail was logged." | TESTED | `a_cycle_refusal_says_what_was_refused_and_echoes_nothing` in `src/surface/error.rs` | Cycle refusals give a specific sentence ending "nothing was written" without the logged note. |
| T-74a | 139 | Errors | "`store error`, and that you should re-check the session's embedding contract (`lambo_stats`) and retry. Nothing from the refusal is shown." | TESTED | `a_contract_refusal_says_to_recheck_and_retry_and_echoes_nothing` in `src/surface/error.rs` |  |
| T-74b | 139 | Errors | "Most often seen on `lambo_recall` with `image` or `query_vector`, which fails rather than answer from the other legs." | CODE-ONLY | `src/daemon/mod.rs:recall_routed` (`Err` only on `Route::ByVector`; text and layer recalls degrade); `src/memory/reads.rs:recall_by_detailed` | "Most often" is a frequency and not checkable. Could pin: recall-by-vector test with a contract changed mid-query in `src/mcp/server/tests/recall_image.rs`. |
| T-75 | 140 | Errors | "`image id taken`, your `image_id`, and the fix: choose another image id. On `lambo_derive_image` this arrives on the receipt." | TESTED | `an_image_id_taken_by_text_fails_its_receipt_with_the_fix` in `src/mcp/server/tests/derive_image.rs`; `an_image_id_collision_names_the_fix_and_only_the_callers_id` in `src/surface/error.rs` | The id is named only if it passes `validate_image_id`. |
| T-76a | 141 | Errors | "Always ends "nothing was written"." | TESTED | test in `src/types/reference.rs` (~line 457, `ends_with("; nothing was written")`) |  |
| T-76b | 141 | Errors | "`reference refused`, the field and the reference, and why: it matches nothing, matches several (listed with their ids), is an interaction's id" | CODE-ONLY | `src/types/reference.rs:ReferenceRefusalKind`, `Display for ReferenceRefusal`; `#[error("reference refused: {0}")]` in `src/types/mod.rs` | The doc's list of reasons is incomplete: it omits retired alias or reserved name, `Limit`, `InvalidName`, `NameTaken`, `UnknownConcept`. Could pin: one test per kind. It also omits `AmbiguousInCall` (a `parent_of` end that names both a path and another concept, at least one of which the call creates; the page has it under *Repository-scoped paths*). Since #375 there is one more kind, `NameOrder` (a statement whose text reaches a durable name and is not in the named concept's word order; until #402 the name's own word order was accepted too); the page lists it in its own row of the Errors table, anchored to `the_name_order_refusal_names_the_name_and_its_target` in `src/graph/graph/names/tests.rs`, and `every_kind_says_nothing_was_written_and_names_the_reference` in `src/types/reference.rs` covers its text. |
| T-77 | 142 | Errors | "Only `lambo_derive_image`, and `lambo_recall` with `image` or `query_vector`, answer this way." | CONTRADICTED | `src/mcp/server/tools/scope.rs:authorize_layer` (`config_refusal`) | Any scoped or layered call can return `configuration error` when its credential cannot read a layer (meant to be unreachable after the start check). |
| T-78 | 143 | Errors | "An internal error, with a note that the call had no effect beyond anything already written." | TESTED | `a_panicking_tool_body_is_contained_as_a_tool_error` in `src/mcp/server/tests/errors.rs`; `src/mcp/server/response.rs:contain_panic` |  |

### Tools

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| T-79 | 147 | Tools | "plus `lambo_derive_image`, which a server lists only when it can serve it" | CONTRADICTED | `src/mcp/server.rs:image_tool_listed`; `src/mcp/server/tools/derive_image.rs` (`config_refusal` arms, comment "The tool stays listed on such a store") | Listed on image modality or client vectors alone, yet refuses when `match_strategy` is not `"hybrid"` or the store lacks vector search. |

### lambo_recall: legs and stores

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| R-01 | 151 | lambo_recall | "This returns the Lambo context block, ... with markers for canonical facts, blast-radius warnings, conflicts, and contradictions." | CODE-ONLY | `src/recall/format.rs:render_block`, `src/recall/format.rs:blast_radius_warning`, `src/recall/assemble.rs` warning lines (620-657) | Could pin: a golden context test per marker kind. |
| R-02 | 151 | lambo_recall | "The block is the first text content of the result, and the individual hits come back as structured content alongside it." | TESTED | `src/mcp/server/tools/recall.rs:353-356`; `the_structured_content_and_the_ledger_carry_both_under_one_shape` in `src/mcp/server/tests/top_legs.rs` | Warnings follow as later text content (`attach_warnings`). |
| R-03 | 153 | lambo_recall | "Recall combines keyword matching with vector similarity, then expands through the graph." | CONTRADICTED | `src/recall/candidates.rs:1-20` (three phase-1 legs); `src/daemon/mod.rs:136-147` `Route::recent_leg`; expansion: `expand_sound`, `expand_complete` in `Expand.lean` | Leaves out the recent-interactions leg, which runs on every text recall. Doc wrong. |
| R-04 | 153 | lambo_recall | "Which of those legs run depends on your store." | CODE-ONLY | `src/store/vector_source.rs:152-162` `VectorCandidates::available` | Also depends on a successful query embed, on embedded concepts, and on the route. Could pin: a per-store leg test. |
| R-05 | 153 | lambo_recall | "Every concept your agents write through `lambo_derive` and `lambo_record_action` keeps its embedding." | CONTRADICTED | `src/writeq/execution.rs:512` (`MatchStrategy::Hybrid if vector_search`); `src/memory/reads.rs:272-276` `derive_embeds`; `src/graph/hybrid.rs:9-11`; `src/store/memory.rs:596` | Embeds only under `match_strategy = "hybrid"` on a vector-search store; in-memory and canonical-strategy writes are keyword-only. Doc wrong. |
| R-06 | 153 | lambo_recall | "A store with vector search then finds memory your own agents wrote, not just memory you loaded in bulk." | NOT CHECKABLE |  | Retrieval quality. |
| R-07 | 157 | lambo_recall | "SQLite \| Keyword matching and vector similarity, plus graph expansion." | CODE-ONLY | `src/store/sqlite/mod.rs:575-582` (claims `VECTOR_SEARCH` unconditionally) | Recent leg missing (see R-09). Could pin: a capability test per store. |
| R-08 | 158 | lambo_recall | "PostgreSQL (`pgvector`) \| Keyword matching and vector similarity, plus graph expansion." (also CockroachDB row, line 159) | CODE-ONLY | `src/store/pg/mod.rs:383-385` `PgStore<D>::capabilities`; `src/store/pg/postgres.rs:175`; `src/store/pg/cockroach.rs:226` | Both are `PgStore<D>`. Recent leg missing. Could pin: a capability test. |
| R-09 | 160 | lambo_recall | "In-memory \| Keyword matching plus graph expansion." | CONTRADICTED | `src/store/memory.rs:596` `Capabilities::empty()`; `src/daemon/mod.rs:136-147`; `src/recall/candidates.rs:5-11` | No vector leg is right, but the recent-interactions leg also runs (on every store). Doc wrong (omission). |
| R-10a | 162 | lambo_recall | "Recall still works without a vector leg." | CODE-ONLY | `src/recall/candidates.rs:21-27` (RAM-tier promise) | Could pin: an in-memory MCP recall test. |
| R-10b | 162 | lambo_recall | "a query that shares no vocabulary with a stored concept may miss it." | NOT CHECKABLE |  | Quality statement; recent leg, expansion and exact-name step can still find it. |
| R-11 | 164 | lambo_recall | "By default a hit's query relevance is the highest of its raw keyword, vector and recent scores" | CONTRADICTED | `Legs.merged` in `Fusion/Max.lean`; `src/embed/calibration.rs:419-432` `default_fusion`; `src/resolve.rs:337-347`; `unset_fusion_defaults_to_rrf_only_for_qwen_under_builtin` in `src/embed/calibration_tests.rs` | Qwen3-Embedding-4B contracts default to RRF when `[fusion]` is unset; a named concept's keyword leg is `max(BM25, 1.0)`, not raw. Doc wrong. |
| R-12 | 164 | lambo_recall | "an operator can rank by reciprocal rank fusion instead" | TESTED | `an_empty_table_parses_to_the_default_and_a_partial_one_keeps_the_rest` in `src/recall/fusion_tests.rs` |  |
| R-13 | 164 | lambo_recall | "With `--ledger`, a hit a query leg found carries `fusion` on its recall line: its rank in each leg" | TESTED | `src/mcp/server/trace.rs:280-300,375-382`; `i1_recall_lines_carry_per_leg_scores_and_the_warning_flags` in `src/mcp/server/tests/ledger.rs` | Both `max` and `rrf` recorded whichever ranked. |

### lambo_recall: arguments

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| R-14 | 168 | lambo_recall | "`agent_id` \| string \| Yes" | CODE-ONLY | `src/mcp/server/tools/recall.rs:33` `check_agent_id` | Could pin: a missing-agent_id recall test. |
| R-15 | 169 | lambo_recall | "Yes, unless `image` or `query_vector` is sent \| Up to 16 KB. Beside an image or a vector it is optional" | TESTED | `src/surface/validate.rs:86` `check_size` (`MAX_CONTENT_BYTES` 16,384, `src/surface/limits.rs:40`); `at_most_one_of_image_or_query_vector_and_text_otherwise` in `src/mcp/server/tests/recall_image.rs` | "16 KB" is 16 KiB (16,384 bytes). |
| R-16 | 170 | lambo_recall | "`1` to `100`. Defaults to the configured value, which is `5`." | TESTED | `published_schemas_carry_runtime_maxima` in `src/mcp/server/tests/schemas.rs`; `a_keyword_only_recall_has_a_null_cosine_and_a_keyword_only_confidence` in `src/mcp/server/tests/top_legs.rs` (top_k 0 refused); `bad_parameters_are_refused_as_readable_tool_errors` in `src/mcp/server/tests/errors.rs`; `defaults_match_spec` in `src/config.rs` | Recall defaults are not lambo.toml keys; an out-of-range config default is clamped (`clamp_cfg_default`), not refused. |
| R-17 | 171 | lambo_recall | "`1` to `100,000`. Defaults to the configured value, which is `500`." | TESTED | `published_schemas_carry_runtime_maxima` in `src/mcp/server/tests/schemas.rs`; `defaults_match_spec` in `src/config.rs`; `src/surface/limits.rs:18` | Runtime refusal of 0 and 100,001 is code only (`check_in_range`). Could pin: an MCP refusal test. |
| R-18 | 172 | lambo_recall | "`0` to `5`. Defaults to the configured value, which is `2`." | TESTED | `published_schemas_carry_runtime_maxima` in `src/mcp/server/tests/schemas.rs`; `defaults_match_spec` in `src/config.rs`; `src/surface/limits.rs:16` | Runtime refusal of 6 is code only. |
| R-19a | 173 | lambo_recall | "No; at most one of `image`, `query_vector`" | TESTED | `src/mcp/server/tools/recall.rs:38-45`; `at_most_one_of_image_or_query_vector_and_text_otherwise` in `src/mcp/server/tests/recall_image.rs` |  |
| R-19b | 173 | lambo_recall | "Needs an embedder that embeds images." | TESTED | `deployment_preconditions_are_refused_by_name` in `src/mcp/server/tests/recall_image.rs`; `src/mcp/server/tools/recall.rs:recall_by_preconditions` | Asserts both refusals: an embedder that does not embed images, and a store without vector search (the page row now names both). |
| R-20 | 174 | lambo_recall | "Accepted only when the operator enabled client vectors." | TESTED | `a_query_vector_is_refused_unless_the_operator_accepts_them` in `src/mcp/server/tests/recall_image.rs` |  |
| R-21 | 175 | lambo_recall | "Any other value is refused, listing this session's own scopes." | TESTED | `src/mcp/server/tools/scope.rs:66-85` `resolve_scope`; `scope_reads_one_session_and_names_only_this_sessions_scopes` in `src/mcp/server/tests/layered.rs` |  |

### lambo_recall: example output

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| R-22 | 184 | lambo_recall | "\"confidence\": {\"basis\": \"keyword-only-v0\", \"provisional\": true, \"value\": 0.14720099166208497}" | TESTED | key set: `the_structured_content_and_the_ledger_carry_both_under_one_shape` in `src/mcp/server/tests/top_legs.rs`; formula: `a_keyword_only_recall_has_a_null_cosine_and_a_keyword_only_confidence` in the same file | Recomputed: 0.8630462173553426 / 5.8630462173553426 = 0.14720099166208497 exactly. |

### lambo_recall: top_legs and confidence

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| R-23 | 194 | lambo_recall / How strong the best match was | "Neither changes which hits are returned or their order, and nothing in `context` or `warnings` mentions them." | CODE-ONLY | `src/recall/confidence.rs:1-3`; `src/recall/assemble.rs:686-690` (attached after assembly); `the_structured_content_and_the_ledger_carry_both_under_one_shape` checks `context` only | Could pin: a Rust test that hits and order are identical, and `warnings` lacks the fields. |
| R-24 | 196 | lambo_recall / How strong the best match was | "`top_legs` is always present" | TESTED | `src/mcp/server/tools/recall.rs:357-366`; both key-set tests in `src/mcp/server/tests/top_legs.rs`; `the_recall_line_always_has_top_legs` in the same file | On a successful recall. |
| R-25 | 196 | lambo_recall / How strong the best match was | "the best score each first-phase search leg gave any concept of the session for this query, whether or not that concept is among `hits`" | PROVEN | `topLegs_vector_max`, `keywordLeg_bm25_best`, `topLegs_keywordPhase` in `Confidence.lean`; test `top_legs_are_the_maxima_and_ignore_the_recent_leg` in `src/recall/confidence.rs` | `keywordLeg_bm25_best` assumes a best-first search. Approximate vector indexes are not modelled: on CockroachDB or pgvector HNSW the best may sit below the true max and move with `top_k`. |
| R-26 | 196 | lambo_recall / How strong the best match was | "`bm25` is the keyword leg's best BM25 score as the index returned it (`0` when no concept shares a word with the query)" | PROVEN | `keywordLeg_bm25_raw`, `exactName_zero_overlap` in `Confidence.lean`; test `a_keyword_only_recall_has_a_null_cosine_and_a_keyword_only_confidence` in `src/mcp/server/tests/top_legs.rs` | Code: `src/recall/candidates.rs:446-450`. |
| R-27 | 196 | lambo_recall / How strong the best match was | "A leg that did not run is `null`" | PROVEN | `topLegs_bm25`, `topLegs_vector_none_iff` in `Confidence.lean` |  |
| R-28 | 196 | lambo_recall / How strong the best match was | "`exact_name_match` is `true` when the query, normalized as names are (so case and spacing variants match), is the durable name of a concept" | CODE-ONLY | `src/recall/candidates.rs:433-443`; `src/graph/graph/names.rs:47` `name_target`; `an_exact_name_query_reports_its_bm25_and_the_match` in `src/mcp/server/tests/top_legs.rs` (exact spelling only) | Normalization is outside the models. Could pin: an MCP test with a case and spacing variant. |
| R-29 | 196 | lambo_recall / How strong the best match was | "that concept is ranked with a keyword score of at least 1.0 (the higher of its own BM25 and 1.0, however far down" | PROVEN | `full_keyword_eq`, `full_keyword_of_mem`, `full_keyword_of_not_mem` in `Fusion/Max.lean`; tests `an_exact_name_raises_the_keyword_leg_without_lowering_its_bm25`, `an_exact_name_keeps_its_bm25_beyond_the_overfetch_cap` in `src/recall/candidates.rs` | Fixed-point exact arithmetic; ranked ids distinct (`Nodup`). `search_ranked` is uncapped. |
| R-30 | 196 | lambo_recall / How strong the best match was | "and `bm25` still reports the index's own best" | PROVEN | `bm25_not_name_floor`, `topLegs_bm25` in `Confidence.lean`; test `an_exact_name_query_reports_its_bm25_and_the_match` in `src/mcp/server/tests/top_legs.rs` |  |
| R-31a | 196 | lambo_recall / How strong the best match was | "The recent-interactions leg ... not counted." | PROVEN | `topLegs_vector_max` in `Confidence.lean`; test `top_legs_are_the_maxima_and_ignore_the_recent_leg` in `src/recall/confidence.rs` |  |
| R-31b | 196 | lambo_recall / How strong the best match was | "... and graph expansion are not counted." | CODE-ONLY | `src/recall/confidence.rs:14-19,151-163` (`top_legs` reads phase-1 `LegProvenance` only) | Could pin: a test with an expansion-only member scoring above the legs. |
| R-32 | 196 | lambo_recall / How strong the best match was | "Rely on these numbers." | NOT CHECKABLE |  | Guidance. Consistent with the model for `bm25` and `exact_name_match`; omits the approximate-index caveat for `vector_cosine`; sits beside line 207's "Do not treat any of them as a fixed threshold". |
| R-33 | 197 | lambo_recall / How strong the best match was | "`confidence` is an object, never a bare number." | TESTED | `the_structured_content_and_the_ledger_carry_both_under_one_shape` in `src/mcp/server/tests/top_legs.rs` |  |
| R-34a | 197 | lambo_recall / How strong the best match was | "Its `basis` says which formula produced `value`" | PROVEN | `provisional_eq_some`, `provisional_basis_iff` in `Confidence.lean`; names pinned by `confidence` in `src/formal_constants_tests.rs` |  |
| R-34b | 197 | lambo_recall / How strong the best match was | "two values are only comparable when their `basis` is the same." | NOT CHECKABLE |  | Interpretation guidance. |
| R-35 | 197 | lambo_recall / How strong the best match was | "With both legs, on a text query whose session's embedding contract has a measured baseline, it is `\"noisy-or-v0\"`" | PROVEN | `provisional_twoLeg`, `recallConfidence` in `Confidence.lean`; tests `the_structured_content_and_the_ledger_carry_both_under_one_shape`, `the_bge_m3_reference_contract_reports_the_two_leg_value` in `src/mcp/server/tests/top_legs.rs` | Exact arithmetic; f64 rounding not modelled. "Baseline" is the code's null median. |
| R-36 | 200 | lambo_recall / How strong the best match was | "\"confidence\": {\"basis\": \"noisy-or-v0\", \"provisional\": true, \"value\": 0.35400198340656197}" | CODE-ONLY | `src/recall/confidence.rs` `noisy_or`; `src/embed/calibration.rs:174` (`null_median_cosine` 0.632) | Solving the formula gives median 0.632, the EmbeddingGemma 2 row, not BGE-M3; the example does not name its contract. Could pin: name the contract in the doc. |
| R-37a | 204 | lambo_recall / How strong the best match was | "it is `\"keyword-only-v0\"`, `bm25 / (bm25 + 5)`" | PROVEN | `provisional_keywordOnly`, `keywordTermFin` in `Confidence.lean`; `KEYWORD_HALF_SCORE` pinned by `confidence` in `src/formal_constants_tests.rs`; test `a_keyword_only_recall_has_a_null_cosine_and_a_keyword_only_confidence` in `src/mcp/server/tests/top_legs.rs` | Model clamps negative BM25 to 0 (cannot occur). Exact arithmetic vs one f64 division. |
| R-37b | 204 | lambo_recall / How strong the best match was | "(a store without vector search, a failed query embed or vector read, no embedded concept)" | CODE-ONLY | `src/recall/confidence.rs:62-65`; `src/recall/candidates.rs:21-27` | The model treats each as empty vector slots. Could pin: a failed-embed MCP test asserting the keyword-only basis. |
| R-38 | 204 | lambo_recall / How strong the best match was | "a lower quantity than the two-leg value, kept apart by its name." | PROVEN | `keywordOnly_le_noisyOr` in `Confidence.lean` | Read as: never above the two-leg value for the same store. `keywordOnly_le_noisyOr` proves that in exact arithmetic; in f64 the two can differ by an ulp the wrong way (`noisy_or(1.0, 0.10, 0.36)`), so "lower" holds up to rounding. |
| R-39 | 204 | lambo_recall / How strong the best match was | "A vector leg that ran but returned no concept it could count ... counts as one that did not run." | PROVEN | `topLegs_vector_none_iff`, `provisional_basis_iff` in `Confidence.lean`; test `a_vector_candidate_outside_the_graph_is_not_a_top_leg` in `src/recall/confidence.rs` |  |
| R-40 | 205 | lambo_recall / How strong the best match was | "`value` does not take `exact_name_match` into account" | PROVEN | `provisional_exactName`, `exactName_zero_overlap` in `Confidence.lean` | No MCP test of the zero-overlap case. |
| R-41a | 206 | lambo_recall / How strong the best match was | "`confidence` is provisional." | PROVEN | `provisional_inUnit` in `Confidence.lean` (`provisional = true`) |  |
| R-41b | 206 | lambo_recall / How strong the best match was | "The formula may change (with a new `basis`), or the key may be removed, in any release without a deprecation cycle." | NOT CHECKABLE |  | Release policy. |
| R-42a | 206 | lambo_recall / How strong the best match was | "It is absent, not guessed, when both legs ran but the embedding contract has no measured baseline (including every contract but BGE-M3" | PROVEN | `provisional_twoLeg_without_median`, `recall_twoLeg_absent_off_nonReference`, `nullMedian_off_reference` in `Confidence.lean` |  |
| R-42b | 206 | lambo_recall / How strong the best match was | "when the keyword leg did not run" | PROVEN | `provisional_no_keyword` in `Confidence.lean` |  |
| R-42c | 206 | lambo_recall / How strong the best match was | "for a recall by `image` or `query_vector`" | PROVEN | `recall_nonText` in `Confidence.lean` | The model's `Route.byVector` stands for both image and vector recalls in `src/daemon/mod.rs:717`. |
| R-42d | 206 | lambo_recall / How strong the best match was | "and for a dependency question answered by traversal." | CODE-ONLY | `provisional_default` in `Confidence.lean` covers a default `TopLegs`; that traversal leaves it default is Rust only in `src/recall/confidence.rs:126` | Could pin: model dispatch's traversal result in `Confidence.lean`, or an MCP test asserting no `confidence` on a dependency question. |
| R-43 | 207 | lambo_recall / How strong the best match was | "None of these numbers is a probability, and none is comparable across embedding contracts or across store sizes" | NOT CHECKABLE |  | Statistical; evidence summarized in `src/recall/confidence.rs:94-114`. |
| R-44 | 207 | lambo_recall / How strong the best match was | "The web portal's REST API (`/api/recall`) and the `--ledger` recall line carry the same two keys." | TESTED | `src/cli/serve_web/routes.rs:636`; `recall_on_a_view_matches_the_cli_recall_byte_for_byte` in `src/cli/serve_web/tests/views.rs`; `the_structured_content_and_the_ledger_carry_both_under_one_shape` in `src/mcp/server/tests/top_legs.rs` |  |

### lambo_recall: max_tokens truncation

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| R-45a | 209 | lambo_recall / When the first block is longer than `max_tokens` | "`context` holds whole hit blocks in rank order" | PROVEN | `take_fit_prefix`, `fit_prefix_ok` in `Fit.lean`; `emit_sublist` in `TopK.lean` | Blocks built in emitted order in `src/recall/assemble.rs:652-657`. |
| R-45b | 209 | lambo_recall / When the first block is longer than `max_tokens` | "as many as fit the budget" | CODE-ONLY | `fit_longest` in `Fit.lean` needs `DownwardClosed`; `whole_blocks_are_byte_identical_to_the_pre_130_loop` in `src/recall/format/fit.rs` | `DownwardClosed` holds for an estimator monotone in text length but is not discharged as a theorem for `defaultTokenCount`. Could pin: prove `DownwardClosed (okOf (rustEnv defaultTokenCount) ...)` in `Fit.lean`. |
| R-46 | 209 | lambo_recall / When the first block is longer than `max_tokens` | "stops at the first block that does not fit: a lower-ranked block never follows a skipped one, even when it would fit on its own." | PROVEN | `fit_stops_at_first_miss`, `take_fit_prefix` in `Fit.lean`; test `second_block_that_does_not_fit_is_dropped_whole_and_nothing_after_it` in `src/recall/format/fit.rs` | Any estimator. |
| R-47a | 209 | lambo_recall / When the first block is longer than `max_tokens` | "Tokens are estimated as `ceil(bytes / 3.5)`" | TESTED | `src/recall/format.rs:501-503` `default_token_count`; `default_token_count_is_ceil_bytes_over_3_5` in `src/recall/format.rs`; `fit` in `src/formal_constants_tests.rs` (pins `defaultG` for 0 to 511 bytes) | Model `defaultG` is exact `(2b+6)/7`; f64 agreement for b < 2^52 is a header argument, not a theorem. Every MCP path passes `default_token_count`. |
| R-47b | 209 | lambo_recall / When the first block is longer than `max_tokens` | "over the rendered text, blank-line separators included." | PROVEN | `fit_prefix_ok` with `okOf`/`ctxOf` in `Fit.lean`; `SEPARATOR` pinned by `fit` in `src/formal_constants_tests.rs` |  |
| R-48 | 209 | lambo_recall / When the first block is longer than `max_tokens` | "If the first block alone is over the budget, `context` is not left empty." | CONTRADICTED | `fitBlocks_context_ne_nil` needs the marker alone to fit; `fitBlocks_rendered_zero_iff` with `rust_default_steady` in `Fit.lean` gives an empty context below about 22 tokens | Unconditional as worded; the condition only appears at the end of line 217. Doc wrong: add "as long as the budget fits the marker". |
| R-49 | 209 | lambo_recall / When the first block is longer than `max_tokens` | "The concept's text is cut at a character boundary and marked with `…`" | PROVEN | `fitBlocks_truncated_prefix`, `mem_contentCuts` in `Fit.lean`; `ELLIPSIS` pinned by `fit` in `src/formal_constants_tests.rs`; tests `huge_multibyte_and_emoji_blocks_cut_on_a_char_boundary`, `the_head_never_ends_in_whitespace` in `src/recall/format/fit.rs` | Char boundary, not grapheme boundary; the head never ends in whitespace. |
| R-50 | 209 | lambo_recall / When the first block is longer than `max_tokens` | "the rest of the block (type, canonical marker, score, id, blast radius and warning lines) is kept" | CONTRADICTED | `truncFirst_longest`, `rust_default_steady` in `Fit.lean` (the `labelOnly` and `contentOnly` forms drop warnings or the label); tests `first_block_one_token_over_keeps_its_label_and_names_its_id`, `long_warnings_fall_back_to_the_label_line_then_to_the_content` in `src/recall/format/fit.rs` | Unconditional as worded; holds only for the first form when it fits (R-54, R-55 qualify it later). Doc wrong in ordering. Label can also carry `also`, names and `from` meta. |
| R-51 | 209 | lambo_recall / When the first block is longer than `max_tokens` | "and a marker line follows" | PROVEN | `render_eq` in `Fit.lean`; `rustMarker` pinned by `fit` in `src/formal_constants_tests.rs` | Layer hits get `lambo_inspect <id> (scope <session>)`, not mentioned. |
| R-52 | 217 | lambo_recall / When the first block is longer than `max_tokens` | "The count estimates the text of this block that was left out" | PROVEN | `text_split`, `fitBlocks_truncated_prefix` in `Fit.lean`; test `the_marker_counts_exactly_the_text_left_out` in `src/recall/format/fit.rs` | Any estimator. |
| R-53 | 217 | lambo_recall / When the first block is longer than `max_tokens` | "the id is the hit's short id, so `lambo_inspect` with that id as `focus` returns the whole concept." | CODE-ONLY | `src/recall/format/fit.rs:114` (`inspect_id = short_id`); `src/mcp/server/tools/inspect.rs:142` (shared short id refused as ambiguous) | A layer hit needs `scope`. Could pin: an MCP test that inspects the marker id and compares content. |
| R-54a | 217 | lambo_recall / When the first block is longer than `max_tokens` | "If the warning lines do not fit, they are left out of the block" | PROVEN | `truncFirst_longest`, `rust_default_steady` in `Fit.lean`; test `long_warnings_fall_back_to_the_label_line_then_to_the_content` in `src/recall/format/fit.rs` | Needs a `Steady` estimator; the default is proven `Steady`. |
| R-54b | 217 | lambo_recall / When the first block is longer than `max_tokens` | "(they are still in `warnings`)" | CODE-ONLY | `src/recall/assemble.rs:648-656` (`warnings.extend` independent of budget) | Could pin: assert the dropped warning appears in `warnings`. |
| R-55 | 217 | lambo_recall / When the first block is longer than `max_tokens` | "if the label line does not fit either, only the text and the marker are shown." | PROVEN | `render_eq`, `fitBlocks_truncated_prefix` in `Fit.lean`; test `long_warnings_fall_back_to_the_label_line_then_to_the_content` in `src/recall/format/fit.rs` | At cut 0 the marker is shown alone, with no text. |
| R-56 | 217 | lambo_recall / When the first block is longer than `max_tokens` | "Nothing follows a truncated block" | PROVEN | `fitBlocks_truncated`, `fitBlocks_truncation_whole` in `Fit.lean`; test `first_block_one_token_over_keeps_its_label_and_names_its_id` in `src/recall/format/fit.rs` |  |
| R-57 | 217 | lambo_recall / When the first block is longer than `max_tokens` | "`hits` still carries every hit with its full content." | CODE-ONLY | `src/mcp/server/tools/recall.rs:287-296` | `i1_a_truncated_top_hit_is_flagged_in_the_response_and_the_ledger` checks only `starts_with`. Could pin: assert full content equality. |
| R-58 | 217 | lambo_recall / When the first block is longer than `max_tokens` | "In `structuredContent`, that hit carries `\"truncated_in_context\": true`; no other hit has the key." | TESTED | `src/recall/detail.rs:343`; `src/mcp/server/tools/recall.rs:302-306`; `i1_a_truncated_top_hit_is_flagged_in_the_response_and_the_ledger` in `src/mcp/server/tests/ledger.rs` |  |
| R-59 | 217 | lambo_recall / When the first block is longer than `max_tokens` | "The marker counts toward `max_tokens`, so the context stays within the budget." | PROVEN | `fitBlocks_fits` in `Fit.lean`; budget asserts in `src/recall/format/fit.rs` tests | Any estimator; budget is estimator tokens, not model tokens; `usize` on a 64-bit target. |
| R-60 | 217 | lambo_recall / When the first block is longer than `max_tokens` | "A budget too small for the marker itself, about 22 tokens, still gives an empty context." | PROVEN | `fitBlocks_rendered_zero_iff`, `rust_default_steady` in `Fit.lean` (plus its decided example: 21 empty, 22 marker); tests `budget_below_the_marker_gives_an_empty_context`, `max_tokens_one_is_empty` in `src/recall/format/fit.rs` | Needs `Steady`. Marker cost: 22 tokens for a left-out count up to 999, 23 from 1,000; a `(scope general)` layer marker is 27. |

### lambo_recall: dependency questions

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| Q-01 | 219 | lambo_recall / Dependency questions | "is answered by graph traversal when X names a concept that other concepts depend on." | PROVEN | `classifyWB_marker`, `fitsStructuralWB_iff`, `traversal_exact_wb`, `marker_no_dependents_blends` in `Dispatch.lean`; test `dependency_question_returns_structural_dependent_by_traversal` in `src/recall/dispatch.rs` | Anchor resolution is an input to the model, not modelled. |
| Q-02 | 219 | lambo_recall / Dependency questions | "The phrase must stand as whole words." | PROVEN | `classifyWB_iff`, `wb_inside_word`, `wb_into_word`, `wb_hyphen_before`, `wb_hyphen_after`, `issue_queries_general` in `Dispatch.lean`; test `markers_glued_into_longer_words_stay_general` in `src/recall/dispatch.rs` | The model takes normalized text as input for comparison with Rust. Its word-boundary statements apply to that normalized input. |
| Q-03 | 219 | lambo_recall / Dependency questions | "Lambo applies the same Unicode normalization and word-boundary rule to the phrase and the subject X." | TESTED | `issue306_classification_and_marker_spans_use_the_same_unicode_boundaries` in `src/recall/dispatch.rs` | A normalized combining mark can change the boundary. |
| Q-04 | 219 | lambo_recall / Dependency questions | "The hits are X's direct dependents" | PROVEN | `mem_ranked`, `traversal_exact`, `dependence_types`, `tryStructuralWith_depth` in `Dispatch.lean` | Holds at any `traversal_depth`. Doc omits the `top_k` cap (`traversal_length_le`) and Canonical-first order (`ranked_canonical_first`), both proved. |
| Q-05 | 219 | lambo_recall / Dependency questions | "the context says the answer came from graph traversal." | CODE-ONLY | `src/recall/dispatch.rs:traversal_headline`, Traversal response annotation | Could pin: a dispatch test asserting the headline in `context`. |
| Q-06 | 219 | lambo_recall / Dependency questions | "X's whole text must appear as whole words, ignoring case after NFC normalization." | TESTED | `normalized_accents_combining_marks_and_sigma_preserve_word_boundaries`, `multibyte_anchors_match_on_unicode_word_boundaries` in `src/recall/dispatch.rs` | Could pin: model anchor resolution in Dispatch.lean (today an input). |
| Q-07 | 219 | lambo_recall / Dependency questions | "Unicode letters, digits, combining marks and underscores are word characters" | CODE-ONLY | `src/recall/dispatch.rs:is_word_char` | `is_alphanumeric` admits all Unicode numerics, not only digits. Could pin: unit test on `is_word_char`. |
| Q-08 | 219 | lambo_recall / Dependency questions | "a hyphen between word characters joins an identifier." | TESTED | `src/recall/dispatch.rs:word_at`; `identifier_components_do_not_anchor_underscore_or_hyphen_names` in `src/recall/dispatch.rs` | For markers the rule is proved (`wb_hyphen_before`, `wb_hyphen_after`); for anchors it is not modelled. |
| Q-09 | 219 | lambo_recall / Dependency questions | "Thus `db` does not name `dbadmin` or `user_db`, and `SG-Base` does not name `SG-Base-VPC`." | TESTED | `short_concept_inside_a_longer_word_does_not_anchor`, `identifier_components_do_not_anchor_underscore_or_hyphen_names` in `src/recall/dispatch.rs` |  |
| Q-10 | 219 | lambo_recall / Dependency questions | "An edge that is punctuation needs no word boundary on that side (`.env` matches in `config/.env`)" | TESTED | `punctuation_and_path_anchors_match_inside_a_query` in `src/recall/dispatch.rs` | Same test pins the `src/main.rs` both-sides case (`domain.rs` gives `rs`). |
| Q-11 | 219 | lambo_recall / Dependency questions | "A name appearing only inside a longer named concept is skipped (`db` inside `user db schema`)" | TESTED | `the_longer_named_anchor_wins_over_a_word_inside_it` in `src/recall/dispatch.rs` |  |
| Q-12 | 219 | lambo_recall / Dependency questions | "but a clause overlapping the question marker cannot hide its subject." | TESTED | `marker_overlapping_clause_cannot_hide_its_named_subject` in `src/recall/dispatch.rs` |  |
| Q-13 | 219 | lambo_recall / Dependency questions | "Among separate names, the name starting nearest after a marker wins, then Entity/Resource type and length break ties" | TESTED | `separate_names_choose_the_subject_nearest_after_the_marker`, `the_longer_named_anchor_wins_over_a_word_inside_it` in `src/recall/dispatch.rs`; sort in `src/recall/dispatch.rs:resolve_anchor_choice` | Unstated: longer wins, then content, then key; a name before every marker ranks last. |
| Q-14 | 219 | lambo_recall / Dependency questions | "Marker phrases and function-word-only concepts do not anchor" | TESTED | `marker_and_stop_word_concepts_do_not_anchor_on_question_scaffolding` in `src/recall/dispatch.rs` | Exact rule: a match wholly inside a marker span. A longer concept starting with marker words does anchor. |
| Q-15 | 219 | lambo_recall / Dependency questions | "an uppercase acronym such as `IT` is an exception only when written uppercase in the query." | TESTED | `uppercase_scaffolding_acronyms_require_an_exact_uppercase_occurrence` in `src/recall/dispatch.rs` | The concept itself must also be all uppercase. |
| Q-16 | 219 | lambo_recall / Dependency questions | "Ordinary recall may also omit function words from keyword matching." | NOT CHECKABLE | comment on `src/recall/dispatch.rs:ANCHOR_STOP_WORDS` | "may" promises nothing; state the rule or drop it. |
| Q-17 | 219 | lambo_recall / Dependency questions | "Queries over 16 KiB or a candidate with over 256 bounded occurrences fall through to ordinary recall." | TESTED | `src/recall/dispatch.rs:MAX_ANCHOR_QUERY_BYTES`, `MAX_ANCHOR_SPANS`; `repetitive_anchor_spans_and_oversized_queries_refuse_in_bounded_time` in `src/recall/dispatch.rs` | Over 256 spans the whole resolution returns None (security-group fallback skipped too). "candidate" clashes with the Candidate status. |
| Q-18 | 219 | lambo_recall / Dependency questions | "A layer's traversal answer passes its relevance floor only if its anchor equals the caller's resolved anchor, ignoring case and NFC" | TESTED | `src/recall/layered.rs:merge` (`anchored`); `a_different_layer_anchor_cannot_admit_dependents_past_the_floor` in `src/recall/layered/tests.rs`, `a_layer_cannot_traverse_from_a_shorter_anchor_than_the_callers_subject` in `src/memory/tests/layered.rs` | The anchor label also carries the repository of a scoped path. |
| Q-19 | 219 | lambo_recall / Dependency questions | "when the caller resolves none, a layer may answer its own named anchor." | TESTED | `src/recall/layered.rs:merge` (`is_none_or`); `a_layer_answers_a_dependency_question_whose_anchor_it_holds` in `src/memory/tests/layered.rs` |  |
| Q-20 | 219 | lambo_recall / Dependency questions | "A question that names no concept but says "security group" picks the security group with the most dependents." | TESTED | `src/recall/dispatch.rs:resolve_anchor_choice` (fallback); `sg_prose_anchor_ties_break_on_canonical_key_ahead_of_id` in `src/recall/dispatch.rs` | "security group" is a substring test, not word-bounded; an SG is content starting `SG-` or containing ` SECURITY GROUP`. |
| Q-21 | 219 | lambo_recall / Dependency questions | "Any other question is answered like an ordinary query." | PROVEN | `general_blends_wb`, `marker_no_dependents_blends`, `zero_topK_refuses` in `Dispatch.lean` | Doc omits the #129 ambiguous-subject warning-only answer. |

### lambo_recall: contradiction warnings

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| Q-22a | 221 | lambo_recall / Contradiction warnings | "When a hit has been contradicted ... more recently than anything that supports it, recall warns on that hit" | PROVEN | `contradictionAt_sound` in `Conflict/Contradiction.lean` | Integer seconds, no concurrency; evidence and declarations are inputs. |
| Q-22b | 221 | lambo_recall / Contradiction warnings | "and shows the contradicting concept beside it" | TESTED | `a_contradicted_hit_is_forced_and_pulls_in_its_contradicting_concept`, `a_shown_ordinary_contradicted_hit_brings_its_contradicting_concept` in `src/recall/assemble.rs` | Could pin: model the companion step (`with_ordinary_companions`) in Hotlist/Recall.lean. |
| Q-23 | 232 | lambo_recall / Contradiction warnings | "A contradiction of the hit is strictly newer than its latest supporting evidence" | PROVEN | `contradictionAt_sound`, `admissible_strict` in `Conflict/Contradiction.lean`; test `evidence_at_the_same_instant_outweighs_it` in `src/daemon/contradiction/tests.rs` |  |
| Q-24 | 232 | lambo_recall / Contradiction warnings | "the concepts that depend on it (they cite it in `depends_on` or `record_action` `depends_on`) and its `parent_of` children" | TESTED | `src/daemon/contradiction.rs:contradiction_at_with` (`Edge::dependence`); `src/graph/action.rs` (an action is a Resource concept with Dependency edges); `hierarchical_evidence_is_the_targets_children_not_its_parents`, `causal_and_contradicts_edges_are_not_evidence` in `src/daemon/contradiction/tests.rs` | Lean takes evidence as input; Could pin: tie `Evidence` to `Dispatch.dependence_types`. |
| Q-25 | 232 | lambo_recall / Contradiction warnings | "each dated by the write that declared it" | PROVEN | `declaredAt`, `latest` in `Conflict/Contradiction.lean` |  |
| Q-26 | 232 | lambo_recall / Contradiction warnings | "counted once that write is at least the canonization age floor old" | PROVEN | `eligible_le`, `backdated_not_eligible` in `Conflict/Contradiction.lean`; test `evidence_counts_only_once_it_is_age_eligible` in `src/daemon/contradiction/tests.rs` |  |
| Q-27 | 232 | lambo_recall / Contradiction warnings | "(`canonization_edge_min_age`, 60 seconds by default" | CODE-ONLY | `src/config.rs:309` (`Duration::from_secs(60)`); `src/daemon/mod.rs:347` | Could pin: `formal_constants_tests` or a config default test. |
| Q-28 | 232 | lambo_recall / Contradiction warnings | "measured from when it was written, whatever its `event_time`" | PROVEN | `eligible_eventTime`, `backdated_not_eligible` in `Conflict/Contradiction.lean`; test `a_backdated_citation_does_not_skip_the_age_floor` in `src/daemon/contradiction/tests.rs` |  |
| Q-29 | 232 | lambo_recall / Contradiction warnings | "and never counting a concept written with the hit itself." | TESTED | `src/daemon/contradiction.rs:contradiction_at_with` (same `origin_interaction`); `a_dependent_from_the_targets_own_origin_is_not_evidence` in `src/daemon/contradiction/tests.rs` | In Lean it is the `ownOrigin` conjunct of `eligible`, with no named theorem. Could pin: a Conflict/Contradiction.lean lemma `ownOrigin_not_eligible`. |
| Q-30 | 232 | lambo_recall / Contradiction warnings | "The contradiction must also be newer than the hit itself, with or without evidence" | PROVEN | `contradictionAt_sound` (`baseline < date`), `latest_ge_baseline` in `Conflict/Contradiction.lean`; test `without_evidence_the_targets_origin_about_time_is_the_baseline` in `src/daemon/contradiction/tests.rs` | "the hit itself" is its origin interaction's clamped about-time. |
| Q-31 | 232 | lambo_recall / Contradiction warnings | "so a citation backdated before the hit does not let an earlier contradiction warn." | PROVEN | `latest_ge_baseline`, `contradictionAt_sound` in `Conflict/Contradiction.lean` |  |
| Q-32 | 232 | lambo_recall / Contradiction warnings | "An older contradiction that later evidence outweighed stays quiet." | PROVEN | `contradictionAt_sound` in `Conflict/Contradiction.lean`; test `later_evidence_outweighs_an_older_contradiction` in `src/daemon/contradiction/tests.rs` |  |
| Q-33 | 232 | lambo_recall / Contradiction warnings | "Any hit can be flagged, whatever its status" | TESTED | `a_none_or_candidate_concept_is_contradicted_too` in `src/daemon/contradiction/tests.rs` | `contradictionAt` in `Conflict/Contradiction.lean` takes no status input. That is a reading of its signature, not a theorem. Could pin: a lemma that `contradictionAt` is invariant under a status change. |
| Q-34 | 232 | lambo_recall / Contradiction warnings | "through 0.7.0 only Canonical and Venerable hits were (#179)." | NOT CHECKABLE | history | Version history in normative text; move to a changelog. |
| Q-35 | 232 | lambo_recall / Contradiction warnings | "it appears from the daemon's next cycle after the write, not on the write's own next recall." | CODE-ONLY | `src/daemon/mod.rs:detect_into_hot_list` (`insert_contradictions`); recall reads only revalidated payloads in `src/daemon/mod.rs:996` | Unstated: the #196 budget (`HOT_LIST_MAX`/2 = 500) can drop an entry. Could pin: a memory test that recalls before and after `settle_daemon`. |
| Q-36 | 233 | lambo_recall / Contradiction warnings | "Both sides use about-time: ... but never later than when it was written" | PROVEN | `declaredAt_le_createdAt`, `declaredAt_of_le`, `declaredAt_of_ge`, `declaredAt_none` in `Conflict/Contradiction.lean`; test `future_dates_are_clamped_to_the_write_time` in `src/daemon/contradiction/tests.rs` |  |
| Q-37 | 233 | lambo_recall / Contradiction warnings | "So a historical ingest that backdates a contradiction before the citations that outweighed it reads as outweighed." | PROVEN | `contradictionAt_sound` in `Conflict/Contradiction.lean`; test `a_backdated_contradiction_is_outweighed_by_later_dated_evidence` in `src/daemon/contradiction/tests.rs` |  |
| Q-38 | 233 | lambo_recall / Contradiction warnings | "Sending the same contradiction again does not re-date it" | PROVEN | `declaredAt_resend` in `Conflict/Contradiction.lean`; test `re_sending_a_contradiction_does_not_re_date_or_re_attribute_it` in `src/daemon/contradiction/tests.rs` | Relies on the modelling choice that a re-send changes only `lastReinforced`. |
| Q-39 | 233 | lambo_recall / Contradiction warnings | "sending an existing citation again reinforces it without counting as new evidence" | PROVEN | `declaredAt_resend`, `eligible_eventTime` in `Conflict/Contradiction.lean` | Same modelling choice. No Rust test re-sends a citation; Could pin: add one in `src/daemon/contradiction/tests.rs`. |
| Q-40 | 234 | lambo_recall / Contradiction warnings | "Support written by the agent that declared the contradiction, or by the contradicting concept itself, does not silence it." | PROVEN | `admissible_selfSuppressed` in `Conflict/Contradiction.lean`; tests `a_writer_cannot_outweigh_its_own_contradiction`, `self_suppression_is_judged_per_contradiction` in `src/daemon/contradiction/tests.rs` | Unstated: when several agents act at one instant, all of them are excluded. |
| Q-41 | 235 | lambo_recall / Contradiction warnings | "A hit contradicted several times shows the newest contradiction (then the contradicting concept's canonical key, then its id)." | PROVEN | `contradictionAt_max`, `contradictionAt_perm` in `Conflict/Contradiction.lean`; `upsert_keys_nodup` in `Hotlist/List.lean`; test `several_contradictions_resolve_to_the_newest_then_key_then_id` in `src/daemon/contradiction/tests.rs` | Smallest key, then smallest id; the doc gives no direction. Keys modelled as Nat. |
| Q-42 | 235 | lambo_recall / Contradiction warnings | "`lambo_inspect` lists them all." | CODE-ONLY | `src/surface/neighbourhood.rs:render_neighbourhood` (every incident edge of the focus, incoming `Contradicts` included); related `inspect_lists_every_edge_between_one_pair` in `src/surface/neighbourhood.rs` | Bounded by the 200-neighbour budget. Could pin: an inspect test with two contradictions. |
| Q-43 | 236 | lambo_recall / Contradiction warnings | "A contradicted hit is never returned without the concept that contradicts it while that concept is still in the session" | TESTED | `a_contradicted_hit_is_forced_and_pulls_in_its_contradicting_concept`, `a_shown_ordinary_contradicted_hit_brings_its_contradicting_concept` in `src/recall/assemble.rs` | Could pin: model the companion step in Hotlist/Recall.lean. |
| Q-44 | 236 | lambo_recall / Contradiction warnings | "(one that was removed is named by id on the hit's line)" | CONTRADICTED | `src/daemon/mod.rs:996` (`revalidate_members` and `assemble` use one graph); `revalidation_drops_the_entry_when_the_contradicting_concept_is_collected` in `src/daemon/contradiction/tests.rs` | A removed contradicting concept drops the warning entirely (as line 241 says); the id-only form is unreachable in production. Doc wrong. |
| Q-45 | 237 | lambo_recall / Contradiction warnings | "a Canonical or Venerable hit is kept past `top_k`, like a conflict" | PROVEN | `forces_iff`, `hot_member_emitted` in `Hotlist/Recall.lean`; `forced_mem_emit` in `TopK.lean`; test `a_venerable_contradicted_hit_below_the_cut_is_still_forced` in `src/recall/assemble.rs` | Holds only while its hot-list entry exists and holds at `now`, and only for a recall member. |
| Q-46 | 237 | lambo_recall / Contradiction warnings | "and so is the contradicting concept beside it" | TESTED | `a_contradicted_hit_is_forced_and_pulls_in_its_contradicting_concept` in `src/recall/assemble.rs` | `Hotlist.companion` is part of `hot`, but no theorem states it is emitted. Could pin: `companion_emitted` in Hotlist/Recall.lean via `TopK.forced_mem_emit`. |
| Q-47 | 238 | lambo_recall / Contradiction warnings | "any other hit has to earn its own place in the first `top_k`." | PROVEN | `ordinary_contradiction_not_forced` in `Hotlist/Recall.lean`; test `an_ordinary_contradicted_hit_below_the_cut_is_not_forced` in `src/recall/assemble.rs` | Only when all its payloads are contradictions; a conflict payload still forces it. |
| Q-48 | 238 | lambo_recall / Contradiction warnings | "the contradicting concept is added beside it, past `top_k` when it did not rank in on its own." | TESTED | `src/recall/assemble.rs:with_ordinary_companions`; `a_shown_ordinary_contradicted_hit_brings_its_contradicting_concept`, `an_ordinary_companion_already_shown_is_not_added_again` in `src/recall/assemble.rs` | "beside" means ranked by its own score. Could pin: model the companion step in Hotlist/Recall.lean. |
| Q-49 | 238 | lambo_recall / Contradiction warnings | "a recall can return up to twice `top_k` such hits, plus any kept for other reasons." | TESTED | `src/recall/assemble.rs:with_ordinary_companions`; `ordinary_companions_are_one_per_contradicted_hit_and_never_duplicated` in `src/recall/assemble.rs` | Edge case: an ordinary hit forced for another reason also brings a companion. Could pin: a length bound theorem in Hotlist/Recall.lean. |
| Q-50a | 240 | lambo_recall / Contradiction warnings | "A contradicting concept that is in the result only for this reason carries `companion_of`" | TESTED | `a_shown_ordinary_contradicted_hit_brings_its_contradicting_concept`, `a_venerable_contradicted_hit_below_the_cut_is_still_forced` in `src/recall/assemble.rs`; `src/mcp/server/tools/recall.rs:309` |  |
| Q-50b | 240 | lambo_recall / Contradiction warnings | "One that ranked in by itself carries the same line but not the key." | CONTRADICTED | `src/recall/assemble.rs:917` (`forced` seeded from every forced companion), :1076; `a_companion_already_in_the_result_is_not_duplicated` in `src/recall/assemble.rs` | Beside a Canonical or Venerable hit the companion always carries `companion_of` and holds no slot, even when it would rank in. Doc wrong (detail.rs:153 comment too). |
| Q-51 | 240 | lambo_recall / Contradiction warnings | "the warning line names it by id and quotes its first 80 characters either way, and the line is in `warnings` too." | TESTED | `a_companion_cut_by_the_budget_is_still_named_on_its_target` in `src/recall/assemble.rs`; `excerpts_are_one_bounded_line` in `src/recall/format.rs`; `src/recall/format.rs:CONTRADICTION_EXCERPT_CHARS` | Whitespace collapsed, `…` appended when cut. |
| Q-52 | 241 | lambo_recall / Contradiction warnings | "it goes once newer supporting evidence ages in, or once the contradicting concept is removed." | PROVEN | `hotPayloads_nil_of_lapsed` in `Hotlist/List.lean`; `lapsed_not_forced` in `Hotlist/Recall.lean`; tests `revalidation_drops_the_entry_when_newer_evidence_arrives_or_ages_in`, `revalidation_drops_the_entry_when_the_contradicting_concept_is_collected` in `src/daemon/contradiction/tests.rs` | The model takes the predicate `check` as a parameter; the Rust predicate is `contradiction_at` at the caller's `now`. |
| Q-53a | 241 | lambo_recall / Contradiction warnings | "and the contradicted hit keeps its rank." | CODE-ONLY | `src/recall/assemble.rs:score_of` (no payload input), as Q-53b; related `emit_sublist` in `TopK.lean` | `emit_sublist` proves only that emission keeps rank order. That the warning moves no hit rests on the code that scores without the payload (Q-53b). Could pin: model the score as independent of the hot-list payload in `Hotlist/Recall.lean`. |
| Q-53b | 241 | lambo_recall / Contradiction warnings | "It changes no status or score" | CODE-ONLY | `src/recall/assemble.rs:score_of` (no payload input); `src/daemon/contradiction.rs` (pure detector) | Could pin: assemble test comparing scores with and without a payload. |
| Q-54a | 242 | lambo_recall / Contradiction warnings | "A contradiction stays inside its session" | PROVEN | `contradictionAt_sound` (`sameSession`) in `Conflict/Contradiction.lean` |  |
| Q-54b | 242 | lambo_recall / Contradiction warnings | "(cross-session `against` is refused)" | CODE-ONLY | `src/memory/writes.rs` ~765 (cross-session refusal) | Could pin: a write test refusing a cross-session `against`. |
| Q-55 | 242 | lambo_recall / Contradiction warnings | "another contradicted hit needs a merged slot of its own, and when it gets one, the concept beside it is added past `top_k`." | TESTED | `an_ordinary_contradicted_hit_must_earn_its_merged_slot` in `src/recall/layered/tests.rs`; `src/recall/layered.rs:is_forced`, `is_pending` | Cut at `top_k` 1; shown at 2, with the companion holding no slot. |
| Q-56 | 242 | lambo_recall / Contradiction warnings | "Each still needs its own relevance to pass the layer's floor" | TESTED | `src/recall/layered.rs` rule 1; layered contradiction test in `src/memory/tests/contradiction.rs` (asserts the floored companion is not shown) |  |
| Q-57 | 242 | lambo_recall / Contradiction warnings | "a floored contradicting concept is still named on the hit's line, which starts with the layer's name." | CONTRADICTED | `src/recall/layered.rs:845` (`prefixed` on warnings only), :947 `block_with_meta` (unprefixed lines) | The prefix is in `warnings` and on response-level annotations in `src/recall/layered.rs:845-849`, not in the context block or on a hit's own annotations. Doc wrong. |
| Q-58 | 242 | lambo_recall / Contradiction warnings | "the layer's contradiction line stays in `warnings`, prefixed with the layer's name." | CODE-ONLY | `src/recall/layered.rs` warnings loop and `prefixed` | Could pin: a layered test with a deduped contradicted copy. |
| Q-59 | 243 | lambo_recall / Contradiction warnings | "An answer by graph traversal ... lists dependents and carries no contradiction or conflict warnings" | CODE-ONLY | `src/recall/dispatch.rs:try_structural_with` (only the load-bearing banner and the traversal headline) | Could pin: dispatch test with a contradicted dependent. |
| Q-60 | 244 | lambo_recall / Contradiction warnings | "The contradicting concept shows only that line." | CONTRADICTED | `src/recall/assemble.rs:548-647` (every shown hit renders banner, rests-on, possibly superseded, superseded, reservation lines) | Only hot-list payload lines are missing for a pulled-in concept. Doc wrong. |
| Q-61 | 244 | lambo_recall / Contradiction warnings | "a concept that contradicts it is not pulled in after it (one level, so a chain cannot grow the result)" | TESTED | `a_contradicted_companion_brings_nothing_further`, `a_forced_companion_brings_nothing_further` in `src/recall/assemble.rs` |  |
| Q-62 | 244 | lambo_recall / Contradiction warnings | "a recall that matches it directly shows them." | CODE-ONLY | `src/daemon/mod.rs:996` (payloads revalidated for expanded members) | Could pin: assemble test with the companion in the expanded set. |
| Q-63 | 245 | lambo_recall / Contradiction warnings | "A concept that contradicts a Venerable or Canonical one is never collected by garbage collection while that one holds its status" | TESTED | `contradicting_a_venerable_or_canonical_concept_is_protected`, `demoting_the_target_makes_the_contradicting_concept_collectable` in `src/daemon/gc/tests/contradictions.rs`; related `protected_not_collectable`, `isProtected` in `Gc.lean` | `contradictsPromoted` is a Boolean input to `Gc.lean`; its computation in `src/daemon/gc.rs:contradicts_a_promoted_concept` is not modelled, so the theorem does not entail the claim. Could pin: derive `contradictsPromoted` from edges and statuses in `Gc.lean`. |
| Q-64 | 245 | lambo_recall / Contradiction warnings | "even after the warning itself has lapsed because newer evidence arrived: protection follows the status, not the warning." | CODE-ONLY | `src/daemon/gc.rs:contradicts_a_promoted_concept` (reads edge and status only) | Could pin: GC test with an outweighed contradiction of a Venerable target. |
| Q-65 | 245 | lambo_recall / Contradiction warnings | "a concept is also kept while it is the correction recall shows for a contradicted concept of any status that is still in memory" | TESTED | `src/daemon/gc.rs:live_corrections`; `the_live_correction_of_an_ordinary_concept_survives` in `src/daemon/gc/tests/contradictions.rs`, `gc_keeps_the_correction_while_the_contradicted_fact_is_here` in `src/memory/tests/contradiction.rs` | GC asks the detector, not the hot list, so it also protects a correction the #196 budget hides; chain anchoring unstated. |
| Q-66 | 245 | lambo_recall / Contradiction warnings | "ending when the contradicted concept is collected or newer evidence outweighs the contradiction" | TESTED | `the_protection_lapses_once_the_contradicted_concept_is_gone`, `the_protection_lapses_once_the_contradiction_is_outweighed` in `src/daemon/gc/tests/contradictions.rs` |  |
| Q-67 | 245 | lambo_recall / Contradiction warnings | "two concepts that only contradict each other keep neither alive." | TESTED | `concepts_that_only_contradict_each_other_keep_neither_alive` in `src/daemon/gc/tests/contradictions.rs` | Pair and 3-cycle. Could pin: add `liveCorrection` derivation to Gc.lean. |
| Q-68 | 246 | lambo_recall / Contradiction warnings | "The two lines are annotation kinds `contradiction` (on the hit) and `contradicts` (on the concept beside it)" | CODE-ONLY | `src/recall/detail.rs:AnnotationKind`; `src/mcp/server/trace.rs:335-339` | Could pin: ledger test asserting both kinds. |
| Q-69 | 246 | lambo_recall / Contradiction warnings | "on the `--ledger` recall line, which also gains `contradiction_warning`." | CODE-ONLY | `src/mcp/server/trace.rs:432` | The key is always present as a boolean. |
| Q-70 | 246 | lambo_recall / Contradiction warnings | "`structuredContent` carries the hits without annotations (only `companion_of`, above)" | CODE-ONLY | `src/mcp/server/tools/recall.rs:288-345` | Could pin: MCP test asserting no `annotations` key. |

### lambo_recall: rests on a contradicted concept

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| Q-71 | 248 | lambo_recall / Memories that rest on a contradicted concept | "When a hit's own `depends_on` cites a concept that is contradicted, by exactly the rule above, recall warns on the hit" | TESTED | `src/daemon/contradiction.rs:stale_citations_memo` (calls `contradiction_at_with`); `a_hit_citing_a_contradicted_concept_is_warned_and_nothing_else_changes` in `src/recall/assemble.rs`, `a_concept_citing_a_contradicted_concept_is_stale` in `src/daemon/contradiction/tests.rs` | Could pin: define `staleCitations` over `contradictionAt` in Conflict/Contradiction.lean. |
| Q-72 | 255 | lambo_recall / Memories that rest on a contradicted concept | "A `parent_of` link does not, and neither does a chain" | TESTED | `only_a_direct_dependency_citation_counts` in `src/daemon/contradiction/tests.rs` |  |
| Q-73 | 255 | lambo_recall / Memories that rest on a contradicted concept | "A concept gets no line for a concept it contradicts itself." | TESTED | `the_contradicting_concept_is_not_stale_on_its_own_target`, `a_self_contradicting_citer_is_not_stale_when_a_newer_contradictor_wins` in `src/daemon/contradiction/tests.rs` |  |
| Q-74 | 256 | lambo_recall / Memories that rest on a contradicted concept | "no hit is added, kept past `top_k` or moved, and neither the cited concept nor the concept contradicting it is pulled in" | TESTED | `a_hit_citing_a_contradicted_concept_is_warned_and_nothing_else_changes` in `src/recall/assemble.rs` | Checks ids, scores and `companion_of`, also for a Venerable cited concept. |
| Q-75 | 257 | lambo_recall / Memories that rest on a contradicted concept | "One line per contradicted concept the hit cites, in the order of the cited concepts' ids, at most 3." | TESTED | `several_stale_citations_are_bounded_and_in_id_order` in `src/recall/assemble.rs`; `src/recall/format.rs:STALE_CITATION_LINES` |  |
| Q-76 | 257 | lambo_recall / Memories that rest on a contradicted concept | "A hit that cites more adds one line after them, such as `⚠ Rests on 2 more contradicted concepts`" | TESTED | `several_stale_citations_are_bounded_and_in_id_order` in `src/recall/assemble.rs`; `src/recall/format.rs:rests_on_more_warning` |  |
| Q-77 | 258 | lambo_recall / Memories that rest on a contradicted concept | "it appears on the first recall after the `against` write" | CODE-ONLY | `src/recall/assemble.rs:stale_citation_lines` (reads the graph at recall `now`) | Means after the write is applied (writes apply in the background). Could pin: memory test with `lambo_stats` wait then recall. |
| Q-78 | 258 | lambo_recall / Memories that rest on a contradicted concept | "it goes as soon as the contradiction lapses." | TESTED | `a_cited_concept_supported_after_its_contradiction_is_not_stale` in `src/daemon/contradiction/tests.rs` |  |
| Q-79 | 258 | lambo_recall / Memories that rest on a contradicted concept | "once it is old enough, the concept is no longer contradicted and no hit warns about it." | TESTED | `a_cited_concept_supported_after_its_contradiction_is_not_stale` in `src/daemon/contradiction/tests.rs` |  |
| Q-80 | 258 | lambo_recall / Memories that rest on a contradicted concept | "it also shows when that list's contradiction budget (#196) has dropped the cited concept's own entry" | CODE-ONLY | `src/recall/assemble.rs:stale_citation_lines` (never reads the hot list) | Could pin: assemble test with an empty payload map and a contradicted cited concept (the existing tests already pass no payloads, so this is near). |
| Q-81 | 259 | lambo_recall / Memories that rest on a contradicted concept | "the lines stay in `warnings`, and hits, scores, order and `top_k` are unchanged." | TESTED | `a_hit_citing_a_contradicted_concept_is_warned_and_nothing_else_changes` in `src/recall/assemble.rs` | The budget cut itself is not exercised there. |
| Q-82 | 260 | lambo_recall / Memories that rest on a contradicted concept | "It stays inside its session" | CODE-ONLY | `src/daemon/contradiction.rs:direct_citation` (same session) | Could pin: cross-session citation test. |
| Q-83 | 260 | lambo_recall / Memories that rest on a contradicted concept | "a layer hit's line starts with the layer's name in a merged recall" | CONTRADICTED | `src/recall/layered.rs:845, :947` | Prefixed only in `warnings`, not in the context block. Doc wrong. |
| Q-84 | 260 | lambo_recall / Memories that rest on a contradicted concept | "and a dependency question (graph traversal) carries none." | CODE-ONLY | `src/recall/dispatch.rs:try_structural_with` | Could pin: dispatch test with a stale citer as dependent. |
| Q-85 | 261 | lambo_recall / Memories that rest on a contradicted concept | "Its annotation kind is `rests_on_contradicted` ... `lambo session verify` reports it by that kind." | CODE-ONLY | `src/recall/detail.rs`; `src/mcp/server/trace.rs:341`; `src/session/verify.rs:185` | `src/session/verify_tests.rs:609` lists the kind; Could pin: assert verify output. |

### lambo_recall: duplicate hits

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| Q-86 | 263 | lambo_recall / Duplicate hits | "When the operator turns on `[selection] skip_redundant` (off by default" | TESTED | `the_selection_defaults_to_identical_content_only` in `src/recall/redundancy/tests.rs` |  |
| Q-87 | 263 | lambo_recall / Duplicate hits | "recall skips a hit that repeats one it already took, and the next distinct hit takes its slot" | PROVEN | `emitR_free_count`, `skipsR_spec`, `skipsR_not_emitted` in `TopK.lean`; test `a_semantic_edge_pair_keeps_the_higher_and_the_next_distinct_fills_the_slot` in `src/recall/redundancy/assembly_tests.rs` | The pair verdict is a parameter. |
| Q-88 | 263 | lambo_recall / Duplicate hits | "A repeat is the same text (spacing and invisible characters aside, case kept, whatever the two concept types)" | TESTED | `normalization_folds_whitespace_composition_and_invisibles_only`, `texts_differing_only_in_case_are_not_the_same_content`, `identical_content_across_types_is_the_same_content_signal` in `src/recall/redundancy/tests.rs` | NFC is folded too. |
| Q-89 | 263 | lambo_recall / Duplicate hits | "with `[selection] similar_signals = true` (off by default), also two concepts joined by a semantic match, or vectors at or above" | TESTED | `a_semantic_edge_either_way_is_the_edge_signal`, `the_default_ignores_a_semantic_edge_only_or_cosine_only_pair`, `a_session_without_a_contract_gives_no_cosine_evidence` in `src/recall/redundancy/tests.rs` | Config refuses `similar_signals` without `skip_redundant`. |
| Q-90 | 263 | lambo_recall / Duplicate hits | "The hit kept names what it replaced, after its id" | TESTED | `the_kept_hit_names_the_skipped_members` in `src/recall/redundancy/assembly_tests.rs` |  |
| Q-91a | 269 | lambo_recall / Duplicate hits | "Never a repeat: a pair one of which ... is suspected of replacing it" | PROVEN | `signal_suspected` in `Supersession/Recall.lean`; test `a_suspected_supersedes_edge_either_way_vetoes_every_signal` in `src/recall/redundancy/tests.rs` |  |
| Q-91b | 269 | lambo_recall / Duplicate hits | "Never a repeat: a pair one of which contradicts the other" | TESTED | `src/recall/redundancy.rs:never_redundant`; `a_contradicts_edge_either_way_vetoes_every_signal` in `src/recall/redundancy/tests.rs`, `a_contradicts_pair_is_never_skipped` in `src/recall/redundancy/assembly_tests.rs` | Could pin: a `signal_contradicts` theorem next to `signal_suspected`. |
| Q-92 | 269 | lambo_recall / Duplicate hits | "two texts that differ in an identifier ... a number, a negation, a word against its opposite ... or the order of their shared words." | TESTED | `src/recall/redundancy.rs:distinct_claims`; `distinct_claims_are_different_identifiers_digits_or_negation`, `the_review_probes_are_distinct_claims` in `src/recall/redundancy/tests.rs`, `differing_identifiers_digits_or_negation_are_never_skipped` in `src/recall/redundancy/assembly_tests.rs` | "a negation" means a different count of negation words; prefix antonyms count. Text signals are not modelled. |
| Q-93 | 270 | lambo_recall / Duplicate hits | "Never skipped: a hit kept past `top_k` for a warning, a hit with a warning line of its own ... and a Canonical hit, which carries a load-bearing line of its own; within one session's recall, the Canonical hits that fit in `top_k` are all returned." | PROVEN | `forced_mem_emitR`, `skipsR_spec`, `skipsLB_spec`, `load_bearing_fit_mem_emitLB` in `TopK.lean`; `hot_member_never_skipped` in `Hotlist/Recall.lean`; `suspected_ends_not_skipped` in `Supersession/Recall.lean`; tests `a_forced_member_is_never_skipped`, `a_duplicate_with_a_warning_of_its_own_is_not_skipped`, `a_canonical_duplicate_keeps_its_own_load_bearing_line`, `canonical_members_that_fit_are_all_shown` in `src/recall/redundancy/assembly_tests.rs` | `warns` and `lb` are parameters; `src/recall/format.rs:load_bearing` is the one predicate behind `lb`. Unstated: either end of a suspected pair is never skipped even with no line shown. |
| Q-94 | 271 | lambo_recall / Duplicate hits | "Only the first `min(20, 4 × top_k)` hits are checked" | PROVEN | `window`, `skipsR_length_le` in `TopK.lean`, pinned by `formal_constants_tests::top_k` in `src/formal_constants_tests.rs`; tests `the_window_is_four_per_slot_up_to_twenty` in `src/recall/redundancy/tests.rs`, `only_the_window_is_checked` in `src/recall/redundancy/assembly_tests.rs` | They are ordinary (non-forced) members, not hits; each is compared with at most the first 20 taken. |
| Q-95 | 271 | lambo_recall / Duplicate hits | "the label names at most three ids, then `+N more`." | TESTED | `src/recall/redundancy.rs:ALSO_MENTIONS`; `the_kept_hit_names_the_skipped_members` in `src/recall/redundancy/assembly_tests.rs` |  |
| Q-96 | 271 | lambo_recall / Duplicate hits | "Each id is an inspect focus." | CODE-ONLY | `src/recall/redundancy.rs:also_meta` (`format::short_id`) | Could pin: inspect a skipped id in a test. |
| Q-97 | 271 | lambo_recall / Duplicate hits | "The `also` items count against `max_tokens`." | TESTED | `the_mention_counts_against_max_tokens` in `src/recall/redundancy/assembly_tests.rs` |  |
| Q-98 | 272 | lambo_recall / Duplicate hits | "With the setting off, or nothing repeated among the hits checked, the result is byte-identical." | TESTED | `off_or_with_nothing_redundant_the_result_is_byte_identical`, `the_demo_golden_is_byte_identical_with_the_rule_on` in `src/recall/redundancy/assembly_tests.rs` | The emitted list is also proved (`emitR_window_zero`, `emitR_eq_emit_of_no_redundant_pair` in TopK.lean), but no theorem covers the rendered bytes. |
| Q-99a | 272 | lambo_recall / Duplicate hits | "the order of the hits kept are unchanged." | PROVEN | `emitR_sublist` in `TopK.lean` |  |
| Q-99b | 272 | lambo_recall / Duplicate hits | "Scores ... are unchanged." | CODE-ONLY | `src/recall/assemble.rs:emitted` (selection never touches scores) | Could pin: compare scores with the rule on and off. |
| Q-100 | 273 | lambo_recall / Duplicate hits | "In `structuredContent`, the hit kept carries `skipped_redundant` ... no other hit has the key." | CODE-ONLY | `src/mcp/server/tools/recall.rs:331-336` | The DetailedRecall wire is tested in `the_kept_hit_names_the_skipped_members`; Could pin: an MCP test. |
| Q-101 | 273 | lambo_recall / Duplicate hits | "The web portal's `/api/recall` and the `--ledger` recall line carry the same key." | CODE-ONLY | `src/mcp/server/trace.rs:391-397`; `src/recall/detail.rs` (serde) | Could pin: ledger test. |
| Q-102 | 273 | lambo_recall / Duplicate hits | "In a layered recall each session skips inside its own hits, and the `also` items follow `from <session>`" | CODE-ONLY | `src/recall/layered.rs` rule 3 and meta order | Could pin: layered render test. |
| Q-103 | 273 | lambo_recall / Duplicate hits | "carried as `also_skipped_redundant` ... That key is absent when no merged copy skipped anything." | CODE-ONLY | `src/recall/redundancy.rs:also_in_meta`, `copy_skips_json`; `src/mcp/server/tools/recall.rs:338-342` | Could pin: MCP layered test. |

### lambo_recall: possibly superseded

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| Q-104 | 275 | lambo_recall / Possibly superseded, not declared | "A newer fact written without `against` used to leave the older one ranking with no warning." | NOT CHECKABLE | history | Style: history in normative text. |
| Q-105a | 275 | lambo_recall / Possibly superseded, not declared | "of the same type (`logic`, `constraint` or `observation`), which the merge refused because their identifiers differ" | PROVEN | `candidate_conditions` in `Supersession/Suspected.lean`; tests `the_pair_predicate`, `the_type_and_scope_conditions` in `src/graph/suspected/tests.rs` | Doc omits the same-repo-scope and not-settled conditions that the theorem also lists. |
| Q-105b | 275 | lambo_recall / Possibly superseded, not declared | "a write that is a near vector match of an older concept" | CODE-ONLY | `src/graph/suspected.rs` (hit at or above `semantic_match_threshold`) | Cosines are given in the model. Could pin: a hybrid write test at the threshold. |
| Q-106 | 275 | lambo_recall / Possibly superseded, not declared | "and whose text differs from it in one value after the predicate" | TESTED | `src/graph/suspected/slot.rs:one_span_value_slot`; `one_span_and_value_slot`, `the_first_cue` in `src/graph/suspected/tests.rs` | Lean keeps `slot` abstract. |
| Q-107 | 275 | lambo_recall / Possibly superseded, not declared | "When both are in the same result, the older hit says so" | PROVEN | `pss_sound`, `pss_newer`, `pss_not_on_newer` in `Supersession/Recall.lean`; test `the_older_hit_is_warned_when_both_are_shown` in `src/recall/assemble/tests/suspected.rs` |  |
| Q-108 | 282 | lambo_recall / Possibly superseded, not declared | "It is Lambo's reading of two texts, not a writer's `against`." | PROVEN | `contradictions_ignore_suspected` in `Supersession/Pass.lean` |  |
| Q-109 | 282 | lambo_recall / Possibly superseded, not declared | "A change before the predicate is a different thing ... and so are two values changed at once." | TESTED | `one_span_and_value_slot` in `src/graph/suspected/tests.rs` |  |
| Q-110 | 282 | lambo_recall / Possibly superseded, not declared | "The later concept, by the date its fact is about ... is the possible replacement; two concepts dated alike are not flagged." | PROVEN | `candidate_dir`, `candidate_tie`, `datedAt_backfill` in `Supersession/Suspected.lean`; test `direction_and_ties` in `src/graph/suspected/tests.rs` |  |
| Q-111 | 283 | lambo_recall / Possibly superseded, not declared | "The line is on the older hit only when the newer concept is in the same result, at most one line per hit (the newest replacement)." | PROVEN | `pss_sound`, `pss_newest` in `Supersession/Recall.lean`; tests `one_end_shown_is_byte_identical`, `at_most_one_line_per_hit`, `the_newest_replacement_is_named` in `src/recall/assemble/tests/suspected.rs` |  |
| Q-112a | 283 | lambo_recall / Possibly superseded, not declared | "it changes no ... status" | PROVEN | `probesFor_ignore_suspected`, `contradictions_ignore_suspected` in `Supersession/Pass.lean` |  |
| Q-112b | 283 | lambo_recall / Possibly superseded, not declared | "Nothing is added, kept past `top_k` or moved for it, and it changes no score ... merge or garbage collection." | TESTED | `one_end_shown_is_byte_identical` in `src/recall/assemble/tests/suspected.rs`; `the_edge_confers_nothing` in `src/graph/suspected/tests.rs`; `a_suspicion_saves_no_orphan_and_lapses_with_it`, `a_suspicion_carries_no_reachability`, `suspecting_a_promoted_concept_protects_nothing` in `src/daemon/gc/tests/suspected.rs` | With `skip_redundant` on, either end is never skipped, so a pair can change which hits fill slots. |
| Q-113 | 284 | lambo_recall / Possibly superseded, not declared | "The line is shown under an embedding contract whose trigger precision was measured at 0.90 or better: BGE-M3 (0.96 on the held-out labelled pairs)." | NOT CHECKABLE | `src/recall/suspected.rs:VALIDATED_CONTRACTS` (0.96); `evidence/issue-198-trigger/README.md` | Evidence README: held-out 95% lower bound 0.81, "does not yet prove 0.90". The gate itself is tested (`the_line_follows_the_gate`). |
| Q-114a | 284 | lambo_recall / Possibly superseded, not declared | "the pair is only in the structured field below." | PROVEN | `annotate_field` in `Supersession/Recall.lean`; test `with_the_line_off_only_the_field_is_set` in `src/recall/assemble/tests/suspected.rs` | The gate is a Boolean in the model. |
| Q-114b | 284 | lambo_recall / Possibly superseded, not declared | "Under EmbeddingGemma 2, not yet measured" | CODE-ONLY | `src/recall/suspected.rs:VALIDATED_CONTRACTS` (no EmbeddingGemma 2 row) | Could pin: `shows_line` test on an EmbeddingGemma 2 contract. |
| Q-115 | 284 | lambo_recall / Possibly superseded, not declared | "can show it for every contract (`on`) or none (`off`)." | TESTED | `src/recall/suspected.rs:shows_line`; `the_line_follows_the_gate` in `src/memory/tests/suspected.rs` |  |
| Q-116a | 285 | lambo_recall / Possibly superseded, not declared | "Writing an explicit `against` or `depends_on` between the two removes it" | PROVEN | `settle_clears` in `Supersession/Suspected.lean`; test `record_settle_and_pairs` in `src/graph/suspected/tests.rs` |  |
| Q-116b | 285 | lambo_recall / Possibly superseded, not declared | "and so does collecting either concept." | TESTED | `a_suspicion_saves_no_orphan_and_lapses_with_it` in `src/daemon/gc/tests/suspected.rs` | Could pin: Supersession/Suspected.lean has no node-removal operation. |
| Q-117 | 285 | lambo_recall / Possibly superseded, not declared | "Only new writes are flagged; `lambo canon suspected` reports the pairs an existing store already holds." | CODE-ONLY | `src/graph/suspected.rs:record_refused_hits`, called only from the hybrid write in `src/graph/hybrid.rs:1908`; `src/cli/canon_suspected.rs` (`suspected::scan`) | Could pin: CLI test on a pre-existing store. |
| Q-118 | 286 | lambo_recall / Possibly superseded, not declared | "It never makes a memory stale: the stale-citation line above follows declared contradictions only." | CODE-ONLY | `src/daemon/contradiction.rs:direct_citation` (Dependency only), `contradiction_at` (Contradicts only) | Could pin: stale test with only a suspected edge. |
| Q-119 | 287 | lambo_recall / Possibly superseded, not declared | "(absent when there is no pair, so other responses are unchanged)" | CONTRADICTED | `src/recall/assemble.rs:possibly_superseded_by` (filters to shown); `one_end_shown_is_byte_identical` in `src/recall/assemble/tests/suspected.rs`; `pss_sound` in `Supersession/Recall.lean` | Also absent when a pair exists but the newer concept is not in the result. Doc wrong. |
| Q-120 | 287 | lambo_recall / Possibly superseded, not declared | "the ledger line gains `possibly_superseded`." | CODE-ONLY | `src/mcp/server/trace.rs:446-449` | Added only when true. Could pin: ledger test. |
| Q-121 | 287 | lambo_recall / Possibly superseded, not declared | "`lambo session verify` reports the kind either way." | CODE-ONLY | `src/session/verify.rs:187, :671` | Could pin: verify test with the line off. |
| Q-122 | 287 | lambo_recall / Possibly superseded, not declared | "A derive receipt says `N possible undeclared supersession(s) flagged` when a write flagged one." | TESTED | `src/writeq/execution.rs:183`; `src/writeq/tests/receipts.rs:253` |  |

### lambo_recall: superseded concepts

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| Q-123 | 289 | lambo_recall / Superseded concepts | "When the operator turns on `canonization_supersede` (off by default" | PROVEN | `off_agrees`, `off_no_demotion` in `Supersession/Pass.lean`, default pinned by `formal_constants_tests::supersession`; tests `canonization_supersede_defaults_off_and_parses_from_the_file` in `src/config.rs`, `default_off_changes_nothing` in `src/canon/eval/tests/supersession.rs` |  |
| Q-124 | 289 | lambo_recall / Superseded concepts | "once the contradicting concept has earned its own newer support (dependents from at least three other interactions, newer than the Canonical concept's latest support" | PROVEN | `verdict_sound`, `stage2Since` (Supersession/Pass.lean, 3 origins and coverage pinned by `formal_constants_tests::supersession`); tests `newer_support_for_the_contradicting_concept_demotes_the_canonical_one`, `older_support_does_not_count`, `support_at_the_watermark_instant_does_not_count` in `src/canon/eval/tests/supersession.rs` | Integer dates, coverage by cross-multiplication. "with enough spread" hides 0.3 coverage of min(session extent, window). Cooldowns and pair rule omitted. |
| Q-125 | 289 | lambo_recall / Superseded concepts | "the canonization cycle demotes the Canonical concept to ordinary memory." | PROVEN | `legal_demotion_unique` in `Canon.lean`; `applySup_legal` in `Supersession/Pass.lean` | "ordinary memory" means status None. |
| Q-126 | 289 | lambo_recall / Superseded concepts | "A contradiction with no newer support never demotes anything" | PROVEN | `verdict_sound`, `applySup_untouched` in `Supersession/Pass.lean`; test `an_assertion_alone_never_demotes` in `src/canon/eval/tests/supersession.rs` |  |
| Q-127 | 289 | lambo_recall / Superseded concepts | "and the contradicting concept is not promoted by it." | PROVEN | `applySup_rank_le`, `applySup_untouched` in `Supersession/Pass.lean` |  |
| Q-128 | 289 | lambo_recall / Superseded concepts | "while it is not Canonical again, a recall that matches the demoted concept shows its history" | PROVEN | `supersededLine_canonical` in `Supersession/Recall.lean`; test `a_superseded_hit_carries_its_history_without_being_forced` in `src/memory/tests/supersession.rs` |  |
| Q-129 | 295 | lambo_recall / Superseded concepts | "it never pulls the concept into a result or past `top_k`" | TESTED | `a_superseded_hit_carries_its_history_without_being_forced` in `src/memory/tests/supersession.rs` |  |
| Q-130 | 295 | lambo_recall / Superseded concepts | "it counts toward `max_tokens` like any line" | CODE-ONLY | `src/recall/assemble.rs` (line pushed into the block) | Could pin: budget test with a superseded hit. |
| Q-131 | 295 | lambo_recall / Superseded concepts | "it quotes the superseding concept only while that concept is still in memory (the id names it either way)." | CODE-ONLY | `src/recall/format.rs:superseded_warning`; `src/recall/assemble.rs:same_session_concept` | Could pin: format test with `by_content` None. |
| Q-132 | 295 | lambo_recall / Superseded concepts | "A later budget demotion replaces it." | PROVEN | `budget_clears` in `Supersession/Recall.lean` | The line disappears; no budget line replaces it. Reword. |
| Q-133 | 295 | lambo_recall / Superseded concepts | "Its annotation kind is `superseded` (portal REST API and `--ledger` line)." | CODE-ONLY | `src/recall/detail.rs`; `src/mcp/server/trace.rs:340` | Could pin: ledger test. |
| Q-134 | 295 | lambo_recall / Superseded concepts | "`lambo_inspect` on the concept ends its canonization section with `last demotion <time>: superseded by` ... or `budget`." | CODE-ONLY | `src/canon/explain.rs:589-623` | Could pin: explain test. |
| Q-135 | 295 | lambo_recall / Superseded concepts | "waits at Venerable: `lambo_inspect` shows `held: contradicted by <id> with newer evidence`." | TESTED | `src/canon/explain.rs:510`; `a_venerable_that_would_be_superseded_is_held_at_venerable`, `a_superseded_concept_is_not_re_promoted_in_the_same_cycle` in `src/canon/eval/tests/supersession.rs` | Lean has only `held_off`. Could pin: a positive `held` theorem in Supersession/Pass.lean. |
| Q-136 | 295 | lambo_recall / Superseded concepts | "Support written by the agent that declared a contradiction never counts for the concept it contradicted" | TESTED | `the_declarer_cannot_defend_against_its_own_contradiction` in `src/canon/eval/tests/supersession.rs` | Lean leaves attribution out. Unstated: an ambiguous declarer means the pair is not probed. |
| Q-137 | 295 | lambo_recall / Superseded concepts | "with one writer (or agents sharing an `agent_id`) only another agent's support can release it." | CODE-ONLY | `src/canon/supersession.rs:264-283` (evidence the declarer wrote is excluded by agent equality) | Consequence of Q-136. Could pin: a single-agent supersession test. |

### lambo_recall: layered sessions

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| Q-138 | 297 | lambo_recall / Layered sessions | "`lambo_recall` reads both in one call and merges them under one `max_tokens` budget." | CODE-ONLY | `src/recall/layered.rs` rule 4 (one `fit_blocks`) | Could pin: layered budget test. |
| Q-139 | 297 | lambo_recall / Layered sessions | "A layer hit's block names its session, and a memory found in both keeps the session's own copy and names the other" | CODE-ONLY | `src/recall/layered.rs` rule 3 (nearest tier's copy, `also <id> in <session>`) | Could pin: layered dedupe render test. |
| Q-140 | 305 | lambo_recall / Layered sessions | "Every hit of a layered session carries `session` in `structuredContent.hits[]`" | CODE-ONLY | `src/mcp/server/tools/recall.rs:326-328` |  |
| Q-141 | 305 | lambo_recall / Layered sessions | "An unlayered session's hits never carry `session`, and its answer is unchanged by layering." | CODE-ONLY | `src/mcp/server/tools/recall.rs` (`layered` flag) |  |
| Q-142 | 306 | lambo_recall / Layered sessions | "`hits` is in merged order, which is not monotone in `score`." | CODE-ONLY | `src/recall/layered.rs` rule 2 (key `w / r`) |  |
| Q-143 | 307 | lambo_recall / Layered sessions | "A recall with `scope = "general"` adds one warning" | CODE-ONLY | `src/mcp/server/tools/recall.rs:238-245` | Text matches the doc. |
| Q-144 | 307 | lambo_recall / Layered sessions | "A direct read of a layer draws on the layer's own `per_session_rps`; a merged recall draws only on the addressed session's." | CODE-ONLY | `src/mcp/server/layers.rs:LayerRead::Merged`, `LayerRead::Direct` | Could pin: rate-limit test on a scoped read. |
| Q-145 | 308 | lambo_recall / Layered sessions | "A layer that is not serving right now leaves a merged recall to the session's own hits with one warning" | TESTED | `src/recall/layered.rs:865`; `src/recall/layered/tests.rs:710` |  |
| Q-146 | 308 | lambo_recall / Layered sessions | "A `scope` naming it is refused: retryably ... as permanent, telling you to ask the operator" | TESTED | `a_layer_lookup_says_why_the_layer_is_not_served` in `src/mcp/serve/tests/registry/layered.rs`; `src/mcp/server/response.rs:layer_unavailable` | Held elsewhere, detaching and erasing are retryable; failed and erased are permanent. |
| Q-147 | 309 | lambo_recall / Layered sessions | "A layer's warnings start with its name, such as `[general] `." | TESTED | `src/recall/layered.rs:prefixed`; `src/memory/tests/contradiction.rs:341` |  |
| Q-148 | 309 | lambo_recall / Layered sessions | "A truncated layer block's marker reads `lambo_inspect <id> (scope general)`." | TESTED | `a_truncated_layer_first_block_names_its_scope` in `src/recall/layered/tests.rs` |  |
| Q-149 | 310 | lambo_recall / Layered sessions | "on a layered session without `scope` it reads the session itself and says its layers were not searched." | CODE-ONLY | `src/mcp/server/tools/recall.rs:246-253` |  |
| Q-150 | 311 | lambo_recall / Layered sessions | "A layer's scores are never mixed into `top_legs`, and a layer gets no `confidence`." | TESTED | `layer_top_legs_skip_an_unavailable_layer_and_report_a_traversal` in `src/memory/tests/top_legs.rs`, `a_layered_recall_keeps_the_layers_top_legs_apart` in `src/mcp/server/tests/top_legs.rs` |  |
| Q-151 | 311 | lambo_recall / Layered sessions | "one that answered a dependency question by traversal has one with both scores `null`." | TESTED | `layer_top_legs_skip_an_unavailable_layer_and_report_a_traversal` in `src/memory/tests/top_legs.rs` | Asserts `TopLegs::default()`. |
| Q-152 | 312 | lambo_recall / Layered sessions | "Every recall line carries `top_legs`" | TESTED | `the_recall_line_always_has_top_legs` in `src/mcp/server/tests/top_legs.rs` |  |
| Q-153 | 314 | lambo_recall / Layered sessions | "An unavailable layer has a `null` count." | TESTED | `a_layered_recall_keeps_the_layers_top_legs_apart` in `src/mcp/server/tests/top_legs.rs` (asserts `{"general": null}`) |  |

### lambo_recall: recall by image or vector

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| Q-154 | 316 | lambo_recall / Recall by image or by vector | "With no text the keyword leg finds nothing and recent interactions are left out" | CODE-ONLY | `src/daemon/mod.rs:Route::recent_leg` (skipped on `ByVector` with blank text) | Could pin: a recall-by-vector test with no text. |
| Q-155 | 316 | lambo_recall / Recall by image or by vector | "A structural question such as "what depends on X" is answered by the blended recall here, not by graph traversal" | CODE-ONLY | `src/daemon/mod.rs:Route::routes_structural` (`Text` and `Layer` only) | Could pin: by-vector test with a marker in the text. |
| Q-156 | 319 | lambo_recall / Recall by image or by vector | "The image and the vector are not stored and not cached" | CODE-ONLY | `src/memory/reads.rs:recall_by_detailed` (a fresh recall cache, discarded after the call; the query-embedding cache is not used) | Could pin: cache test after a by-vector recall. |

### lambo_recall: reading a layer hit

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| Q-157 | 351 | Reading a layer hit | "`"rustydocs"` is refused unless it is this session or a configured layer." | CODE-ONLY | `src/mcp/server/tools/scope.rs:resolve_scope` | Could pin: MCP test with an unknown scope. |
| Q-158 | 352 | Reading a layer hit | "An empty string is not the same as omitting `scope`." | CODE-ONLY | `src/mcp/server/tools/scope.rs:resolve_scope` (empty string matches nothing and is refused) | Hides the rule; say it is refused. |
| Q-159 | 353 | Reading a layer hit | "Scoped recall renders the selected session's context alone, without `from general` on its blocks." | CODE-ONLY | `src/mcp/server/tools/recall.rs` (`LayeredRecall::single`) |  |
| Q-160 | 354 | Reading a layer hit | "Through a layered endpoint, every structured hit still carries `session`, regardless of `scope`." | CODE-ONLY | `src/mcp/server/tools/recall.rs:326` |  |
| Q-161 | 357 | Reading a layer hit | "A direct layer read through the project's endpoint also supplies a warning naming the layer" | CODE-ONLY | `src/mcp/server/tools/recall.rs:238-245` |  |
| Q-162 | 359 | Reading a layer hit | "a scoped read of `general` does not redirect later unscoped writes." | CODE-ONLY | `src/mcp/server/tools/scope.rs:target` (resolved per call) | Could pin: write after a scoped read. |

### lambo_derive: concepts and durable names

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| D-01 | 365 | lambo_derive / A concept is one fact, stated atomically and short | "short enough that a later restatement of the same fact matches it instead of minting a new node" | NOT CHECKABLE | none | Guidance; depends on the embedder and on wording. |
| D-02 | 365 | lambo_derive / A concept is one fact, stated atomically and short | "it never matches anything, so every such write creates a node and the graph fills with one-off prose" | NOT CHECKABLE | none | Statistical claim. |
| D-03 | 372 | lambo_derive / Durable names | "The name is registered atomically with the concept actually written, including an existing canonical match." | TESTED | `durable_names_survive_restart_and_address_existing_concepts` in `src/memory/tests/citations.rs`; `durable_names_on_the_wire_resolve_and_conflicts_write_nothing` in `src/mcp/server/tests/citations.rs` |  |
| D-04 | 372 | lambo_derive / Durable names | "It survives restart" | TESTED | `names_normalize_survive_restart_and_remain_reserved_after_collection` in `src/graph/graph/names/tests.rs` |  |
| D-05 | 372 | lambo_derive / Durable names | "is normalized by the same algorithm as canonical keys (case, Unicode composition, token order and stemming)" | CONTRADICTED | `name_key` in `src/graph/graph/names.rs:30`; `key_perm`, `key_sep_alike`, `key_lower`, `camel_not_lower`, `key_stop_segment`, `issue290_stopword` in `Canonical.lean` | List is incomplete: the key also drops stopwords and invisible characters, treats `-`, `_` and spaces alike, and splits camelCase, so case is not fully ignored. |
| D-06a | 372 | lambo_derive / Durable names | "permanently bound to one concept identity" | PROVEN | `names_permanent`, `resolve_never_rebinds` in `Names.lean`; `names_normalize_survive_restart_and_remain_reserved_after_collection` in `src/graph/graph/names/tests.rs` | Model has no transaction rollback and no retired aliases. |
| D-06b | 372 | lambo_derive / Durable names | "A name is session-local" | TESTED | `snapshot_refuses_duplicate_normalized_names_and_cross_session_records` in `src/graph/graph/names/tests.rs` | Not modelled. Could pin: a session field in `Names.lean`. |
| D-07 | 372 | lambo_derive / Durable names | "a conflicting name or concept key refuses the whole write" | TESTED | `a_conflicting_normalized_name_is_refused_before_any_write` in `src/memory/tests/citations.rs`; `durable_names_on_the_wire_resolve_and_conflicts_write_nothing` in `src/mcp/server/tests/citations.rs`; related `declare_no_shadow` in `Names.lean` | A conflict that appears after the ack settles `failed` (`a_named_intent_conflict_is_consumed_as_failed_without_blocking_replay`). Could pin: a whole-write refusal step in `Names.lean`. |
| D-08 | 372 | lambo_derive / Durable names | "Empty normalized names and names shaped as UUIDs or eight hexadecimal characters are refused." | TESTED | `names_cannot_shadow_concepts_observations_or_identifiers` in `src/graph/graph/names/tests.rs`; `name_key` in `src/graph/graph/names.rs:30`; `nameKey_all_stop` in `Canonical.lean` covers the stopword-only case | UUID means any form `Uuid::parse_str` accepts. The id-shaped refusal is in the `nameKey` definition but no theorem states it. Could pin: a lemma "idShaped implies nameKey = none" in `Canonical.lean`. |
| D-09 | 372 | lambo_derive / Durable names | "Ordinary text size and character limits apply." | CODE-ONLY | `name_key` calls `check_size` in `src/graph/graph/names.rs:31`; `wire_citations` in `src/mcp/server/tools/write.rs` | Could pin: an MCP test with an oversized name. |
| D-10 | 374 | lambo_derive | "Resolution remains exact and unambiguous, with identity pinned when the call is accepted and checked again at apply and restart replay." | TESTED | `an_unconsumed_named_derive_replays_its_binding_after_restart`, `a_replayed_citation_re_resolves_and_settles_applied_or_failed` in `src/memory/tests/citations.rs` | Could pin: a Names.lean step for pin-then-recheck. |
| D-11 | 374 | lambo_derive | "A name whose target has been removed is refused and stays reserved; it never creates an alias Entity" | PROVEN | `names_permanent`, `resolve_never_rebinds`, `resolve_collected` in `Names.lean`; `a_name_citation_whose_target_disappears_after_ack_fails_without_alias_creation` in `src/memory/tests/citations.rs` | Model abstracts transactions. |
| D-12 | 374 | lambo_derive | "An old ID belonging to a reviewed retired alias is refused for writes and identifies the intended replacement instead of redirecting silently." | TESTED | `repaired_alias_ids_remain_inspectable_and_refuse_new_citations` in `src/mcp/server/tests/citations.rs`; `Resolved::Retired` in `src/surface/resolve.rs` | The test asserts "retired" in the write refusal; the replacement is asserted only on inspect. Could pin: assert the replacement id in the refusal text. |

### lambo_derive: citing (depends_on)

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| D-13a | 376 | lambo_derive / Citing what a concept rests on | "its dependents count toward its blast radius" | TESTED | `a_citation_makes_the_cited_concept_load_bearing` in `src/graph/cite/tests.rs` |  |
| D-13b | 376 | lambo_derive / Citing what a concept rests on | "and its canonization evidence, and recall warns before work that would break it" | CODE-ONLY | `src/canon/stage1.rs:146` (`Edge::dependence`, which a citation's `Dependency` edge is); `src/recall/format.rs:blast_radius_warning` | Could pin: a stage-1 test counting a cited concept's dependents. |
| D-14 | 376 | lambo_derive / Citing what a concept rests on | "its full node id in the hyphenated form, its durable name or its exact content" | CONTRADICTED | `resolve_reference_scoped` in `src/surface/resolve.rs:226-254` | Content is matched by canonical key (case, order, stemming, stopwords), not exactly. |
| D-15 | 376 | lambo_derive / Citing what a concept rests on | "Any other hex string, such as a longer prefix or the unhyphenated form, is read as text." | TESTED | `only_the_hyphenated_id_and_exactly_eight_hex_characters_are_ids` in `src/graph/cite/tests.rs` |  |
| D-16 | 376 | lambo_derive / Citing what a concept rests on | "Legacy RAM-local synonyms must first be migrated before they can be used as durable citation names" | TESTED | `every_reference_form_writes_the_same_one_edge` in `src/graph/cite/tests.rs` | A synonym is refused as Missing. |
| D-17 | 378 | lambo_derive / Citing what a concept rests on | "Each reference must match **exactly one concept that already exists in this session**." | TESTED | `every_bad_reference_is_refused_with_its_kind_and_nothing_is_written` in `src/graph/cite/tests.rs` |  |
| D-18a | 378 | lambo_derive / Citing what a concept rests on | "matches nothing, matches several concepts, is an interaction's id, names the concept itself, or would close a dependency loop refuses the whole call" | TESTED | `every_bad_reference_is_refused_with_its_kind_and_nothing_is_written` in `src/graph/cite/tests.rs`; related `batch_acyclic` in `Cite.lean` | `batch_acyclic` proves the gate keeps acyclicity, not the refusal itself. Could pin: a Cite.lean lemma that a closing edge is refused. |
| D-18b | 378 | lambo_derive / Citing what a concept rests on | "with a `reference refused` error that says which reference and why, and nothing is written" | TESTED | `a_bad_reference_is_refused_before_the_ack_with_its_reason` in `src/mcp/server/tests/citations.rs` |  |
| D-19 | 378 | lambo_derive / Citing what a concept rests on | "A call cannot cite a concept it creates itself" | CODE-ONLY | `src/graph/cite.rs:478` (each reference resolves against the graph before the call's own writes) | Could pin: a test citing a concept created in the same call. |
| D-20 | 379 | lambo_derive / Citing what a concept rests on | "a reference never matches by substring, and a missing reference is never created" | TESTED | `a_bad_reference_is_refused_before_the_ack_with_its_reason` in `src/mcp/server/tests/citations.rs` | A substring of the ruling is refused as missing. |
| D-21 | 380 | lambo_derive / Citing what a concept rests on | "is refused with `is in scope "general"; cross-session citations are not recorded`" | TESTED | `src/surface/resolve/tests.rs:317`; `a_cross_session_citation_or_edge_is_refused_with_its_id` in `src/mcp/server/tests/scoped_writes.rs` |  |
| D-22 | 381 | lambo_derive / Citing what a concept rests on | "write fails on its receipt instead of linking something else; the same holds when a write waiting in the queue is applied after a restart" | TESTED | `a_reference_that_changes_after_the_ack_refuses_at_the_commit` in `src/graph/cite/tests.rs`; `a_cited_concept_removed_between_the_ack_and_the_commit_fails_the_receipt`, `a_replayed_citation_re_resolves_and_settles_applied_or_failed` in `src/memory/tests/citations.rs` | Could pin: a pin/recheck model. |
| D-23 | 382 | lambo_derive / Citing what a concept rests on | "Sending the same citation again reinforces the one dependency rather than adding another." | TESTED | `a_resent_citation_reinforces_one_edge` in `src/graph/cite/tests.rs` |  |
| D-24 | 383 | lambo_derive / Citing what a concept rests on | "that citation is dropped (the merge already ties the two) and counted as a reinforcement; the rest of the call applies" | TESTED | `a_similarity_merge_into_the_cited_target_drops_that_citation` in `src/memory/tests/citations.rs`; `a_similarity_merge_keeps_the_contradiction` in `src/graph/cite/against_tests.rs` | "Merged" means a new node joined by a `Semantic` edge, not one node. |

### lambo_derive: against

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| D-25 | 385 | lambo_derive / Saying an existing concept is wrong | "the direction comes from this write, not from which concept is older" | TESTED | `against_writes_one_contradicts_edge_newer_to_older` in `src/graph/cite/against_tests.rs` |  |
| D-26a | 385 | lambo_derive / Saying an existing concept is wrong | "and never later than when it is written" | PROVEN | `declaredAt_le_createdAt` in `Conflict/Contradiction.lean` | Holds for the effective date `declared_at`; the stored about-time can be later. |
| D-26b | 385 | lambo_derive / Saying an existing concept is wrong | "(sending it again does not re-date it)" | TESTED | `re_sending_a_contradiction_does_not_re_date_or_re_attribute_it` in `src/daemon/contradiction/tests.rs`; related `declaredAt_resend` in `Conflict/Contradiction.lean` |  |
| D-27a | 385 | lambo_derive / Saying an existing concept is wrong | "it adds no dependent and no blast radius" | TESTED | `against_writes_one_contradicts_edge_newer_to_older` in `src/graph/cite/against_tests.rs` |  |
| D-27b | 385 | lambo_derive / Saying an existing concept is wrong | "changes no score or promotion stage on its own" | CODE-ONLY | related `off_agrees` in `Supersession/Pass.lean` | Could pin: a score/stage comparison test with and without `against`. |
| D-28 | 385 | lambo_derive / Saying an existing concept is wrong | "does not make a conflict line (a conflict stays about concurrent edits)" | TESTED | `an_against_write_by_another_agent_raises_no_conflict` in `src/memory/tests/against.rs` |  |
| D-29 | 385 | lambo_derive / Saying an existing concept is wrong | "so a contradicted load-bearing concept gets the short-lived high-risk alert" | TESTED | `a_fresh_contradiction_fires_the_high_risk_alert_on_a_high_value_target` in `src/daemon/events.rs` |  |
| D-30a | 385 | lambo_derive / Saying an existing concept is wrong | "a concept contradicting a Venerable or Canonical one is kept while that one holds its status" | TESTED | `contradicting_a_venerable_or_canonical_concept_is_protected`, `demoting_the_target_makes_the_contradicting_concept_collectable` in `src/daemon/gc/tests/contradictions.rs` | Could pin: extend `Gc.lean` with the protection. |
| D-30b | 385 | lambo_derive / Saying an existing concept is wrong | "a concept is kept while recall shows it as the correction of a contradicted concept that is still in memory (#197)" | TESTED | `the_live_correction_of_an_ordinary_concept_survives`, `the_protection_lapses_once_the_contradicted_concept_is_gone`, `the_protection_lapses_once_the_contradiction_is_outweighed` in `src/daemon/gc/tests/contradictions.rs` | Could pin: `Gc.lean`. |
| D-30c | 385 | lambo_derive / Saying an existing concept is wrong | "two concepts that only contradict each other keep neither alive" | TESTED | `concepts_that_only_contradict_each_other_keep_neither_alive` in `src/daemon/gc/tests/contradictions.rs` |  |
| D-31 | 385 | lambo_derive / Saying an existing concept is wrong | "Two concepts may contradict each other." | TESTED | `mutual_contradiction_is_allowed` in `src/graph/cite/against_tests.rs` |  |
| D-32 | 385 | lambo_derive / Saying an existing concept is wrong | "Each reference is resolved exactly like a citation, by the id recall shows, the full node id or the exact content" | CONTRADICTED | `resolve_reference_scoped` in `src/surface/resolve.rs` | Omits durable names, which lines 374 and 429 accept; content matches by canonical key. |
| D-33 | 385 | lambo_derive / Saying an existing concept is wrong | "citing and contradicting one concept in one call is refused; separate writes may do both" | TESTED | `citing_and_contradicting_one_concept_in_one_call_is_refused` in `src/graph/cite/against_tests.rs` and `src/mcp/server/tests/against.rs`; `inspect_lists_every_edge_between_one_pair` in `src/surface/neighbourhood.rs` (both from separate writes); related `not_cited_and_contradicted` in `Cite.lean` | The theorem proves only that a batch that passes the check does not both cite and contradict one concept; the refusal and "separate writes may do both" rest on the tests. |
| D-34 | 385 | lambo_derive / Saying an existing concept is wrong | "is refused as "cross-session contradictions are not recorded"" | TESTED | `a_cross_session_contradiction_is_refused_in_both_directions` in `src/mcp/server/tests/scoped_writes.rs`; `src/types/reference.rs:496` |  |
| D-35 | 385 | lambo_derive / Saying an existing concept is wrong | "A concept is never merged by similarity into one it names in `against` (#193)" | TESTED | `a_near_twin_declared_against_is_not_merged_into` in `src/memory/tests/against.rs`; `merge_guard` in `src/graph/hybrid.rs` | Could pin: a merge-guard predicate in a model. |
| D-36 | 385 | lambo_derive / Saying an existing concept is wrong | "Sending it again reinforces the one edge." | TESTED | `against_writes_one_contradicts_edge_newer_to_older` in `src/graph/cite/against_tests.rs` |  |
| D-37 | 385 | lambo_derive / Saying an existing concept is wrong | "At most 8 per concept and 32 per call, counted apart from `depends_on`." | TESTED | `against_has_its_own_budget` in `src/graph/cite/against_tests.rs`; `the_against_limits_are_bad_params` in `src/mcp/server/tests/against.rs`; golden maxItems 8 in `src/mcp/server/tests/tool_schemas.golden.json` |  |

### lambo_derive: replacement candidates

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| D-38 | 387 | lambo_derive / Replacement candidates | "A hybrid derive's settled receipt therefore lists, for each concept the write created, the existing concepts it most likely replaces" | TESTED | `a_reworded_predecessor_is_listed_and_nothing_is_recorded`, `a_canonical_match_lists_nothing`, `a_sync_derive_lists_nothing` in `src/graph/hybrid/tests/replacement.rs` | "Settled" here means applied. |
| D-39 | 390 | lambo_derive / Replacement candidates | "1 replacement candidate(s): existing concepts this write may replace (nothing recorded; cite one in against on a later call only if it really is replaced)" | CODE-ONLY | `ReplacementReport::describe` in `src/graph/suspected/replacement.rs`; CLI form pinned at `src/cli/mod.rs:720` | Matches the code. Could pin: an MCP receipt text test. |
| D-40a | 394 | lambo_derive / Replacement candidates | "0.93 under EmbeddingGemma 2" | TESTED | `merge_threshold_applies_unless_switched_off` in `src/embed/calibration_tests.rs` | Only for the EG2 Q8 768-dim contract. |
| D-40b | 394 | lambo_derive / Replacement candidates | "the calibrated one where it applies: 0.85 under BGE-M3" | CODE-ONLY | `SEMANTIC_MATCH_THRESHOLD_DEFAULT` in `src/graph/hybrid.rs:238` | Imprecise: 0.85 is the configured default, not calibrated; there is no BGE-M3 row. Other rows: Qwen3 0.89/0.90, Jina v3 0.86. Could pin: a test of the BGE-M3 effective threshold. |
| D-41 | 394 | lambo_derive / Replacement candidates | "of the same session, the same type, `logic`, `constraint` or `observation`, and the same recorded repository scope, with no `against` or `depends_on` between the two" | PROVEN | `selectF_mem` with `eligiblePair` in `Supersession/Suspected.lean`; `type_and_eligibility`, `repository_scope_must_match`, `an_already_cited_concept_is_not_listed` in `src/graph/suspected/replacement_tests.rs` |  |
| D-42 | 394 | lambo_derive / Replacement candidates | "today only a path-like `resource` records one, so it never excludes a candidate" | CODE-ONLY | `src/graph/suspected/replacement.rs:29-31` | Could pin: a test that Logic concepts have `repo_scope` None. |
| D-43 | 394 | lambo_derive / Replacement candidates | "Never a concept the same call wrote or re-derived, or an image concept." | PROVEN | `selectF_mem` (not in skip; `eligiblePair` refuses `old.image`) in `Supersession/Suspected.lean`; `ranking_cap_and_the_calls_own_concepts` in `src/graph/hybrid/tests/replacement.rs`; `never_itself_another_session_an_image_or_a_non_concept` in `src/graph/suspected/replacement_tests.rs` |  |
| D-44a | 394 | lambo_derive / Replacement candidates | "The concept the write merged with is listed, marked `merged`" | TESTED | `the_merged_with_concept_is_listed_and_marked` in `src/graph/hybrid/tests/replacement.rs`; `the_merged_mark_on_the_wire_text_and_ledger` in `src/graph/suspected/replacement_tests.rs` | Could pin: `merged` field in `selectF_mem`. |
| D-44b | 394 | lambo_derive / Replacement candidates | "When several concepts tie for the merge, each is marked." | TESTED | `every_tied_merge_target_is_marked_merged` in `src/graph/hybrid/tests/replacement.rs` |  |
| D-45 | 394 | lambo_derive / Replacement candidates | "A merge refused because a candidate was not a concept lists nothing." | TESTED | `a_refused_merge_lists_nothing` in `src/graph/hybrid/tests/replacement.rs` |  |
| D-46 | 394 | lambo_derive / Replacement candidates | "A pair flagged possibly superseded is listed too." | TESTED | `a_suspected_pair_is_listed_too` in `src/graph/hybrid/tests/replacement.rs` |  |
| D-47a | 394 | lambo_derive / Replacement candidates | "At most 3 per new concept" | PROVEN | `selectF_length` with `limit = 3` in `Supersession/Suspected.lean`; `ordering_cap_and_dedup` in `src/graph/suspected/replacement_tests.rs` |  |
| D-47b | 394 | lambo_derive / Replacement candidates | "closest first" | TESTED | `ordering_cap_and_dedup` in `src/graph/suspected/replacement_tests.rs` | Order is by definition (`sortKept`) only. Could pin: a sortedness lemma for `selectF`. |
| D-48 | 394 | lambo_derive / Replacement candidates | "They come from the hits the write already reads, so a concept written in the same call as the new one is never listed." | TESTED | `ranking_cap_and_the_calls_own_concepts` in `src/graph/hybrid/tests/replacement.rs` | The "so" is misleading: the exclusion is the `skip` list. |
| D-49a | 395 | lambo_derive / Replacement candidates | "The list adds no edge" | TESTED | `a_reworded_predecessor_is_listed_and_nothing_is_recorded`, `below_the_floor_lists_nothing_and_writes_the_same` in `src/graph/hybrid/tests/replacement.rs` |  |
| D-49b | 395 | lambo_derive / Replacement candidates | "changes no score, merge, canonization or recall" | CODE-ONLY | `src/graph/suspected/replacement.rs:select` (takes `&Graph`, runs after the commit at `src/graph/hybrid.rs:1928`, and its list goes only to the receipt) | Could pin: a recall comparison test with and without candidates. |
| D-50a | 396 | lambo_derive / Replacement candidates | "A candidate dated after the new concept is listed but marked `newer`" | PROVEN | `selectF_mem` (newer iff `new.dated < old.dated`) in `Supersession/Suspected.lean`; `a_later_dated_candidate_is_marked_newer_both_ways_and_a_tie_is_not` in `src/graph/suspected/replacement_tests.rs` |  |
| D-50b | 396 | lambo_derive / Replacement candidates | "Two concepts with the same date are not marked." | PROVEN | `selectF_tie_not_newer` in `Supersession/Suspected.lean`; same test |  |
| D-51 | 396 | lambo_derive / Replacement candidates | "it may replace this write, not the other way round, so never cite it in `against`" | PROVEN | `selectF_newer_never_replaced_by_new` in `Supersession/Suspected.lean` |  |
| D-52 | 396 | lambo_derive / Replacement candidates | "Each concept is dated by its write's `event_time`, never later than when it was written" | CODE-ONLY | `dated_at` in `src/graph/suspected.rs` | Model takes `dated` abstractly. Could pin: a clamp lemma as in `Conflict/Contradiction.lean`. |
| D-53 | 397 | lambo_derive / Replacement candidates | "each candidate with `id` (the 8-hex id recall shows, which `against` accepts), `node_id`, `excerpt`, `cosine` and `new_id`" | TESTED | `the_settled_receipt_lists_replacement_candidates`, `the_piggybacked_receipt_carries_them_too` in `src/mcp/server/tests/replacement.rs` |  |
| D-54a | 397 | lambo_derive / Replacement candidates | "counted as each row's serialized JSON, with the true `total`" | TESTED | `the_receipt_report` in `src/graph/suspected/replacement_tests.rs` |  |
| D-54b | 397 | lambo_derive / Replacement candidates | "The rows are bounded at 2048 bytes per receipt" | CODE-ONLY | `REPLACEMENT_RECEIPT_BYTES` in `src/graph/suspected/replacement.rs:96` | The test uses the constant, so 2048 is not pinned. Could pin: assert the literal. |
| D-55 | 397 | lambo_derive / Replacement candidates | "a receipt recovered after a restart keeps only its summary" | CODE-ONLY | `src/writeq/replay.rs:269` (a consumed row is restored as `AppliedAfterRestart(summary, None, None)`) | Analogue tested for stale reports: `stale_dependencies_survive_restart_but_receipt_payload_does_not`. Could pin: same test for candidates. |
| D-56 | 397 | lambo_derive / Replacement candidates | "`lambo derive` prints the same lines" | TESTED | `src/cli/mod.rs:700-725`; `the_merged_mark_on_the_wire_text_and_ledger`, `the_newer_mark_on_the_wire_text_and_ledger` in `src/graph/suspected/replacement_tests.rs` | Ledger keys covered by the same tests. |

### lambo_derive: background write and ordering

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| D-57 | 399 | lambo_derive / This call returns before the write is applied | "Lambo validates your input, fixes this write's place in the session's order, and answers" | CODE-ONLY | `derive_impl` in `src/mcp/server/tools/write.rs` | "Session's order" is per-agent lane order. Could pin: covered by D-64a model. |
| D-58 | 399 | lambo_derive / This call returns before the write is applied | "A warm derive against a local BGE-M3 embedder went from a 14 ms call to a 0.05 ms call this way" | NOT CHECKABLE | none | Historical measurement. |
| D-59 | 401 | lambo_derive / This call returns before the write is applied | "piggybacked onto your next tool response as a `write receipts:` text block" | CONTRADICTED | `attach_receipts` in `src/mcp/server/response.rs:291` | The header is `write receipts (your earlier writes, now settled):`, at most 8 per response. |
| D-60 | 401 | lambo_derive / This call returns before the write is applied | "fetchable at any time by passing the receipt to [`lambo_stats`](#lambo_stats)" | CONTRADICTED | `RECEIPT_RETENTION`, `MAX_RETAINED_RECEIPTS` in `src/writeq/receipts.rs:48`, `:142`; `Receipts::evict` in `src/writeq/receipts.rs:943` | A settled receipt expires 300 s after it settles, or sooner once more than 4096 receipts are held: `Receipts::evict` in `src/writeq/receipts.rs:943` counts unsettled entries too and removes the oldest settled ones first, in issue order. |
| D-61 | 402 | lambo_derive / This call returns before the write is applied | "If you need a write visible to your very next read, pass the receipt to `lambo_stats` with a `wait_ms` first." | CODE-ONLY | `RECEIPT_WAIT_MAX` = 34 s in `src/writeq/receipts.rs:178` | Could pin: a wait test asserting visibility. |
| D-62 | 403 | lambo_derive / This call returns before the write is applied | "within about a second on the default settings" | TESTED | `src/config.rs:841` (`backend_flush_interval` 1 s) |  |
| D-63 | 403 | lambo_derive / This call returns before the write is applied | "A clean shutdown loses none while the store is healthy." | PROVEN | `no_silent_loss`, `close_ok_no_drop` in `Flush/Loop.lean`; `shutdown_exactly_one` in `Drain/Spec/Close.lean` | Concurrency is not modelled. Was `shutdown_no_silent_loss`, stated over the worker before #295. |
| D-64a | 405 | lambo_derive | "Writes you send one after another are applied in that order, whatever other agents are doing through the same server." | PROVEN | `runW_ord` in `Drain/Spec/Worker.lean`; `lane_fifo` in `Receipts.lean`; `held_writes_are_retried_without_a_new_write_even_when_the_lane_is_full` in `src/writeq/pipeline_tests/hold.rs` | Within one serve, per `agent_id`. Concurrency is not modelled. |
| D-64b | 405 | lambo_derive | "Writes you send one after another are applied in that order, whatever other agents are doing through the same server." | CONTRADICTED | `src/writeq/replay.rs:spawn_replay` (`tokio::spawn`: the replay does not pass through admission, and admission does not wait for it) | Across a restart, a new write can apply before an earlier write still owed to the replay. |
| D-65 | 405 | lambo_derive | "two overlapping calls can be accepted in either order, and Lambo does not invent one for you" | NOT CHECKABLE | none | Concurrency is outside every model. |
| D-66 | 405 | lambo_derive | "Duplicate detection is unaffected: the embedding still happens before the insert." | CODE-ONLY | plan then commit in `src/graph/hybrid.rs` | Could pin: an async-derive duplicate test. |

### lambo_derive: writing to a layer

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| D-67 | 407 | lambo_derive / Writing to a layer | "`lambo_record_action`, `lambo_derive_image`, `lambo_reserve` and `lambo_saints` take the same `scope`." | TESTED | `each_tool_acts_on_its_scope_and_on_this_session_without_one` in `src/mcp/server/tests/scoped_writes.rs` |  |
| D-68 | 409 | lambo_derive / Writing to a layer | "A value that names neither this session nor one of its layers is refused before the ack" | TESTED | `an_unknown_scope_is_refused_before_the_ack_on_every_tool` in `src/mcp/server/tests/scoped_writes.rs`; `src/mcp/server/tools/scope.rs:79` |  |
| D-69 | 409 | lambo_derive / Writing to a layer | "A credential that does not reach the layer gets a generic refusal." | TESTED | `a_scoped_write_is_refused_for_a_grant_that_does_not_reach_the_layer` in `src/mcp/server/tests/scoped_writes.rs` |  |
| D-70 | 410 | lambo_derive / Writing to a layer | "**Writes to different sessions have no ordering between them**" | CODE-ONLY | one pipeline per session in `src/mcp/server/tools/scope.rs` | A non-guarantee. |
| D-71 | 410 | lambo_derive / Writing to a layer | "Within one session the order is kept as always." | PROVEN | `runW_ord` in `Drain/Spec/Worker.lean` | Per agent, within one serve (see D-64b). |
| D-72a | 411 | lambo_derive / Writing to a layer | "Every reference must name a concept in the session the write goes to." | TESTED | `a_cross_session_citation_or_edge_is_refused_with_its_id`, `a_cross_session_contradiction_is_refused_in_both_directions` in `src/mcp/server/tests/scoped_writes.rs` |  |
| D-72b | 411 | lambo_derive / Writing to a layer | "is refused the same way rather than copied into `general`" | TESTED | `a_layer_write_checks_every_concept_and_never_copies_the_project_in` in `src/mcp/server/tests/scoped_writes.rs` |  |
| D-72c | 411 | lambo_derive / Writing to a layer | "No edge joins two sessions." | CODE-ONLY | `src/graph/graph.rs:record_edge` (refuses an edge whose session, or either end, is not in this graph) | Could pin: a graph invariant check across sessions. |
| D-73 | 412 | lambo_derive / Writing to a layer | "refuses an entry that is a bare relative path" | TESTED | `a_relative_path_is_refused_in_a_layer`, `a_layers_own_server_refuses_relative_paths`, `a_layer_refuses_an_action_text_that_is_a_relative_path` in `src/mcp/server/tests/scoped_writes.rs` | Message continues past the quoted fragment in `src/mcp/server/tools/scope.rs:510`. |
| D-74 | 412 | lambo_derive / Writing to a layer | "Absolute paths, URLs, `git@host:path` remotes, domain-led names (`github.com/x/README.md`), domain and library names" | TESTED | `bare_relative_paths_are_told_from_prose_ids_and_absolute_paths` in `src/surface/validate.rs` | Every class the page lists is in the table. |
| D-75 | 413 | lambo_derive / Writing to a layer | "The ack adds a line, `written to session 'general'; writes to different sessions have no ordering between them`, and `session: "general"` in `structuredContent`." | TESTED | `each_tool_acts_on_its_scope_and_on_this_session_without_one` in `src/mcp/server/tests/scoped_writes.rs`; `scoped_ack_line` in `src/mcp/server/tools/scope.rs:617` |  |
| D-76 | 413 | lambo_derive / Writing to a layer | "Another project's server, and `general`'s own address, never hand it out, even to the same `agent_id`" | TESTED | `two_projects_sharing_an_agent_id_get_only_their_own_layer_receipts` in `src/mcp/server/tests/scoped_writes.rs` |  |
| D-77 | 413 | lambo_derive / Writing to a layer | "A response carries at most 8 receipts across the session and its layers, each with receipts waiting getting at least one." | TESTED | `the_piggyback_budget_is_shared_across_pipelines` in `src/mcp/server/tests/scoped_writes.rs`; `MAX_PIGGYBACK_RECEIPTS` in `src/writeq/receipts.rs:277` | "At least one" holds while there are 8 or fewer pipelines. Could pin: a Receipts.lean budget lemma. |
| D-78 | 414 | lambo_derive / Writing to a layer | "A scoped write draws one request from the layer's own `per_session_rps`." | TESTED | `a_scoped_write_spends_one_layer_token` in `src/mcp/server/tests/scoped_writes.rs` |  |
| D-79 | 414 | lambo_derive / Writing to a layer | "A layer that closes or loses its lease while the call holds it, before the write is admitted, or loses its lease before the ack," | TESTED | `losing_the_layers_lease_mid_call_is_a_clear_refusal`, `a_lease_lost_between_the_gate_and_the_ack_is_refused` in `src/mcp/server/tests/scoped_writes.rs` | Message literal pinned at `scoped_writes.rs:1336`. |
| D-80 | 414 | lambo_derive / Writing to a layer | "A layer that closes cleanly after the write was admitted still applies it, so that call is acked" | TESTED | `a_layer_that_closes_after_the_submit_acks_with_a_warning` in `src/mcp/server/tests/scoped_writes.rs` |  |
| D-81a | 414 | lambo_derive / Writing to a layer | "A scoped `lambo_derive_image` embeds the image without holding the layer, then takes it back" | TESTED | `a_scoped_image_embed_holds_nothing_of_the_layer` in `src/mcp/server/tests/scoped_writes.rs` |  |
| D-81b | 414 | lambo_derive / Writing to a layer | "its configuration refusals name the layer's settings" | CODE-ONLY | `derive_image_impl` in `src/mcp/server/tools/derive_image.rs` | Could pin: a scoped canonical-strategy refusal test. |
| D-82 | 415 | lambo_derive / Writing to a layer | "An unlayered session accepts only its own name as `scope`, and a call without one answers exactly as before." | TESTED | `unscoped_calls_on_an_unlayered_session_are_byte_identical` in `src/mcp/server/tests/scoped_writes.rs` |  |

### lambo_derive: embedder dependence and held writes

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| D-83a | 417 | lambo_derive / A derive needs the embedder | "on the default configuration it needs it for every write" | CONTRADICTED | `derive_embeds` in `src/memory/reads.rs:273`; `a_store_without_vector_search_takes_an_over_long_concept` in `src/memory/tests/context_limit.rs` | Only on a store with vector search; on a store without one a hybrid derive embeds nothing. |
| D-83b | 417 | lambo_derive / A derive needs the embedder | "a concept is stored with its embedding or it is not stored at all" | CONTRADICTED | same as D-83a | Same missing condition: hybrid on `MemoryStore` creates 1, embeds 0. |
| D-84 | 417 | lambo_derive / A derive needs the embedder | "is not applied and not lost: its intent stays in place and its receipt answers `pending_replay`" | PROVEN | `outage_holds` in `Drain/Spec/Close.lean`; `a_write_reached_during_an_in_session_embedder_outage_is_not_consumed` in `src/memory/tests/replay.rs` | Was TESTED. The theorem: the write is held, appends nothing, answers `pending_replay` and stays owed. |
| D-85 | 417 | lambo_derive / A derive needs the embedder | "The server holds that agent's later writes behind it, also `pending_replay`, so none applies ahead of it" | TESTED | `an_outage_in_session_holds_the_agents_later_writes_behind_the_owed_one` in `src/memory/tests/replay.rs` | Was PROVEN on `runW_ord`. `runW_ord` (`Drain/Spec/Worker.lean`) keeps the agent's settled, running, held and queued writes in admission order, so none of its later writes settles ahead of the held one, and `held_at_close` (`Drain/Spec/Close.lean`) proves every held write answers `pendingReplay`; that the worker holds the later writes, not leaves them queued (`pending`), is `startW`'s `parkQueued` arm, which no result states. Concurrency is not modelled. |
| D-86 | 417 | lambo_derive / A derive needs the embedder | "re-attempts the held writes, oldest first, in the background" | TESTED | `held_writes_are_retried_without_a_new_write_even_when_the_lane_is_full` in `src/writeq/pipeline_tests/hold.rs` | Was PROVEN. `retry_settles_head` in `Drain/Spec/Worker.lean` shows a retry is always enabled and what it settles, not that the server runs it: the retry timer is not modelled (as T-43c says). |
| D-87 | 417 | lambo_derive / A derive needs the embedder | "a second after the outage, the wait doubling after each failed attempt up to 30 seconds" | CODE-ONLY | `held_retry_backoff` in `src/writeq/execution.rs:603`; `HYBRID_IO_TIMEOUT` in `src/graph/hybrid.rs:263` | 1, 2, 4, 8, 16, 30 s, from the end of the failed attempt. Could pin: a unit test of `held_retry_backoff(1..=7)`. |
| D-88 | 417 | lambo_derive / A derive needs the embedder | "a write that never embeds costs one attempt (itself up to 30 seconds) per cycle of at most a minute" | CODE-ONLY | `src/writeq/execution.rs:held_retry_backoff` (capped at `HYBRID_IO_TIMEOUT`); `src/graph/hybrid.rs:HYBRID_IO_TIMEOUT` (30 s, the one deadline over a write's embeds and lookups) | 30 s wait plus 30 s attempt. Could pin: same unit test. |
| D-89a | 417 | lambo_derive / A derive needs the embedder | "Sending another write, or one that is refused, does not retry them sooner." | TESTED | `new_writes_do_not_retry_a_held_write_before_its_backoff` in `src/writeq/pipeline_tests/hold.rs` | Covers new writes only. |
| D-89b | 417 | lambo_derive / A derive needs the embedder | "Sending another write, or one that is refused, does not retry them sooner." | CODE-ONLY | `src/writeq/admission.rs:637-641`, `:891-899` | Refused-write half. Could pin: a test with a refused write during the backoff. |
| D-90 | 417 | lambo_derive / A derive needs the embedder | "Once the embedder is back they apply in order and answer `applied`, whether or not you write again." | TESTED | `held_writes_are_retried_without_a_new_write_even_when_the_lane_is_full` in `src/writeq/pipeline_tests/hold.rs` | Could pin: `retry_settles_head` plus a timer model. |
| D-91 | 417 | lambo_derive / A derive needs the embedder | "Writes still held when the session closes answer `intent_durable`" | PROVEN | `held_at_close` in `Drain/Spec/Close.lean`; `an_outage_in_session_holds_the_agents_later_writes_behind_the_owed_one` in `src/memory/tests/replay.rs` | Was TESTED. `close_unflushed` if the final flush fails, and since #345 for a held write whose intent a background flush dead-lettered (`a_close_with_an_empty_tail_does_not_vouch_for_a_dead_lettered_intent`), as the page now says; the theorem states all three. |
| D-92 | 417 | lambo_derive / A derive needs the embedder | "the next serve of the session re-attempts them in order" | PROVEN | `sessionW_then_serve_order` in `Drain/Spec/Worker.lean`; `an_outage_in_session_holds_the_agents_later_writes_behind_the_owed_one` in `src/memory/tests/replay.rs` | Per agent, writes of one process. The page now says this is for the held writes answered `intent_durable`: a dead-lettered one has no saved intent to replay (#345). |
| D-93 | 417 | lambo_derive / A derive needs the embedder | "Other agents' writes are not held." | TESTED | `a_held_write_applies_before_the_agents_next_write_once_the_embedder_is_back` in `src/memory/tests/replay.rs` | Others still share queue caps and the pipeline-wide lookup streak, and meet the same outage. Could pin: a per-agent lemma in `Drain/Spec/Worker.lean`. |
| D-94 | 417 | lambo_derive / A derive needs the embedder | "one timeout is a fact about that write and settles it `failed`" | PROVEN | `lookupTimeout_settles` in `Drain/Spec/Close.lean`; `a_lookup_timeout_in_session_settles_failed_and_holds_nothing` in `src/memory/tests/replay.rs` | Was TESTED. The streak is a parameter of the model's hold decision (`heldErrW`), not counted by it. |
| D-95a | 417 | lambo_derive / A derive needs the embedder | "Three in a row with nothing applied between mean the store is slow for every write, so the third [...] is held like an embedder outage" | PROVEN | `timeout_held_iff`, `outage_holds` in `Drain/Spec/Close.lean`; `a_lookup_timeout_run_holds_the_third_write_and_its_retry_settles_it` in `src/memory/tests/replay.rs`; `REPLAY_LOOKUP_TIMEOUT_LIMIT` in `src/writeq/replay.rs:89` | Was TESTED. `timeout_held_iff` hands a first attempt that is at least the third lookup timeout since the last commit to the worker as an outage, and `outage_holds` holds a write that meets one; together they entail the claim. The streak counts every agent's writes, and a retry of a held write is not counted. "The store is slow for every write" is the reason, not a checkable claim. Split from D-95 (2026-11-23). |
| D-95b | 417 | lambo_derive / A derive needs the embedder | "and every later write's first attempt that times out before a write applies, is held like an embedder outage" | PROVEN | `timeout_held_iff`, `outage_holds` in `Drain/Spec/Close.lean`; `a_lookup_timeout_between_a_commit_and_its_settle_settles_failed` in `src/memory/tests/replay.rs`; `a_lookup_timeout_between_a_commit_and_its_ok_arm_settles_failed` in the same file; `src/writeq/execution.rs` (`lookup_streak >= REPLAY_LOOKUP_TIMEOUT_LIMIT` holds every first attempt at or past the limit; `WorkerCommit` resets the streak inside the commit's critical section) | Was CODE-ONLY, with the reset in the settle block, after the commit, so a timeout between a commit and its settle counted toward the old run (#346, `streak_old_counts_across_commit`); the first fix's reset in the `Ok` arm left a narrower stretch after the commit (`streak_okArm_counts_across_commit`). Since the fix the reset is in the commit's graph-lock hold, so "before a write applies" means before its commit, with no window between them. No test covers a fourth or later timeout. `timeout_held_iff` hands such a first attempt to the worker as an outage, and `outage_holds` holds it, as for D-95a. Split from D-95 (2026-11-23). |
| D-96 | 417 | lambo_derive / A derive needs the embedder | "Held writes count toward your lane's bound, the queue's and its payload cap until they settle" | PROVEN | `runW_caps` in `Drain/Spec/Worker.lean`; `held_writes_keep_their_bytes_counted_until_they_settle`, `a_queue_full_of_held_writes_is_still_retried` in `src/writeq/pipeline_tests/hold.rs` |  |
| D-97 | 417 | lambo_derive / A derive needs the embedder | "further writes are then refused (`dropped`, saying the held ones are retried in the background) until held ones apply" | TESTED | `held_writes_are_retried_without_a_new_write_even_when_the_lane_is_full` in `src/writeq/pipeline_tests/hold.rs`; `DropReason::HeldLane` in `src/writeq/admission.rs` |  |
| D-98 | 417 | lambo_derive / A derive needs the embedder | "A write that never embeds (too large for the embed budget, say) keeps its agent's writes held for the rest of the serve" | CODE-ONLY | worker hold arm and warn in `src/writeq/execution.rs:840-875` | Log warns at each attempt. Could pin: a test with a permanently timing-out embed. |
| D-99 | 417 | lambo_derive / A derive needs the embedder | "The next serve replays only after its embedder answers one liveness embed at startup" | CODE-ONLY | liveness gate in `src/writeq/replay.rs:319-338` | If it fails the task returns and nothing retries that serve. Drain models the gate only as `live`. Could pin: a test with a dead embedder at attach. |
| D-100 | 417 | lambo_derive / A derive needs the embedder | "with `store.kind = "memory"` nothing, intents included, survives a restart" | CODE-ONLY | `MemoryStore` in `src/store/memory.rs` |  |
| D-101 | 417 | lambo_derive / A derive needs the embedder | "`pending_replay` while the replay is still owed, `applied_after_restart` once it lands" | TESTED | `an_outage_in_session_holds_the_agents_later_writes_behind_the_owed_one` in `src/memory/tests/replay.rs` |  |
| D-102 | 417 | lambo_derive / A derive needs the embedder | "Only a refusal of the content, a refusal of the write against the graph it meets" | CONTRADICTED | worker failure arm in `src/writeq/execution.rs:727-742`, `:779-797`; replay arms in `src/writeq/replay.rs:176-198`, `:734-770` | The "only" list (ending "settles the write `failed` for good") omits lookup timeouts, undecodable or malformed intents, a lost lease and other in-session errors; at replay a config error leaves the intent owed. |
| D-103 | 417 | lambo_derive / A derive needs the embedder | "a server whose embedder is down accepts reads and applies no writes" | CODE-ONLY | `derive_embeds` in `src/memory/reads.rs:273` | False on a store without vector search (D-83). Could pin: an outage test that also runs recall. |
| D-104a | 417 | lambo_derive / A derive needs the embedder | "`lambo.toml` has no `match_strategy` key and refuses one" | CODE-ONLY | file config has no such key; `MemoryBuilder::match_strategy` in `src/memory/builder.rs:297` | Could pin: a config test loading `match_strategy`. |
| D-104b | 417 | lambo_derive / A derive needs the embedder | "`lambo.toml` has no `match_strategy` key and refuses one" | PROVEN | `load_refuses_unknown` in `Resolve/Construction.lean`, `unknown_key_exit1` in `Resolve/Serve.lean` | The refusal follows from the unknown-key rule, given D-104a. |

### lambo_derive: arguments and examples

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| D-105 | 422 | lambo_derive | "Up to 64 per call" | CODE-ONLY | `MAX_CONCEPTS_PER_DERIVE` in `src/surface/limits.rs:20`; `count_cap_refusals_carry_the_shared_wording` in `src/surface/validate.rs` uses the constant | Golden schema has no maxItems on `concepts`. Could pin: assert the literal 64 or publish maxItems. |
| D-106 | 423 | lambo_derive | "Up to 16 KB, and on a store with vector search at most 8,189 bytes for a concept sent alone" | TESTED | `src/graph/hybrid/tests/planning.rs:1164` (asserts 8_189); golden maxLength 16384 | "16 KB" means 16,384 bytes. |
| D-107 | 423 | lambo_derive | "May not contain an image suffix, `[image:<id>]` in any case or spelling, which only `lambo_derive_image` builds" | TESTED | `check_no_image_suffix` tests in `src/surface/validate.rs:526-540`; `src/mcp/server/tests/tools.rs:107` |  |
| D-108 | 434 | lambo_derive | "Sending `Entity` or a non-string JSON value is refused with an error that lists the accepted values" | TESTED | `published_enum_fields_are_inlined_and_errors_list_accepted_values` in `src/mcp/server/tests/schemas.rs` | Also covers enum inlining and the image tool omitting `observation`. |
| D-109a | 427 | lambo_derive | "The hierarchy must stay acyclic" | PROVEN | `parent_gate_preserves`, `written_loadOk` in `Cite.lean` | Search not modelled; its answer is a hypothesis. |
| D-109b | 427 | lambo_derive | "refuses the whole call with "store error: parent_of would close a Hierarchical cycle (the hierarchy must stay acyclic); nothing was written"" | CODE-ONLY | `HIERARCHICAL_CYCLE_REFUSAL` in `src/surface/error.rs:12` | Could pin: an MCP test asserting the literal. |
| D-109c | 427 | lambo_derive | "A cycle the graph already shows is refused before the ack; one closed by a write applied in between is refused on the receipt." | CODE-ONLY | `reject_closing_edge` in `src/graph/derive/cycles.rs` | Could pin: an async test racing two pairs. |
| D-110 | 428 | lambo_derive | "at most 8 per concept and 32 per call" | TESTED | `the_surface_limits_are_bad_params` in `src/mcp/server/tests/citations.rs`; `the_against_limits_are_bad_params` in `src/mcp/server/tests/against.rs`; golden maxItems 8 | Same for line 429 (`against`). |
| D-111 | 445 | lambo_derive | "accepted 1 concept(s) for background write; validated and ordered, not yet applied" | CODE-ONLY | `derive_impl` in `src/mcp/server/tools/write.rs`; `recorded_under` in `src/mcp/server/response.rs:127` | Example matches code. Could pin: a golden ack test. |
| D-112 | 452 | lambo_derive | "`created` and `matched` are **absent** rather than empty." | CODE-ONLY | `derive_impl` structured content in `src/mcp/server/tools/write.rs` | Could pin: assert the keys are absent in an MCP test. |
| D-113 | 463 | lambo_derive | "Its receipt, once applied, ends with `; 1 citation(s) recorded`." | TESTED | `src/memory/tests/citations.rs:152` | Imprecise: later clauses can follow (`derive_sentence_of`, `src/writeq/execution.rs:155-185`). |
| D-114 | 463 | lambo_derive | "A call without `depends_on` answers exactly as before." | TESTED | `a_derive_without_citations_is_unchanged` in `src/memory/tests/citations.rs` |  |
| D-115 | 465 | lambo_derive | "It is not an error: the call succeeded, the write did not." | CODE-ONLY | `derive_impl` dropped branch in `src/mcp/server/tools/write.rs` | Could pin: an MCP test forcing a full lane. |

### lambo_derive: name, wait, then cite

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| D-116 | 485 | Name, wait, then cite | "The name and concept are written together." | TESTED | `durable_names_survive_restart_and_address_existing_concepts` in `src/memory/tests/citations.rs` |  |
| D-117 | 493 | Name, wait, then cite | "Recall hits (including merged layered recalls) expose up to three durable display names in normalized-key order" | CODE-ONLY | `src/graph/graph/names.rs:display_names` (`take(3)` over the names in key order) | The render paths are tested (`layered_recall_surfaces_durable_names_in_context_and_structured_hits` in `src/mcp/server/tests/layered.rs`); the cap of three is not. Could pin: a recall test with four names. |
| D-118 | 495 | Name, wait, then cite | "Names are scoped to the addressed session" | TESTED | `snapshot_refuses_duplicate_normalized_names_and_cross_session_records` in `src/graph/graph/names/tests.rs` |  |
| D-119a | 497 | Name, wait, then cite | "Registered names whose targets are missing always fail explicitly." | PROVEN | `resolve_never_rebinds` in `Names.lean`; `a_name_citation_whose_target_disappears_after_ack_fails_without_alias_creation` in `src/memory/tests/citations.rs` |  |
| D-119b | 497 | Name, wait, then cite | "An unregistered spelling in `record_action.depends_on` retains ordinary text's create-on-miss behavior" | TESTED | `a_name_created_after_ack_cannot_redirect_new_action_text` in `src/graph/graph/names/tests.rs`; `realistic_depends_on_entries_keep_the_0_5_0_text_rule` in `src/graph/cite/tests.rs` |  |

### lambo_derive: repository-scoped paths

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| D-120 | 501 | Repository-scoped paths | "Send `repo_scope` on `lambo_derive` or `lambo_record_action` to name the repository a call's paths belong to, and each repository gets its own concept for each path." | TESTED | `repo_scope_isolates_paths_and_keeps_legacy_and_nonresources` in `src/memory/tests/repo_scope.rs` |  |
| D-121 | 503 | Repository-scoped paths | "`src/main.rs:12` and `src/main.rs` are one concept, whose content keeps the spelling it was first written with" | TESTED | `line_references_fold_to_one_scoped_file` in `src/memory/tests/repo_scope.rs` |  |
| D-122 | 504 | Repository-scoped paths | "So producing a file and depending on it later name the same concept, and a citation never creates one." | TESTED | `scoped_inference_keeps_prose_and_non_resource_concepts_legacy`, `scoped_text_naming_both_identities_is_ambiguous`, `loose_and_clear_path_spellings_under_depends_on_then_produces` in `src/memory/tests/repo_scope.rs` |  |
| D-123 | 505 | Repository-scoped paths | "`docs/` and `docs` are one scoped directory." | TESTED | `scoped_directory_parents_stay_per_repository` in `src/memory/tests/repo_scope.rs`; `scoped_key_unchecked` in `src/graph/resource.rs` |  |
| D-124 | 506 | Repository-scoped paths | "The scope and the path are compared as text after trimming and Unicode NFC normalisation, and nothing else." | CODE-ONLY | `scoped_key_unchecked` in `src/graph/resource.rs` | Imprecise: line references and trailing separators are also stripped. Could pin: a key test with case and `./` variants. |
| D-125 | 506 | Repository-scoped paths | "A scoped path never merges with another concept by similarity, and nothing merges into it." | TESTED | `scoped_paths_neither_merge_nor_are_merged_into_at_similarity_one` in `src/memory/tests/repo_scope.rs` |  |
| D-126 | 507 | Repository-scoped paths | "At most 512 bytes, with no whitespace, control or invisible character inside it (the ends are trimmed)." | TESTED | `scoped_hierarchy_uses_exact_paths_and_refuses_invalid_scope_before_write` in `src/memory/tests/repo_scope.rs`; `check_repo_scope` in `src/graph/resource.rs:36-59` | Imprecise: 512 is counted on the untrimmed string (`resource.rs:41`). Line 510 restates it. |
| D-127 | 508 | Repository-scoped paths | "Under a scope, path text never names an unscoped path Resource" | TESTED | `scoped_citations_refuse_legacy_fallback_but_allow_explicit_ids` in `src/memory/tests/repo_scope.rs` |  |
| D-128 | 509 | Repository-scoped paths | "An entry `repo_scope` covers is let through, because it no longer names a different file in each project." | TESTED | `a_repo_scope_exempts_only_the_resource_paths_it_covers_in_a_layer` in `src/mcp/server/tests/scoped_writes.rs` |  |
| D-129 | 511 | Repository-scoped paths | "Text that matches a scoped path and another concept is never resolved to one of them quietly" | TESTED | `retract_and_inspect_refuse_ambiguous_scoped_text`, `dependency_questions_about_a_scoped_path_name_the_repository`, `recall_labels_scoped_hits_with_their_repository`, `inspect_labels_scoped_nodes_with_their_repository`, `layered_dedupe_joins_scoped_paths_only_by_key` in `src/memory/tests/repo_scope.rs` |  |
| D-130a | 513 | Repository-scoped paths | "A scoped write still waiting when a session closes is kept as a durable intent and replayed under its scope." | TESTED | `deferred_scoped_writes_replay_under_their_own_keys`, `a_malformed_scoped_intent_settles_failed_and_the_replay_goes_on` in `src/memory/tests/repo_scope.rs` | Second test also covers the malformed-row `failed` sentence. |
| D-130b | 513 | Repository-scoped paths | "A build older than this one refuses to replay it, rather than replay it as an unscoped path." | NOT CHECKABLE | none | About other builds. |

### lambo_derive_image

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| D-131a | 524 | lambo_derive_image | "The image bytes are never stored" | TESTED | `the_ledger_carries_no_image_payload` in `src/mcp/server/tests/derive_image.rs`; `a_server_embedded_image_is_one_concept_with_its_vector_and_source` in `src/memory/tests/image.rs` |  |
| D-131b | 524 | lambo_derive_image | "the MCP library logs every request it receives at trace level" | NOT CHECKABLE | none | External crate (rmcp) behaviour. Read from the 3.17.0 source: the page said debug level, which was true up to rmcp 3.12. |
| D-132 | 526 | lambo_derive_image / When it is listed | "A server lists this tool when its embedder embeds images, or when the operator set `[embedder] accept_client_vectors = true`" | TESTED | `the_image_tool_is_listed_only_where_it_can_work` in `src/mcp/server/tests/schemas.rs`; `image_tool_listed` in `src/mcp/server.rs:248-253` | Elastic is text-only too. |
| D-133 | 526 | lambo_derive_image / When it is listed | "lists the eight core tools above" | CODE-ONLY | tool router in `src/mcp/server.rs` | Count of 8 is correct. Could pin: a tools/list count test. |
| D-134 | 526 | lambo_derive_image / When it is listed | "without either, every call is refused with a `configuration error` that names what is missing" | TESTED | `the_canonical_strategy_refuses_by_name`, `a_store_without_vector_search_refuses_by_name` in `src/mcp/server/tests/derive_image.rs` | Imprecise: parameter checks run first (`derive_image_impl`), so a bad parameter gets `bad_param`. |
| D-135 | 528 | lambo_derive_image / It returns before the write is applied | "The image is checked and embedded before the ack, so a bad image is refused on the call itself rather than on the receipt." | TESTED | `base64_and_image_refusals_never_echo_the_payload` in `src/mcp/server/tests/derive_image.rs` |  |
| D-136 | 533 | lambo_derive_image | "a caption may be at most 16,375 bytes less the id's length: 16,372 with `r17`, 16,359 with the default id" | TESTED | `a_caption_too_long_for_its_suffix_is_a_bad_param_naming_the_limit` in `src/mcp/server/tests/derive_image.rs`; `max_caption_bytes` in `src/surface/image.rs:70-83` | 16,384 - 9 - id. Default id is 16 hex. Counted after trim. Agrees with the Limits table (16,374 for a 1-character id). |
| D-137 | 534 | lambo_derive_image | "An image cannot be an `observation`." | TESTED | `an_observation_cannot_be_an_image_concept` in `src/graph/image/tests.rs` |  |
| D-138 | 535 | lambo_derive_image | "1 to 64 lowercase letters and digits (`^[a-z0-9]{1,64}$`)" | TESTED | golden pattern in `src/mcp/server/tests/tool_schemas.golden.json`; `caption_id_and_parent_of_follow_the_image_rules` in `src/mcp/server/tests/derive_image.rs`; `default_ids_are_sixteen_hex_of_a_digest` in `src/graph/image/tests.rs` |  |
| D-139 | 536 | lambo_derive_image | "at most 2 MiB decoded (2,796,204 characters) and at most 4096 pixels a side" | TESTED | golden maxLength 2796204; `MAX_IMAGE_BYTES`, `MAX_IMAGE_SIDE_PX` in `src/surface/image.rs:53-61` | 4 x ceil(2,097,152 / 3) = 2,796,204. |
| D-140a | 537 | lambo_derive_image | "must equal the session's `embedding_contract` from [`lambo_stats`](#lambo_stats) exactly" | TESTED | `a_mismatched_client_vector_is_refused_with_no_data_echo` in `src/mcp/server/tests/derive_image.rs`; related `compatible_iff_eq` in `Contract/Stamp.lean` | The theorem models the core check, not the wire twin `check_submitted_vector`. Could pin: model the twin. |
| D-140b | 537 | lambo_derive_image | "At most 4096 values. Accepted only when the operator enabled client vectors." | TESTED | golden maxItems 4096; `a_client_vector_is_refused_unless_the_operator_accepts_them` in `src/mcp/server/tests/derive_image.rs` |  |
| D-141 | 548 | lambo_derive_image | "An image concept never merges with another concept by similarity, and no text concept merges into it." | TESTED | `an_image_item_takes_its_supplied_vector_and_never_merges`, `a_text_item_never_merges_into_an_image_concept` in `src/graph/hybrid/tests/supplied.rs`; `identity_is_the_caption_and_the_image_id` in `src/memory/tests/image.rs` |  |
| D-142 | 550 | lambo_derive_image / Client vectors | "A mismatch is refused on the call, naming which of `kind`, `model` and `dim` differ" | TESTED | `check_submitted_vector_as` in `src/surface/image.rs:174-232`; `a_client_vector_is_renormalized_and_labelled_client` in `src/memory/tests/image.rs` | Width, finite and non-zero checks in the same function. |
| D-143 | 552 | lambo_derive_image / Lambo's refusals never repeat your payload | "Neither the base64, the bytes nor a vector value appears in an error, a receipt or the `--ledger` file." | CONTRADICTED | internal notes in `src/mcp/server/params.rs:483-492` | rmcp's serde errors quote a value sent with the wrong JSON type back to the caller (not to the ledger). |
| D-144 | 554 | lambo_derive_image / One image per call, and only inline | "There is no file path or URL argument." | CODE-ONLY | `DeriveImageParams` in `src/mcp/server/params.rs` | Could pin: golden schema property list. |
| D-145 | 556 | lambo_derive_image / Referring to an image concept | "a later `lambo_derive_image` with that caption and id fails with `image id taken`" | TESTED | `an_image_id_taken_by_text_fails_its_receipt_with_the_fix` in `src/mcp/server/tests/derive_image.rs`; suffix rule in `src/surface/validate.rs:526-540`, `a_caption_suffix_in_any_case_or_with_invisible_characters_is_refused` in `src/graph/image/tests.rs` |  |

### lambo_record_action

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| D-146 | 560 | lambo_record_action | "`produces` and `modifies` record provenance and count toward neither." | CODE-ONLY | `src/graph/action.rs`; related `dependence_types` in `Dispatch.lean` | Could pin: a blast-radius test after `produces`. |
| D-147a | 562 | lambo_record_action / Like `lambo_derive`, this returns before the write is applied | "shares one write queue per agent with `lambo_derive`, so an action you record and then derive from applies in that order" | PROVEN | `runW_ord` in `Drain/Spec/Worker.lean`; `lane_fifo` in `Receipts.lean`; `queued_actions_and_derives_share_scoped_file_dependencies` in `src/memory/tests/repo_scope.rs` | Within one serve; payload kind is abstract in the model. |
| D-147b | 562 | lambo_record_action / Like `lambo_derive`, this returns before the write is applied | "shares one write queue per agent with `lambo_derive`, so an action you record and then derive from applies in that order" | CONTRADICTED | `src/writeq/replay.rs:spawn_replay`, as D-64b | Across a restart, a new write can apply before an owed replayed one. |
| D-148 | 567 | lambo_record_action | "Up to 16 KB. May not contain an image suffix (`[image:<id>]`)." | CODE-ONLY | `record_action_impl` in `src/mcp/server/tools/write.rs` | Could pin: an MCP test with a suffix in `action`. |
| D-149 | 569 | lambo_record_action | "At most 8. Unlike `depends_on`, nothing is ever created" | TESTED | `the_against_limits_are_bad_params` in `src/mcp/server/tests/against.rs`; `record_action_against_writes_from_the_action_node_and_refuses_bad_targets`, `an_action_that_depends_on_and_contradicts_one_concept_is_refused` in `src/graph/cite/against_tests.rs` | Per call equals per concept (`ACTION_AGAINST`). |
| D-150 | 570 | lambo_record_action | "Up to 64 entries combined across the three." | TESTED | `src/mcp/server/tests/tools.rs:162-200` |  |
| D-151 | 570 | lambo_record_action | "whose text names no concept cites the one concept whose id starts with it, and is refused if several do" | TESTED | `a_commit_hash_that_prefixes_a_concept_id_cites_it_unless_its_text_exists`, `record_action_cites_ids_and_refuses_only_interactions_and_shared_prefixes` in `src/graph/cite/tests.rs` |  |
| D-152 | 570 | lambo_record_action | "the chance is about the session's concept count divided by 2^32" | CODE-ONLY | `NodeId::new` (v4 UUID) | Arithmetic; first 32 bits random. |
| D-153 | 570 | lambo_record_action | "Every other entry names a concept by its text, matched by canonical text and created if new" | TESTED | `realistic_depends_on_entries_keep_the_0_5_0_text_rule`, `only_the_hyphenated_id_and_exactly_eight_hex_characters_are_ids` in `src/graph/cite/tests.rs`; `a_bad_reference_is_refused_before_the_ack_with_its_reason` in `src/mcp/server/tests/citations.rs` |  |
| D-154 | 570 | lambo_record_action | "a hyphenated id that names no concept here but one in another session the call reads is refused as cross-session rather than created" | TESTED | `a_cross_session_citation_or_edge_is_refused_with_its_id`, `a_layer_write_checks_every_concept_and_never_copies_the_project_in` in `src/mcp/server/tests/scoped_writes.rs` |  |
| D-155a | 570 | lambo_record_action | "The `Causal` and `Dependency` edges they create must stay acyclic" | PROVEN | `batch_acyclic`, `cite_gate_preserves` in `Cite.lean` | Search not modelled; its answer is a hypothesis. |
| D-155b | 570 | lambo_record_action | ""store error: record_action would close a Causal or Dependency cycle (produces, modifies and depends_on must stay acyclic); nothing was written"" | CODE-ONLY | `CAUSAL_CYCLE_REFUSAL` in `src/surface/error.rs:18` | Could pin: an MCP test asserting the literal. |
| D-156 | 572 | lambo_record_action | "The action text then takes the scoped key, and in a shared layer it is checked like a target." | TESTED | `a_layer_refuses_an_action_text_that_is_a_relative_path` in `src/mcp/server/tests/scoped_writes.rs` |  |
| D-157 | 582 | lambo_record_action | "accepted action 'created migrations/003.sql' for background write; validated and ordered, not yet applied" | CODE-ONLY | `record_action_impl` in `src/mcp/server/tools/write.rs` | Example matches code. Could pin: a golden ack test. |

### lambo_reserve

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| S-01a | 593 | lambo_reserve | "Take a soft lock on a memory node before you edit it" | PROVEN | `reserve_holder`, `active_excludes_others` in `Reserve.lean`; `cross_agent_denied_while_live` in `src/graph/reserve.rs` | One node, one reservation; no concurrency in the model. |
| S-01b | 593 | lambo_reserve | "so two agents do not edit the same concept at once" | NOT CHECKABLE | `src/graph/reserve.rs` module doc ("never block writes") | The lock is advisory, so this depends on agents honouring it. |
| S-02 | 593 | lambo_reserve | "Set `release` to `true` to release the lock instead." | PROVEN | `release_owner_only` in `Reserve.lean`; `release_by_owner_clears` in `src/graph/reserve.rs` | `ttl_seconds` is ignored on release in `src/mcp/server/tools/reserve.rs:58`. |
| S-03 | 597 | lambo_reserve | "a distinct id gets a distinct lock, and callers sharing an id share the lock" | PROVEN | `reserve_denied`, `reserve_same_agent`, `release_owner_only` in `Reserve.lean`; `src/mcp/server/tests/tools.rs` (contention at :287, :303) | The model's identity is agent equality. |
| S-04 | 597 | lambo_reserve | "Caller-asserted and unverified." | CODE-ONLY | `src/mcp/server/params.rs:caller_agent` (the id as sent, with no check against the credential) | There is no authentication of the id. |
| S-05a | 599 | lambo_reserve | "`1` to `3600`." | TESTED | `published_schemas_carry_runtime_maxima` in `src/mcp/server/tests/schemas.rs`; `constants_match_the_t8_2_values` in `src/surface/limits.rs` |  |
| S-05b | 599 | lambo_reserve | "Defaults to `30`." | CODE-ONLY | `src/mcp/server/tools/reserve.rs:77` | Could pin: a reserve call without `ttl_seconds` asserting `expires_at` = now + 30 s. |
| S-06 | 601 | lambo_reserve | "Locks are per session." | TESTED | `each_tool_acts_on_its_scope_and_on_this_session_without_one` in `src/mcp/server/tests/scoped_writes.rs` |  |
| S-07 | 601 | lambo_reserve | "Resolved and refused as `lambo_recall`'s `scope` is." | TESTED | `an_unknown_scope_is_refused_before_the_ack_on_every_tool` in `src/mcp/server/tests/scoped_writes.rs` | The test covers reserve and saints. |
| S-08 | 609 | lambo_reserve | "Reservations are advisory and live in memory only, so they do not survive a server restart." | CODE-ONLY | `src/memory/writes.rs:1021-1028`; `src/store/sqlite/persistence.rs:170`, `src/store/pg/persistence.rs:123` (`seed`, `#[cfg(feature = "fixtures")]`); `src/store/pg/sql.rs:480` | The flush never writes reservation rows. Only fixture `seed` inserts them, and `fixtures` is not a default feature. Attach does load the table in `src/store/sqlite/session_load.rs:278, 465`, but in a production build it is always empty. Could pin: a restart test on SQLite that reserves, closes, reattaches and finds no reservation. |
| S-09 | 609 | lambo_reserve | "the absence of a reservation does not guarantee that nobody else is working on the node." | NOT CHECKABLE | advice |  |

### lambo_inspect

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| S-10 | 614 | lambo_inspect | "including its type, whether it is canonical, its blast radius, its dependents, and its edges in both directions" | TESTED | `inspect_finds_a_concept_and_reports_a_miss` in `src/mcp/server/tests/inspect.rs`; `src/surface/neighbourhood.rs` |  |
| S-11 | 614 | lambo_inspect | "The blast radius counts the concepts that depend on this one: those with a `Dependency` edge to it (an action's `depends_on`) and its `parent_of` children." | PROVEN | `dependence_types`, `mem_ranked`, `ranked_nodup` in `Dispatch.lean`; `inspect_lists_the_dependents_it_counts` in `src/surface/neighbourhood.rs` | Covers direct dependents only, both ends concepts, no self-loops. The parenthetical is incomplete: a derive concept's `depends_on` is also a `Dependency` edge in `src/graph/cite.rs:127`. |
| S-12 | 614 | lambo_inspect | "The text lists them under `dependents (N):`, and the structured result carries them as `dependents` (each with `node_id`, `label` and `edge_type`)" | TESTED | `inspect_lists_the_dependents_it_counts` in `src/surface/neighbourhood.rs` | The list is capped at 200 (`neighbourhood.rs:308`), which the doc does not say. |
| S-13 | 616 | lambo_inspect | "a line `canonization (<policy>): <status> -> <next> eligible` or `refused` is followed by one indented reason per gate that fails" | CONTRADICTED | `src/canon/explain.rs:500-521, 563-581` | A Canonical concept's header has no `-> <next>`, and the reasons also include non-gate lines (eligible timing, "canonical: no further promotion", store cannot measure). |
| S-14 | 616 | lambo_inspect | "for example `  - stage 2: dependents from 2 other interactions, needs at least 3`" | CODE-ONLY | `src/canon/explain.rs:121-125`; `src/canon/stage2.rs:37` (`MIN_DISTINCT` = 3) | Could pin: a golden test of `render_admission`. |
| S-15 | 616 | lambo_inspect | "The structured result carries the same as `admission`: `policy`, `status`, `next` (absent for a Canonical concept), `eligible`, `checks`" | CODE-ONLY | `src/canon/explain.rs:157-175` | `inspect_explains_every_outcome` in `src/canon/fair_test_tests.rs` exercises the outcomes. The `held` gate (`explain.rs:483`) is not in the doc. Could pin: a JSON-shape test on `admission`. |
| S-16 | 616 | lambo_inspect | "The gates are the evaluator's own, measured the way the next cycle measures them" | TESTED | `the_explanation_matches_the_evaluator_on_a_store_without_the_window_span` in `src/canon/eval/tests/with_store.rs` | Partial: there is no Lean model tying the explanation to the evaluator. |
| S-17a | 616 | lambo_inspect | "`canonical_budget` fails while the budget is full" | TESTED | `the_explanation_reports_a_full_canonical_budget` in `src/canon/eval/tests/with_store.rs` |  |
| S-17b | 616 | lambo_inspect | "because no Stage 3 window runs then" | TESTED | `full_budget_evaluates_nothing_and_does_not_rotate_the_ring` in `src/canon/eval/tests/with_store.rs`; related `stage3_full_budget` in `Canon.lean` | The theorem proves a full budget promotes nobody, not that no Stage 3 window runs; the test shows the window evaluates nothing. |
| S-18 | 616 | lambo_inspect | "`eligible` means every gate of the next hop holds now" | CODE-ONLY | `src/canon/explain.rs:496` | Could pin: assert `eligible` == all `checks[].met` across `inspect_explains_every_outcome`. |
| S-19 | 616 | lambo_inspect | "If the store cannot answer, `admission` is `null` and a warning says why; the rest of the result is unaffected." | CODE-ONLY | `src/mcp/server/tools/inspect.rs:216-226` | Could pin: an inspect test with a store whose span query fails. |
| S-20 | 621 | lambo_inspect | "Concept text, durable name, full node UUID or unique eight-hex ID. Up to 16 KB." | TESTED | `published_schemas_carry_runtime_maxima` in `src/mcp/server/tests/schemas.rs` (maxLength 16384); `check_size` |  |
| S-21a | 622 | lambo_inspect | "`0` to `5`." | TESTED | `published_schemas_carry_runtime_maxima` in `src/mcp/server/tests/schemas.rs` |  |
| S-21b | 622 | lambo_inspect | "Defaults to `2`." | CODE-ONLY | `src/mcp/server/tools/inspect.rs:36` | Could pin: inspect without `depth` asserting hop 3 is absent. |
| S-22 | 623 | lambo_inspect | "Inspect in one of this session's layers instead of the session itself" | TESTED | `a_layer_hit_is_inspected_with_the_same_scope` in `src/mcp/server/tests/layered.rs`, `inspect_scope_on_an_unlayered_session_and_a_layer_that_is_down` |  |
| S-23 | 625 | lambo_inspect | "Lambo first checks for a retired alias by full UUID or a prefix of exactly eight hexadecimal characters unique among retired aliases." | TESTED | `repaired_alias_ids_remain_inspectable_and_refuse_new_citations` in `src/mcp/server/tests/citations.rs`; `src/surface/resolve.rs:94` |  |
| S-24 | 625 | lambo_inspect | "durable name, full UUID, exact content ignoring ASCII case, a unique hexadecimal ID prefix of at least eight characters, then a single substring match" | TESTED | `src/surface/focus.rs:123-208`; `inspect_returns_the_concept_type_and_lookup_that_resolved_its_focus` in `src/mcp/server/tests/inspect.rs` | No Lean model. The prefix leg takes 8 to 32 hex characters with no hyphens; the UUID leg takes any node, interactions included. |
| S-25 | 625 | lambo_inspect | "Ordinary exact content ties are broken deterministically" | TESTED | `focus_resolution_is_deterministic` in `src/mcp/server/tests/inspect.rs` |  |
| S-26 | 625 | lambo_inspect | "refused with up to ten candidates and their node ids" | CODE-ONLY | `ambiguous_refusal` in `src/surface/focus.rs` | The constant is pinned by `constants_match_the_t8_2_values`; the truncation is not. Could pin: 11 ambiguous matches asserting 10 rows plus "and 1 more". |
| S-27 | 625 | lambo_inspect | "The result text announces a substring match." | TESTED | `inspect_reports_a_fuzzy_resolution_in_the_text` in `src/mcp/server/tests/inspect.rs` |  |
| S-28 | 625 | lambo_inspect | "Past the 2,000-concept scan cap the substring leg runs on a bounded recency-plus-blast-radius subset and says it did." | TESTED | `past_the_cap_inspect_says_what_the_bounded_scan_scanned` in `src/mcp/server/tests/inspect.rs`; `src/surface/focus.rs:30, 44` |  |
| S-29 | 625 | lambo_inspect | "A focus matching nothing is refused with the closest concepts as suggestions." | TESTED | `inspect_missing_suggests_near_matches_with_their_node_ids` in `src/mcp/server/tests/inspect.rs` | A focus with no token of 2 or more characters, or a name bound to a non-concept, gets no suggestions. |
| S-30 | 625 | lambo_inspect | "The rendered neighbourhood stops after 200 neighbours and says so." | CODE-ONLY | `src/surface/neighbourhood.rs:155-234` | The note prints when the budget hits 0 even with exactly 200 neighbours. Could pin: a 201-neighbour graph test. |
| S-31 | 627 | lambo_inspect | "`concept_type` uses the same values as recall hits" | TESTED | `inspect_returns_the_concept_type_and_lookup_that_resolved_its_focus` in `src/mcp/server/tests/inspect.rs` | Interactions get `null` (`neighbourhood.rs:249-252`). |
| S-32 | 627 | lambo_inspect | "The `focus.resolution` object has a `kind` of `name`, `uuid`, `text`, `short_id`, or `fuzzy`, and a `value` containing the supplied focus with surrounding whitespace removed." | TESTED | same test; `src/surface/focus.rs:67`; `src/mcp/server/tools/inspect.rs:239` |  |
| S-33 | 627 | lambo_inspect | "The top-level `resolution` retains the human-readable substring match message when there is one and is otherwise `null`." | CODE-ONLY | `src/mcp/server/tools/inspect.rs:292` | Could pin: assert on the fuzzy and exact inspect tests. |
| S-34 | 629 | lambo_inspect | "A durable name resolves to its bound concept." | CODE-ONLY | `src/surface/focus.rs:123-131` | Could pin: inspect by name asserting `kind` = `name`. |
| S-35 | 629 | lambo_inspect | "the separate historical response has no `focus` or top-level `resolution`" | TESTED | `repaired_alias_ids_remain_inspectable_and_refuse_new_citations` in `src/mcp/server/tests/citations.rs`; `src/mcp/server/tools/inspect.rs:88-104` | The test asserts `retired_alias` fields and that `embedding` is absent. |
| S-36 | 629 | lambo_inspect | "It is historical evidence, excluded from active recall and canonization." | CODE-ONLY | `src/graph/graph/names.rs:67-71` (held outside `concepts()`) | Could pin: recall and canonization tests after `names::upgrade`. |
| S-37 | 629 | lambo_inspect | "New write references to its old ID are refused with the replacement identified." | TESTED | `repaired_alias_ids_remain_inspectable_and_refuse_new_citations` in `src/mcp/server/tests/citations.rs` | The test asserts "retired", not that the replacement id is named. |
| S-38 | 631 | lambo_inspect | "A contradicted focus warns: the same contradiction ruling recall renders appears in `warnings` and in the text" | TESTED | `inspect_warns_on_a_contradicted_focus` in `src/mcp/server/tests/inspect.rs` |  |

### lambo_stale

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| S-39 | 639 | lambo_stale | "lists direct dependencies that currently rest on a contradicted concept in one session" | TESTED | `a_concept_citing_a_contradicted_concept_is_stale` in `src/daemon/contradiction/tests.rs` |  |
| S-40 | 639 | lambo_stale | "Each row gives the dependent's full id, a content snippet, and the cited concept's id." | CODE-ONLY | `src/daemon/contradiction.rs:472-476` (snippet 160 chars) | Could pin: a field-shape assertion in the stale test. |
| S-41 | 639 | lambo_stale | "The result has at most 50 rows and a `total` count." | TESTED | `src/daemon/contradiction/tests.rs:765-767` (`STALE_REPORT_LIMIT`) |  |
| S-42 | 639 | lambo_stale | "Pages read the current graph, so changes between calls can change the ordering and count." | CODE-ONLY | `stale_impl` in `src/mcp/server/tools/saints.rs` | Could pin: two pages with a write between. |
| S-43 | 641 | lambo_stale | "The report uses the same contradiction and supporting-citation rules, clock, and evidence age as recall." | CODE-ONLY | `src/daemon/contradiction.rs` (shared `contradiction_at`) | Could pin: compare stale rows with recall warnings on one graph. |
| S-44 | 641 | lambo_stale | "A concept that itself contradicts the cited concept is excluded" | TESTED | `the_contradicting_concept_is_not_stale_on_its_own_target` in `src/daemon/contradiction/tests.rs` |  |
| S-45 | 641 | lambo_stale | "indirect dependencies do not count" | TESTED | `only_a_direct_dependency_citation_counts` in `src/daemon/contradiction/tests.rs` |  |
| S-46 | 641 | lambo_stale | "New supporting evidence can make an earlier contradiction no longer current." | TESTED | `a_cited_concept_supported_after_its_contradiction_is_not_stale` in `src/daemon/contradiction/tests.rs` |  |
| S-47 | 643 | lambo_stale | "It includes at most 50 rows, with at most 2048 UTF-8 bytes across the rows' IDs, cited IDs, and content snippets" | TESTED | `stale_page_builds_one_timeline_for_many_targets` in `src/daemon/contradiction/tests.rs`; `src/writeq/execution.rs:292` | The full `total` is kept after the byte bound. |
| S-48 | 643 | lambo_stale | "`lambo_stale` pages have the 50-row limit without this byte cap." | CODE-ONLY | `stale_impl` in `src/mcp/server/tools/saints.rs` (no `bound_for_receipt`) | Could pin: a page over 2048 bytes. |
| S-49 | 643 | lambo_stale | "The immediate acknowledgement cannot report them." | CODE-ONLY | asynchronous write path, `src/writeq/execution.rs:292` | Could pin: assert the ack has no `stale_report`. |
| S-50 | 643 | lambo_stale | "a recovered durable receipt may only retain its original summary." | TESTED | `stale_dependencies_survive_restart_but_receipt_payload_does_not` in `src/memory/tests/against.rs` |  |

### lambo_saints

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| S-51 | 647 | lambo_saints | "Each row carries the node id, the content, the type, the blast radius, the access count, and when it was created." | CODE-ONLY | `src/mcp/server/tools/saints.rs:110-121` | Could pin: a saints row-shape test. |
| S-52 | 647 | lambo_saints | "and `scope` to list one of the session's layers instead (resolved and refused as `lambo_recall`'s `scope` is)." | TESTED | `each_tool_acts_on_its_scope_and_on_this_session_without_one` in `src/mcp/server/tests/scoped_writes.rs`, `an_unknown_scope_is_refused_before_the_ack_on_every_tool` |  |

### lambo_stats: health fields

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| S-53 | 653 | lambo_stats / `missing_vectors` | "has text concepts that have been without a vector for at least 60 seconds since Lambo recorded them" | TESTED | `hybrid_stats_and_heartbeat_report_missing_vectors_until_backfilled` in `src/mcp/server/tests/stats.rs`; `src/memory/reads.rs:42-68` | Only for hybrid strategy on a vector-search store. Age is measured from `created_at`. |
| S-54 | 653 | lambo_stats / `missing_vectors` | "It contains `count`, `oldest_age_secs`, and a repair `warning`. The same warning appears in the tool's text and `warnings` array." | TESTED | same test; `src/mcp/server/tools/stats.rs:139-143` |  |
| S-55 | 653 | lambo_stats / `missing_vectors` | "Writer attach logs the warning for restored gaps, and each ledger heartbeat includes the same object while a gap remains." | CODE-ONLY | `src/memory/builder.rs:859`; heartbeat via `stats_json` | The heartbeat part is in the S-53 test, the attach log is not. Could pin: capture the attach log. |
| S-56 | 653 | lambo_stats / `missing_vectors` | "`embedded_concepts` still counts all concepts carrying a vector. The warning excludes image concepts" | CODE-ONLY | `src/memory/reads.rs:58-68` (`embedding_source.is_none()`) | Could pin: an image concept older than 60 s with no gap reported. |
| S-57 | 653 | lambo_stats / `missing_vectors` | "use `lambo stats --session <id> --missing-vectors`" | CODE-ONLY | `src/main.rs:305`; `run_with_missing_vectors` in `src/cli/stats.rs` | The CLI inventory is tested at `src/cli/stats.rs:286`. |
| S-58 | 658 | lambo_stats | "(ask at the session you wrote through; anywhere else it is `forbidden`)" | CONTRADICTED | `src/mcp/server/tools/scope.rs:312-336, 383-400`; `src/writeq/receipts.rs:1245` | A session that does not share the issuing pipeline answers `restart_lost`, not `forbidden`. |
| S-59 | 658 | lambo_stats | "a receipt no serving pipeline knows answers `pending` with a detail saying the layer is down and to ask again" | TESTED | `a_receipt_asked_while_its_layer_is_down_is_ask_again` in `src/mcp/server/tests/scoped_writes.rs` |  |
| S-60 | 659 | lambo_stats | "`0` to `34000`." | TESTED | `published_schemas_carry_runtime_maxima` in `src/mcp/server/tests/schemas.rs` (max = `RECEIPT_WAIT_MAX`) | `RECEIPT_WAIT_MAX` = 30 s + 2 x 2 s in `src/writeq/receipts.rs:178`. |
| S-61 | 659 | lambo_stats | "A larger value is clamped, not refused." | TESTED | `a_receipt_wait_outlasts_one_write_at_the_head_of_its_lane` in `src/writeq/pipeline_tests/receipts.rs`; `src/writeq/receipts.rs:1078` | Tested at the pipeline, not the MCP surface. A client validating against the schema refuses it. |
| S-62a | 659 | lambo_stats | "The maximum covers the longest one write can take to apply" | TESTED | `a_receipt_wait_outlasts_one_write_at_the_head_of_its_lane` in `src/writeq/pipeline_tests/receipts.rs`; build asserts `src/writeq/receipts.rs:181-193` | Timers are not modelled in Lean. |
| S-62b | 659 | lambo_stats | "so a wait that ends `pending` means other writes were queued ahead of it." | CONTRADICTED | `src/writeq/receipts.rs:1081-1101`; `src/mcp/server/tools/stats.rs` (`LayerDown`) | A wait refused by the 16/8 caps, or a down layer, also ends `pending` with nothing queued ahead. |
| S-63 | 659 | lambo_stats | "A server holds 16 waits at once and one `agent_id` at most 8 of them" | CONTRADICTED | `src/writeq.rs:146, 228` (`wait_slots` per `WritePipeline`); `one_agent_cannot_hold_every_receipt_wait_slot` in `src/writeq/pipeline_tests/receipts.rs` | The caps are per session pipeline, not per server process. |
| S-64 | 659 | lambo_stats | "a wait over either answers at once with the current state." | TESTED | `one_agent_cannot_hold_every_receipt_wait_slot` in `src/writeq/pipeline_tests/receipts.rs` |  |
| S-65 | 661 | lambo_stats | "this reaches the writer, so the flush figures are real rather than `n/a`." | CODE-ONLY | `src/cli/stats.rs:128` | Could pin: a CLI stats output test. |
| S-66 | 661 | lambo_stats | "`flush_lag_ms` is how long ago the store last held every write." | TESTED | `stats_depth_and_lag_across_success_and_failure` in `src/store/flush.rs`; `FlushStats::lag` doc | The flush model (`Flush/`) does not track lag. |
| S-67 | 661 | lambo_stats | "While nothing is waiting to be written it stays under a tenth of a second, however long the session has been idle." | CONTRADICTED | `src/store/flush.rs:220-233`; `an_idle_writers_lag_stays_within_one_poll` in `src/store/flush.rs` | A degraded, fenced or erased session's lag grows for good while idle. |
| S-68 | 661 | lambo_stats | "it climbs past the flush interval only when the store is not taking writes, and it then bounds the age of the oldest write a crash would lose" | TESTED | `the_lag_covers_a_write_that_landed_during_a_retried_flush` in `src/store/flush.rs`, `stats_depth_and_lag_across_success_and_failure` | Lag is not in the flush model (`Flush/`). |
| S-69 | 661 | lambo_stats | "`dead_lettered` counts batches the store rejected with a constraint violation or because of a value it cannot store" | PROVEN | `constraint_dead_lettered` in `Flush/Loop.lean`; `value_rejected_dead_letters` in `Flush/Errors.lean`; `constraint_violation_dead_letters_the_batch` in `src/store/flush.rs`, `a_rejected_value_is_dead_lettered_and_the_session_goes_on` | Store is an abstract function; concurrency not modelled. |
| S-70 | 661 | lambo_stats | "`degraded` says the session has stopped writing to the store, as it does when the store rejects a batch with a permanent error about the store itself" | PROVEN | `permanent_degrades_classed` in `Flush/Errors.lean`; `degraded_silent` in `Flush/Loop.lean`; `a_permanent_store_error_degrades_the_session` in `src/store/flush.rs` | Degrading past `log_max` is a second cause the doc does not name. |
| S-71 | 661 | lambo_stats | "it counts once however many writes it held." | PROVEN | `constraint_dead_lettered` in `Flush/Loop.lean`; `exPoison` in `Flush/Errors.lean` |  |
| S-72 | 661 | lambo_stats | "after a rejected batch the lag falls back under a tenth of a second although that batch never reached the store" | CODE-ONLY | `src/store/flush.rs:226-229` | Could pin: a flush test reading `lag` after a dead letter. |
| S-73 | 663 | lambo_stats / `promotion_policy` | "which canonization policy this server is actually running, `Swarm` or `Solo`." | TESTED | `stats_reports_which_promotion_policy_is_live` in `src/mcp/server/tests/stats.rs`; `src/mcp/server/stats.rs:126` | The text summary and heartbeat use the same source. |
| S-74 | 663 | lambo_stats / `promotion_policy` | "`canonization_cycles` climbs identically under both policies" | CODE-ONLY | `src/canon/task.rs:289`, `:301` (one increment per cycle, success or failure, whatever the policy) | Could pin: run one cycle under each policy and compare the counter. |
| S-75a | 665 | lambo_stats / `embedding_contract` | "the server's own contract, which is the one every check holds a client vector to" | CODE-ONLY | `embedding_contract_json` in `src/mcp/server/stats.rs` | Tested in part by `stats_reports_the_contract_client_vectors_are_checked_against` in `src/mcp/server/tests/stats.rs`. |
| S-75b | 665 | lambo_stats / `embedding_contract` | "a session's stamp always equals it, because the server stamps a fresh session with it, refuses a session stamped with another" | PROVEN | `stamp_first`, `stamp_keeps`, `stamp_ok_eq` in `Contract/Stamp.lean`; `overrideRelabel_spec` in `Contract/Reembed.lean` | The model treats a contract as a plain triple. |
| S-76 | 665 | lambo_stats / `embedding_contract` | "`model` is the whole string, or `null` for the embedder's default" | TESTED | `stats_reports_the_embedding_contract_and_modalities` in `src/mcp/server/tests/stats.rs` |  |
| S-77 | 665 | lambo_stats / `embedding_contract` | "The text summary ends with the same facts on an `embedding:` line." | CODE-ONLY | `src/mcp/server/tools/stats.rs:96-145` | A `warning:` line and a receipt line can follow it. Could pin: a text-summary assertion. |
| S-78 | 667 | lambo_stats / `gc` | "`null` until it runs one: its `trigger` (`mutations` or `elapsed`)" | TESTED | `stats_reports_gc_sweep_accounting` in `src/mcp/server/tests/stats.rs`, `gc_stats_json_and_line_render_a_sweep` | `trigger` is optional; a direct sweep emits `null`. |
| S-79 | 667 | lambo_stats / `gc` | "Both are stored with the session, so they survive a restart." | TESTED | `flush_stamps_and_load_resumes_the_gc_mark` in `src/store/sqlite/tests/persistence.rs` | SQLite only. |
| S-80a | 669 | lambo_stats / Asking about one write | "On `applied` it also carries `created`, `matched`, `created_count`, `matched_count`" | TESTED | `an_applied_receipt_reports_what_the_write_did` in `src/writeq/pipeline_tests/receipts.rs`; `src/mcp/server/tools/stats.rs:178-206` | The payload also carries `kind` and `stale_report`, which the doc omits. |
| S-80b | 669 | lambo_stats / Asking about one write | "and the `semantic_merged` / `reinforced` / `edges` / `embedded` counts" | TESTED | `an_applied_action_receipt_reports_its_embedded_count` in `src/writeq/pipeline_tests/receipts.rs`, `a_canonical_action_receipt_has_no_embedded_count` | These appear only for write kinds that have them. |
| S-81 | 669 | lambo_stats / Asking about one write | "A derive that listed replacement candidates also carries `replacement_candidates`" | TESTED | `replacement_candidates_ride_the_receipt_only_when_present` in `src/writeq/tests/receipts.rs` | Also present on `applied_after_restart`. |
| S-82 | 669 | lambo_stats / Asking about one write | "The same counts are written to the `completion` line of the `--ledger` file, so they outlive the receipt." | TESTED | `ledger_facts_carry_the_metric_two_set_with_absent_keys_kept_absent` in `src/writeq/pipeline_tests/receipts.rs`, `a_hybrid_derive_completion_line_carries_its_embedded_count` |  |
| S-83 | 669 | lambo_stats / Asking about one write | "the session figures in the same payload are read after that wait, so they never disagree with the receipt beside them." | TESTED | `a_waiting_stats_call_reports_the_session_after_the_wait` in `src/mcp/server/tests/stats.rs` | For a layer receipt the figures are the calling session's, not the layer's. |

### lambo_stats: receipt states

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| S-84 | 671 | lambo_stats | "The `state` is one of twelve (the eleven below, and `forbidden`), and none of them is "unknown"" | TESTED | `every_answer_has_a_distinct_tag_and_none_of_them_is_unknown` in `src/writeq/tests/receipts.rs`; `Answer` (Receipts.lean, 12 constructors) | The count is a definition, not a theorem statement. The table has 11 rows. |
| S-85 | 675 | lambo_stats | "The write is in the server's in-memory graph, so recall finds it; it reaches the store with the next flush." | CODE-ONLY | `src/writeq/execution.rs:915` (`applied` only once the graph commit returns `Ok`); `src/graph/graph.rs:upsert_edge` (each mutation goes to the write-behind log) | Not if that batch is dead-lettered or the session degrades. Could pin: an applied write followed by a store read after the flush. |
| S-86 | 676 | lambo_stats | "Admitted and ordered, not yet applied." | CODE-ONLY | `src/writeq/admission.rs:987-995` (an admitted job's receipt starts `Pending`); `only_two_unsettled` in `Receipts.lean` | The theorem says only that `pending` is unsettled. Also returned for a down layer (S-59). |
| S-87a | 677 | lambo_stats | "Recorded as a durable intent and still owed" | CODE-ONLY | `src/writeq/replay.rs:258-262` (an unconsumed row answers `PendingReplay`); `src/writeq/receipts.rs:hold_one` | For a write held by this server the intent is durable only after the next flush. Could pin: a restart test on a held write. |
| S-87b | 677 | lambo_stats | "or admitted by this server and held because the embedder did not answer it or an earlier write of yours" | TESTED | `a_write_reached_during_an_in_session_embedder_outage_is_not_consumed`, `an_outage_in_session_holds_the_agents_later_writes_behind_the_owed_one` in `src/memory/tests/replay.rs`; `src/writeq/execution.rs` (`hold_one`) | Was CODE-ONLY, then PROVEN on `held_at_close` and `outage_holds` (`Drain/Spec/Close.lean`). `outage_holds` proves a write the embedder does not answer is held and answers `pendingReplay`, and `held_at_close` that every held write does; that a write is held because an earlier write of its agent is held is `startW`'s `parkQueued` arm, which no result states. |
| S-88 | 677 | lambo_stats | "it may settle in this server or in a later one." | CODE-ONLY | `src/writeq/execution.rs:held_retry_backoff` (retried in this serve); `src/writeq/replay.rs:spawn_replay` (or replayed by a later one) | Order across serves: `sessionW_then_serve_order` in `Drain/Spec/Worker.lean`. |
| S-89 | 678 | lambo_stats | "this server wrote nothing for it and will not try again" | CODE-ONLY | `src/writeq/execution.rs:787-800` (a failed write's intent is consumed, so nothing retries it); `settle_settled` in `Receipts.lean` | The theorem proves the answer is final, not that nothing was written. Could pin: a failed derive with a graph snapshot before and after. |
| S-90 | 678 | lambo_stats | "the write's intent, if it reached the store, is the new holder's to apply, and that server can answer the same id `applied_after_restart`" | CODE-ONLY | `src/writeq/execution.rs:726-743` (a fenced write's intent is not consumed; the current holder replays it); `fence_stops_applies` in `Drain/Spec/Worker.lean` | Could pin: a lease-takeover test that replays the intent on the new holder. |
| S-91 | 678 | lambo_stats | "An embedder outage does not answer `failed`: the write is held (`pending_replay`)." | PROVEN | `outage_holds`, `held_at_close` in `Drain/Spec/Close.lean`; `a_write_reached_during_an_in_session_embedder_outage_is_not_consumed` in `src/memory/tests/replay.rs` | Was CODE-ONLY. `outage_failed_but_owed` states the worker before #295, which answered `failed`, and is labelled so. |
| S-92 | 678 | lambo_stats | "a single timeout, the retry of a write held because three lookups in a row timed out" | PROVEN | `lookupTimeout_settles` in `Drain/Spec/Close.lean`; `a_lookup_timeout_run_holds_the_third_write_and_its_retry_settles_it` in `src/memory/tests/replay.rs` | Was CODE-ONLY. The theorem covers both cases (a first attempt below the run limit, and a held write's retry). `REPLAY_LOOKUP_TIMEOUT_LIMIT` = 3 is pinned by `drain` in `src/formal_constants_tests.rs`. |
| S-93a | 679 | lambo_stats | "The session closed before this write was applied, and the close's final flush completed" | PROVEN | `shutdown_exactly_one` in `Drain/Spec/Close.lean`; `a_close_that_cannot_drain_defers_acked_writes_as_durable_intents` in `src/writeq/pipeline_tests/drain.rs` | PROVEN, then TESTED when the review found its theorems (`close_answer`, `shutdown_no_silent_loss`) stated over the worker before #295, then PROVEN again by their current counterpart: `intent_durable` only for a write not applied when the close began, and only after a completed flush. Since #345 also only when its intent reached the store (`closeD_durable_iff`, and `shutdown_exactly_one`'s `durable` fate; `a_close_with_an_empty_tail_does_not_vouch_for_a_dead_lettered_intent` in `src/memory/tests/replay.rs`); the page now says so. |
| S-93b | 679 | lambo_stats | "in the order you sent it" | PROVEN | `sessionW_then_serve_order` in `Drain/Spec/Worker.lean` | Per agent, within one issuing process. Was two theorems over the one-pass `replayD`, not the two-pass serve, since deleted. |
| S-94 | 679 | lambo_stats | "the write no longer fits the graph it meets then" | CODE-ONLY | error classes in `src/types/mod.rs` | `stepQ_failed` in `Drain/Spec/Replay.lean` proves the class (an input refusal settles `failed`), not this mapping. Could pin: a replay test for each listed refusal. |
| S-95a | 680 | lambo_stats | "the store failed, the session was degraded, or the lease had passed to another writer" | CODE-ONLY | `src/memory/shutdown.rs:448` (lease lost), `:867` (degraded), `:938` (flush failed), each `CloseFlush::Incomplete`, answered `CloseUnflushed` in `src/writeq/drain.rs` `settle_deferred` | Could pin: one close test per cause. Since #345 the page names a fourth cause, a dead-lettered intent: `shutdown_exactly_one` in `Drain/Spec/Close.lean` (its `durable` fate excludes a dead-lettered put), `a_close_with_an_empty_tail_does_not_vouch_for_a_dead_lettered_intent` in `src/memory/tests/replay.rs`. |
| S-95b | 680 | lambo_stats | "A retried shutdown whose flush completes changes the answer to `intent_durable`." | PROVEN | `closeD_retry` in `Drain/Spec/Close.lean`; `an_unflushed_close_answers_close_unflushed_and_a_retry_upgrades_it` in `src/writeq/pipeline_tests/drain.rs`; `a_retried_close_upgrades_only_the_intents_it_can_vouch_for` in `src/memory/tests/replay.rs` | Since #345, except a write whose intent a background flush dead-lettered, which stays `close_unflushed` (`closeD_retry`); the page now says so. |
| S-96 | 681 | lambo_stats | "either replayed from its durable intent by this server, or applied by the previous one with the fact carried over" | CODE-ONLY | `src/writeq/replay.rs:269` (carried over from a consumed row), `:505` (replayed by this server) | Could pin: `src/memory/tests/replay.rs` assertion on the receipt. |
| S-97 | 682 | lambo_stats | "the queue was full when you were acked. Nothing was written." | CONTRADICTED | `src/writeq/admission.rs:131-188` (`DropReason`) | `dropped` is also answered for the payload cap, a held lane, and a closing session or lost lease. |
| S-98a | 683 | lambo_stats | "This server issued the receipt and no longer holds its outcome." | PROVEN | `lookupMissing_expired` in `Receipts.lean`; `the_four_non_answers_are_distinguishable` in `src/writeq/pipeline_tests/receipts.rs` |  |
| S-98b | 683 | lambo_stats | "Receipts are kept for 300 seconds." | CONTRADICTED | `expire_keeps_unsettled`, `evict_keeps_unsettled`, `expire_drops_only_old` in `Receipts.lean`; `src/writeq/receipts.rs:33-48` | Retention runs from settling, unsettled receipts never expire, and once more than 4096 receipts are held (unsettled ones count) the oldest settled are evicted, in issue order, possibly before 300 s (`Receipts::evict`). |
| S-99 | 684 | lambo_stats | "A **different** server process issued it and no durable record of it survived." | PROVEN | `lookupMissing_restartLost` in `Receipts.lean`; `a_foreign_receipt_is_named_restart_lost_not_unknown` in `src/mcp/server/tests/receipts.rs` |  |
| S-100 | 684 | lambo_stats | "A write acked in the last flush interval before a crash answers this way." | CODE-ONLY | restart map seeded from loaded intents in `src/writeq.rs`; `lookupMissing_restartLost` in `Receipts.lean` | Timing is approximate. Could pin: a crash test that kills the store before a flush. |
| S-101 | 685 | lambo_stats | "This server has never handed out that id." | PROVEN | `lookupMissing_neverIssued` in `Receipts.lean`; `the_four_non_answers_are_distinguishable` in `src/writeq/pipeline_tests/receipts.rs` | Only for this process's epoch; a fabricated epoch answers `restart_lost`. |
| S-102a | 687 | lambo_stats | "A receipt is scoped to the agent that created it and to the session that submitted it" | TESTED | `another_agents_receipt_is_refused_through_lambo_stats` in `src/mcp/server/tests/receipts.rs`; `two_projects_sharing_an_agent_id_get_only_their_own_layer_receipts` in `src/mcp/server/tests/scoped_writes.rs` |  |
| S-102b | 687 | lambo_stats | "asking from a different agent or session answers `forbidden`" | CONTRADICTED | `src/mcp/server/tools/scope.rs:383-400`; `src/writeq/receipts.rs:1245` | A different session that does not share the issuing pipeline answers `restart_lost`. |
| S-102c | 687 | lambo_stats | "and does not consume its piggyback." | CODE-ONLY | `src/mcp/server/tools/stats.rs:75` (no `mark_delivered` on `Forbidden`) | Could pin: a forbidden ask followed by the owner's piggyback. |
| S-103 | 687 | lambo_stats | "Older durable intents that lack a recorded destination also answer `forbidden` after restart" | TESTED | `legacy_restart_receipts_without_a_destination_fail_closed_for_every_session` in `src/writeq/pipeline_tests/receipts.rs` |  |

### lambo_stats: write queue

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| S-104 | 689 | lambo_stats / Write queue keys | "**Write queue keys**, always present because every write goes through the queue" | CONTRADICTED | `src/mcp/server/stats.rs:322-330` | The key list omits `write_queue_replay_blocked`, which is emitted unconditionally. |
| S-105 | 691 | lambo_stats | "an acked write is recorded as an intent at admission" | CONTRADICTED | `src/writeq/admission.rs:857` | Only admitted writes get an intent; a `dropped` write is acked with none. |
| S-106 | 691 | lambo_stats | "a clean shutdown flushes every intent not yet applied, so a queue that cannot drain defers work to the next server on the session instead of losing it" | PROVEN | `shutdown_exactly_one` in `Drain/Spec/Close.lean`; `a_close_that_cannot_drain_defers_acked_writes_as_durable_intents` in `src/writeq/pipeline_tests/drain.rs` | Holds for the writes the close sets aside (admitted, still unsettled: running, held or queued), when the final flush completes and the store is persistent (with `store.kind = "memory"` nothing survives a restart). A write already settled in session is not deferred: one that failed, a lookup timeout included, had its intent consumed `failed` and is not owed. A set-aside write whose intent a batch dead-lettered before the close dropped is not deferred: since #345 it answers `close_unflushed` (`shutdown_exactly_one`, `closeD_durable_iff`), and the page says so, in this paragraph as in the receipt table. Was `close_answer`, `owed_in_log`, stated over the worker before #295. |
| S-107 | 691 | lambo_stats | "`write_queue_lane_bound` (64) is how many of *your* writes can be outstanding at once" | PROVEN | `writeQueueLaneMax_eq`, `admit_lane_bound` in `Receipts.lean`; `receipts` in `src/formal_constants_tests.rs`; `a_burst_past_the_lane_bound_drops_and_counts_it` in `src/writeq/pipeline_tests/admission.rs` | 64 is a sixteenth of 1024. Counts include held writes. |
| S-108 | 691 | lambo_stats | "`write_queue_bound` (1024) is the ceiling across every agent on the server, sized from how many receipts Lambo will hold" | CONTRADICTED | `writeQueueMax_eq`, `queue_fits_in_retention` in `Receipts.lean`; `src/writeq.rs:228` | The value and its derivation are proven, but the bound is per session pipeline, not per server. |
| S-109 | 691 | lambo_stats | "Both are fixed shares rather than measurements, deliberately" | TESTED | `src/writeq/calibration.rs:482-483`; `the_stats_payload_reports_the_measured_bound_and_the_drop_count` in `src/mcp/server/tests/stats.rs` |  |
| S-110a | 691 | lambo_stats | "A single busy agent meets the lane bound first" | TESTED | `a_burst_past_the_lane_bound_drops_and_counts_it` in `src/writeq/pipeline_tests/admission.rs`; `tryAdmit` (Receipts.lean, definition) | No theorem states the check order. |
| S-110b | 691 | lambo_stats | "and its receipt says which bound refused it." | CODE-ONLY | `src/writeq/admission.rs` `DropReason::describe` | Could pin: assert the lane-full text in the burst test. |
| S-111 | 691 | lambo_stats | "count toward both bounds and the payload cap until they settle" | PROVEN | `runW_caps` in `Drain/Spec/Worker.lean`; `held_writes_are_retried_without_a_new_write_even_when_the_lane_is_full` in `src/writeq/pipeline_tests/hold.rs` |  |
| S-112 | 691 | lambo_stats | "a refusal they cause tells you to resubmit later rather than to wait on their receipts." | CODE-ONLY | `src/writeq/admission.rs` `DropReason::HeldLane` | Could pin: assert the `HeldLane` text in the hold test. |

### lambo_stats: what a crash can lose

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| S-113 | 693 | lambo_stats / What a crash can lose | "The intent is recorded in the write-behind log, not written to the store at admission." | CODE-ONLY | `src/writeq/admission.rs:857` (`record_write_intent`) | The drain model (`Drain/Spec/Base.lean`) assumes this shape (admission puts are logged first). Could pin: a store read between admission and flush. |
| S-114 | 693 | lambo_stats / What a crash can lose | "which runs every `backend_flush_interval` (1 second by default) while the store is taking writes." | CODE-ONLY | `src/config.rs:286` | Could pin: a default-config test. |
| S-115 | 695 | lambo_stats / What a crash can lose | "**Clean shutdown:** no acked write is lost, once the final flush completes and provided the session never dead-lettered a batch or degraded" | CONTRADICTED | `shutdown_exactly_one` in `Drain/Spec/Close.lean` and `no_silent_loss_fixed` in `Flush/Loop.lean` quantify over admitted jobs; `one_agents_burst_never_loses_an_acked_write_at_a_clean_close` in `src/writeq/pipeline_tests/drain.rs` | Literally false for a write acked as `dropped`. True for admitted writes, by composing the two theorems. |
| S-116 | 695 | lambo_stats / What a crash can lose | "That flush carries every intent not yet applied, and the next server replays them (`intent_durable`)." | PROVEN | `shutdown_exactly_one` in `Drain/Spec/Close.lean` | "Every intent not yet applied" holds for the writes the close sets aside (admitted, still unsettled: running, held or queued); a write that failed in session, a lookup timeout included, had its intent consumed and is not owed. Premise: a persistent store. "Replays" means the rows are owed; the next serve replays them only once its embedder answers the liveness embed (the page now says "remain owed for replay"). An intent a batch dead-lettered before the close dropped is not carried, and since #345 its write answers `close_unflushed`, not `intent_durable` (`shutdown_exactly_one`, `closeD_durable_iff`; `a_close_with_an_empty_tail_does_not_vouch_for_a_dead_lettered_intent` in `src/memory/tests/replay.rs`). Was `close_answer`, `owed_in_log`, stated over the worker before #295. |
| S-117a | 695 | lambo_stats / What a crash can lose | "A shutdown whose final flush does not complete answers the receipts it set aside `close_unflushed`." | PROVEN | `closeD_retry` (`Drain/Spec/Close.lean`, its first conjunct); `an_unflushed_close_answers_close_unflushed_and_a_retry_upgrades_it` in `src/writeq/pipeline_tests/drain.rs` | For a write the close set aside. Split from S-117 (2026-11-23); was `close_answer`, stated over the worker before #295. |
| S-117b | 695 | lambo_stats / What a crash can lose | "That close does not lose its unflushed tail: the tail goes back to the write-behind log, and a retried `close()` whose flush completes saves it [...]. The tail is lost, as in a crash, only if the process exits before a retry succeeds. A handle that lost its lease to another writer is the exception: its close discards the tail at once" | CODE-ONLY | `src/memory/shutdown.rs` `Memory::close` (the failed flush drops `tail`, whose `Drop` puts the batch back at the front of the log, `push_front_log`), `Memory::close_fenced` (the tail is discarded); `closeD_retry` in `Drain/Spec/Close.lean` for the receipts' upgrade | Split from S-117 (2026-11-23). The page said the failed close "loses its unflushed tail, as a crash does", which was wrong: the tail returns to the log. The flush itself is not modelled in the drain model (`Drain/*.lean`). Since #345 the retry upgrades only the receipts whose intent was not dead-lettered (`closeD_retry`, `a_retried_close_upgrades_only_the_intents_it_can_vouch_for`), and the page says so. |
| S-118 | 696 | lambo_stats / What a crash can lose | "writes acked since the last flush can be lost, which is up to about one flush interval of writes" | NOT CHECKABLE | timing | The drain model (`Drain/Spec/Close.lean`) models a crash as a durable prefix, with no time. |
| S-119 | 696 | lambo_stats / What a crash can lose | "Their intents never reached the store, so nothing replays them, and their receipts answer `restart_lost` on the next server." | PROVEN | `lookupMissing_restartLost` in `Receipts.lean`; the current serve applies only stored, unconsumed rows (`serveR_applied_pending`, `Drain/Spec/Close.lean`, both passes) | Was `replay_applied_pending`, stated over the replay before #294, then `replayD_facts`, `loopD_facts` (one per pass), which `serveR_applied_pending` composes. |
| S-120 | 696 | lambo_stats / What a crash can lose | "Everything that was flushed survives: applied writes are in the store, and flushed intents not yet applied are replayed on restart." | CODE-ONLY | `flushed_write_never_reapplied`, `shutdown_exactly_one` in `Drain/Spec/Close.lean` (were `crash_never_reapplies`, `owed_in_log`, over the worker before #295) | No theorem says every owed row is replayed; an embedder outage defers them. Could pin: a theorem that the next serve's load contains every unconsumed row of the durable prefix. |

### lambo_stats: rate keys and replay

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| S-121 | 698 | lambo_stats | "The rate keys are telemetry about your embedder, not the source of any bound." | CODE-ONLY | `src/writeq/calibration.rs:482-483` | Could pin: S-109's test. |
| S-122 | 698 | lambo_stats | "`probe` for the startup measurement, `observed` once your own writes have been timed" | CODE-ONLY | `src/writeq/calibration.rs:341-346` | Could pin: a calibration test on the tag. |
| S-123 | 698 | lambo_stats | "the four-wide one is `null` when the startup probe could not finish it in time" | CODE-ONLY | `src/writeq/calibration.rs:from_serial_probe` (leaves `items_per_sec` `None`), used at `:779` when the concurrent leg runs out of budget | Could pin: a probe test with a serial embedder. |
| S-124 | 698 | lambo_stats | "while the source is `probe` the two are the same number" | CODE-ONLY | `src/writeq/calibration.rs:from_probe`, `from_serial_probe` (both set the probe's serial figure to the serial rate) | Could pin: `a_shared_calibration_keeps_the_probe_fields_and_per_session_observations` in `src/mcp/server/tests/stats.rs`. |
| S-125 | 698 | lambo_stats | "two concepts of about 340 bytes each" | CODE-ONLY | `src/writeq/calibration.rs` `PROBE_CONCEPT_BYTES` = (1024 - 4 - 3) / 3 = 339 | A test checks the framing arithmetic. |
| S-126 | 698 | lambo_stats | "`write_queue_probe_optimism` is that gap as a ratio, the probe's figure divided by the observed one" | CODE-ONLY | `src/writeq/calibration.rs:507-514` | `null` until observed takes over. Could pin: a unit test of `probe_optimism`. |
| S-127 | 698 | lambo_stats | "over your last 256 applied writes" | TESTED | `apply_latency_counts_the_queue_wait_and_only_applied_writes` in `src/writeq/pipeline_tests/receipts.rs`; `the_apply_latency_window_reports_recent_percentiles` in `src/writeq/tests/receipts.rs` | The window is pipeline-wide, not per agent. |
| S-128 | 698 | lambo_stats | "A derive or record_action embeds all of its texts in one embedder call when the embedder batches (the candle adapter does)" | CODE-ONLY | `src/embed/candle.rs:1755` (`embed_batch`) | Could pin: a call-count test with a batching fixture. |
| S-129 | 700 | lambo_stats | "a non-zero value means acked writes did not happen, and each one says so on its own receipt." | CODE-ONLY | `src/writeq/admission.rs` (dropped receipts) | Could pin: S-107's burst test asserting each dropped receipt. |
| S-130 | 700 | lambo_stats | "`write_queue_dropped_closed` is the part of that total refused because the session was shutting down" | CODE-ONLY | `src/mcp/server/stats.rs` (`dropped_closed`) | Could pin: a close-then-submit test. |
| S-131 | 700 | lambo_stats | "`write_queue_deferred` counts acked writes a clean shutdown handed to the NEXT server as durable intents" | CODE-ONLY | `src/writeq/drain.rs:313-317` (only on `CloseFlush::Durable`) | Could pin: assert the counter in the S-106 test. |
| S-132 | 700 | lambo_stats | "they are not summed into `write_queue_applied`, which counts only this server's own accepted writes." | CODE-ONLY | `src/mcp/server/stats.rs` (`replayed`) | Could pin: a replay test reading both counters. |
| S-133 | 700 | lambo_stats | "`write_queue_replay_owed` is the other half of that pair and it is a debt, not a total" | CODE-ONLY | `src/mcp/server/stats.rs` (`replay_owed`) | Could pin: a replay test watching it fall. |
| S-134a | 700 | lambo_stats | "that write and the agent's later replayed writes wait while the replay goes on with other agents' writes" | CONTRADICTED | `src/writeq/replay.rs:547-566` (the `EmbedUnavailable` arm, `EMBEDDER_SICK_THRESHOLD`); `stepQ`'s `.unavailable` arm (`Drain/Spec/Replay.lean`) with `sickThreshold` (`Drain/Spec/Base.lean`); `a_transient_answer_at_replay_defers_the_agent_instead_of_reordering_it` in `src/memory/tests/replay.rs` | The replay does not always go on: the third transient answer in a row stops it as `embedder` (`EMBEDDER_SICK_THRESHOLD` = `sickThreshold` = 3), leaving that write, the deferred agents' writes and every write not yet reached owed, and the retry pass does not run. The streak is one count across agents (`src/writeq/replay.rs:346`), carried into the retry pass (`:371-386` does not reset it), and reset only by an applied write (`:482`) or an `Embed` or `ImageIdTaken` refusal (`:624-628`); a store input refusal, a `Reference` refusal, a decode refusal, a lookup timeout or a quarantined id leaves it. Below the threshold the test backs the claim, and `loopD_no_overtake` proves the agent's later writes do not apply ahead of the owed one. No test drives the stop; `drain` in `src/formal_constants_tests.rs` pins the constant to the model. Was TESTED on that test, and before that PROVEN on `loopD_no_overtake` and `stepQ_skip`. |
| S-134b | 700 | lambo_stats | "at the end the replay tries each waiting agent once more, from its oldest owed write." | CODE-ONLY | `replayP` (`Drain/Spec/Replay.lean`, definition); `replayP_progress` is conditional | Only a pass that reaches its end gets the retry: the loop takes it when the queue empties (`src/writeq/replay.rs:371-386`), so a pass that stops (S-134a's threshold, or a stop the next paragraph lists) has none; the page says the replay stops in the clause before. Could pin: a theorem that the retry pass visits each deferred agent's oldest owed row. |
| S-134c | 700 | lambo_stats | "What still waits after that is left, in the order you sent it, for the next start" | PROVEN | `replayP_preserves` in `Drain/Spec/Replay.lean` | Per agent, within one issuing process: no write the serve applies is later than one it leaves owed. |
| S-135 | 700 | lambo_stats | "it is `null` only while the replay runs or once nothing is owed" | PROVEN | `serveR_reported` in `Drain/Spec/Worker.lean`; `replay_blocked_names_the_reason_or_is_none` in `src/writeq/tests/receipts.rs` | The code also emits `image_config` (`src/writeq/counters.rs`, `ReplayBlockReason::ImageConfig`), which the doc names in the next sentence and the model has (`Block.imageConfig` in `Drain/Spec/Base.lean`, `stepQ`'s `config` arm); `serveR_reported` covers it as a reason that is not `null`. |
| S-136a | 700 | lambo_stats | "A replayed write whose receipt id is in another version of the receipt format (`lwr2.` and on)" | TESTED | `an_intent_in_another_receipt_format_is_quarantined_not_settled` in `src/memory/tests/replay.rs`; `src/writeq/receipts.rs:313` (`is_other_version`) | Covers the claim that such a write is left owed with the agent's later writes behind it. Was PROVEN by `stepQ_unknownFormat`, an `rfl` unfolding of the definition `stepQ` (`Drain/Spec/Replay.lean`), since deleted; `stepQ_skip` reads the same arm back, so it does not prove the claim either. |
| S-136b | 700 | lambo_stats | "the server log names it at every start." | CODE-ONLY | `src/writeq/replay.rs:236-252` | Could pin: a log-capture test. |
| S-136c | 700 | lambo_stats | "`DELETE FROM write_intents WHERE session_id = '<session>' AND receipt = '<receipt>';`, the same in SQLite and Postgres" | CODE-ONLY | `migrations/sqlite/001_init.sql:240`, `migrations/postgres/001_init.sql:242`, `migrations/cockroach/001_init.sql:334` (PK `session_id, receipt`) | Could pin: run the statement in an adapter test. |
| S-136d | 700 | lambo_stats | "A receipt id that is simply malformed settles its write `failed`." | TESTED | `an_intent_with_an_unparseable_receipt_id_is_settled_failed` in `src/memory/tests/replay.rs` | Was PROVEN by `stepQ_badId`, an `rfl` unfolding of the definition `stepQ` (`Drain/Spec/Replay.lean`), since deleted; `stepQ_failed` reads the same arm back, so it does not prove the claim either. |
| S-137 | 700 | lambo_stats | "Order across a restart holds among the writes an earlier server left owed, not between them and new ones" | CODE-ONLY | `src/writeq/replay.rs:spawn_replay` (owed rows replay in order in one task; new writes are admitted beside it) | New admissions interleaved with the replay are not modelled. Could pin: a test admitting during replay. |

### lambo_stats: ledger keys

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| S-138 | 702 | lambo_stats | "When the server was started with `serve --ledger`, the payload also carries `ledger_path`" | CODE-ONLY | `src/mcp/server/stats.rs:164-196` | All six keys are absent without `--ledger`. Could pin: a stats test with and without a ledger. |
| S-139 | 702 | lambo_stats | "and they sum to the total." | CODE-ONLY | `src/ledger.rs:188-190` | Could pin: a unit assertion. |
| S-140 | 702 | lambo_stats | "`ledger_queued_lines` is the writer's queue depth: lines accepted but not yet on disk." | CODE-ONLY | `src/ledger.rs` `queued` | Could pin: a FIFO-path test. |
| S-141 | 702 | lambo_stats | "The counts are the session's own" | CODE-ONLY | `src/mcp/server/stats.rs` (`session_counters`) | Could pin: a two-session ledger test. |
| S-142 | 702 | lambo_stats | "The write queue keys above have no such switch, because there is no mode in which writes bypass the queue." | CODE-ONLY | `src/mcp/server/stats.rs` (unconditional block) |  |

### How the server introduces itself

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| S-143 | 706 | How the server introduces itself | "For a session called `demo`, the instructions read:" | CODE-ONLY | `src/mcp/server.rs:512-544` | The block matches the code word for word (checked by script). `src/mcp/server/tests/schemas.rs` pins substrings only. Could pin: a golden test on `get_info().instructions`. |
| S-144 | 737 | How the server introduces itself | "A layered session (see [Layers](/config#layers)) appends one more paragraph, naming its layers, how `scope` reads them and how to write to one" | CODE-ONLY | `src/mcp/server.rs:560-572`; `src/mcp/server/tests/layered.rs:233-237, 709` | The text at 740-750 matches the code word for word. |
| S-145 | 737 | How the server introduces itself | "appends one more paragraph" | CONTRADICTED | `src/mcp/server.rs:560` | Nit: the code appends to the same paragraph after one space, with no line break. |

### Limits

| id | line | section | claim | class | backing | notes |
|---|---|---|---|---|---|---|
| S-146 | 755 | Limits | "the published tool schemas carry the same bounds (a `maxLength` or an `enum` on every string, `minimum` and `maximum` on every integer)" | CONTRADICTED | `src/mcp/server/params.rs:243, 251, 303-312`; `published_schemas_carry_runtime_maxima` in `src/mcp/server/tests/schemas.rs` | The string and integer bounds are published, but the per-call counts (64, 256, 512, 32) have no `maxItems`. |
| S-147 | 759 | Limits | "Any single string \| 16 KB" | CONTRADICTED | `src/mcp/server/tests/schemas.rs:540-552`; `src/surface/image.rs` | `image.data` may be 2,796,204 characters and `image_id` at most 64 bytes. |
| S-148 | 760 | Limits | "`top_k` \| 100" | TESTED | `constants_match_the_t8_2_values` in `src/surface/limits.rs`; schema test |  |
| S-149 | 761 | Limits | "`traversal_depth` and inspect `depth` \| 5" | TESTED | same tests |  |
| S-150 | 762 | Limits | "`max_tokens` \| 100,000" | TESTED | same tests |  |
| S-151 | 763 | Limits | "Concepts per `lambo_derive` \| 64" | TESTED | `constants_match_the_t8_2_values` in `src/surface/limits.rs` | Not published as `maxItems`. |
| S-152 | 764 | Limits | "`parent_of` pairs per `lambo_derive` or `lambo_derive_image` \| 256, and 512 concepts and pairs combined" | CODE-ONLY | `src/graph/hybrid.rs:252-253, 812` | Could pin: a 257-pair refusal test. |
| S-153 | 765 | Limits | "Targets per `lambo_record_action`, combined \| 64" | TESTED | `constants_match_the_t8_2_values` in `src/surface/limits.rs` |  |
| S-154 | 766 | Limits | "`depends_on` references per concept in a `lambo_derive` \| 8, and 32 per call" | CODE-ONLY | `src/graph/cite.rs:122-124` | Only the per-concept 8 is a schema `maxItems`. Could pin: a 33-reference refusal test. |
| S-155 | 767 | Limits | "`against` references per concept in a `lambo_derive` \| 8, and 32 per call" | CODE-ONLY | `src/graph/cite.rs:139-141` | Could pin: as S-154. |
| S-156 | 768 | Limits | "`against` references per `lambo_record_action` \| 8" | CODE-ONLY | `src/graph/cite.rs:161` (`ACTION_AGAINST`) | Could pin: a 9-reference refusal test. |
| S-157 | 769 | Limits | "Reservation TTL \| 3600 seconds" | TESTED | `constants_match_the_t8_2_values` in `src/surface/limits.rs`; schema test |  |
| S-158 | 770 | Limits | "Neighbours rendered by `lambo_inspect` \| 200" | TESTED | `constants_match_the_t8_2_values` in `src/surface/limits.rs` | The constant is pinned; rendering is CODE-ONLY (S-30). |
| S-159 | 771 | Limits | "Candidates listed for an ambiguous focus \| 10" | TESTED | `constants_match_the_t8_2_values` in `src/surface/limits.rs` | The constant is pinned; truncation is CODE-ONLY (S-26). |
| S-160 | 772 | Limits | "`wait_ms` on `lambo_stats` \| 34000 milliseconds" | TESTED | `published_schemas_carry_runtime_maxima` in `src/mcp/server/tests/schemas.rs` |  |
| S-161 | 773 | Limits | "Write receipts kept \| 300 seconds, or 4096 receipts, whichever binds first" | CONTRADICTED | `expire_keeps_unsettled`, `evict_keeps_unsettled` in `Receipts.lean`; `src/writeq/receipts.rs:33-48, 930-940` | Not a cap: each settled receipt is kept 300 s from settling, or less once more than 4096 receipts are held (the count includes unsettled ones; only settled ones are evicted, oldest first). Unsettled receipts are kept until they settle. |
| S-162 | 774 | Limits | "1, at most 2 MiB decoded (2,796,204 base64 characters) and 4096 pixels a side" | CODE-ONLY | `src/surface/image.rs:53-62` | ceil(2,097,152 / 3) x 4 = 2,796,204. Could pin: a schema maxLength assertion already covers the base64 cap. |
| S-163 | 775 | Limits | "Values in a `lambo_derive_image` vector \| 4096" | TESTED | schema test (`vector.contract.dim` max) |  |
| S-164 | 776 | Limits | "16,384 bytes with its ` [image:<image_id>]` suffix (16,374 at most, with a one-character id)" | TESTED | schema test (caption maxLength = `MAX_CAPTION_BYTES`); `src/surface/image.rs:83` | 16,384 - 9 - 1 = 16,374. Consistent with line 533. |
| S-165 | 777 | Limits | "so 8,189 for a concept sent alone" | TESTED | `src/graph/hybrid/tests/planning.rs:1164` | (16,384 - 5) / 2 = 8,189. |
| S-166 | 778 | Limits | "One request, on every transport \| 4 MiB" | TESTED | `src/mcp/serve/http_guards.rs:592`; `src/mcp/serve/frames.rs:105`; `src/mcp/serve/tests/frames.rs` |  |
| S-167 | 780 | Limits | "Every limit above is a maximum." | CONTRADICTED | as S-161 | The receipts row is a retention floor, not a maximum. |
| S-168 | 780 | Limits | "`top_k`, `max_tokens`, and `ttl_seconds` also have a minimum of `1`, so `0` is refused." | TESTED | `published_schemas_carry_runtime_maxima` in `src/mcp/server/tests/schemas.rs` |  |
| S-169 | 780 | Limits | "`wait_ms` is the one limit that **clamps rather than refuses**" | CODE-ONLY | `src/writeq/receipts.rs:1078` | Could pin: an MCP-level call with `wait_ms` 100000. |
| S-170 | 782 | Limits / The request size limit | "Every transport caps one request at 4 MiB before it parses any of it" | TESTED | `an_oversized_frame_is_discarded_without_being_buffered` in `src/mcp/serve/tests/frames.rs` |  |
| S-171 | 782 | Limits / The request size limit | "Over HTTP it is refused with `413`" | CODE-ONLY | `src/mcp/serve/http_guards.rs:839, 874` | Could pin: an HTTP body-limit test. |
| S-172 | 782 | Limits / The request size limit | "the request line is discarded unread up to its newline and logged at WARN with its size, never its content" | TESTED | `a_frame_one_byte_over_the_cap_is_dropped_and_the_stream_resynchronises` in `src/mcp/serve/tests/frames.rs` | The WARN content is not asserted. |
| S-173 | 782 | Limits / The request size limit | "answered with a JSON-RPC error, code `-32600`, message `request too large (over 4 MiB)`" | CODE-ONLY | `src/mcp/serve/frame_id.rs:38-42` | Could pin: assert the reply frame in the frames tests. |
| S-174 | 782 | Limits / The request size limit | "The error carries the request's `id` when Lambo can read it from the start or the end of the line" | CODE-ONLY | `src/mcp/serve/frame_id.rs` | Could pin: unit tests on `IdProbe` with `id` before and after `params`. |
| S-175 | 782 | Limits / The request size limit | "The connection stays open and the session goes on serving the next request." | TESTED | `a_frame_one_byte_over_the_cap_is_dropped_and_the_stream_resynchronises` in `src/mcp/serve/tests/frames.rs` |  |
| S-176 | 782 | Limits / The request size limit | "A line cut off by the end of input is not answered." | TESTED | `an_oversized_frame_cut_off_by_end_of_input_gets_no_reply` in `src/mcp/serve/tests/frames.rs` |  |
| S-177 | 784 | Limits | "every string at 16 KB, is about 9.5 MB, and a `lambo_derive_image` with a full image and 256 pairs about 11.2 MB" | NOT CHECKABLE | arithmetic; `src/mcp/serve/frames.rs:94-104` | 576 x 16,384 is about 9.44 MB; adding 2.80 MB gives about 11.2 MB. JSON overhead is not exact. |
| S-178 | 784 | Limits | "an image or vector over its own limit is still refused by the tool, which names the limit." | CODE-ONLY | `src/surface/image.rs` | Could pin: a 3 MiB image under a 4 MiB request. |
| S-179 | 786 | Limits / The embedding-text limit | "then the call's text: all of the call's concepts joined by `; `" | CODE-ONLY | `src/graph/hybrid.rs:392-416` (`context_text`, `derive_prompt`) | The separator before the call's text is a 5-byte string (space, 3-byte dash, space), omitted from the quote. Could pin: the existing framing arithmetic test. |
| S-180 | 786 | Limits / The embedding-text limit | "A concept sent alone is framed with itself, so it may be at most 8,189 bytes" | TESTED | `src/graph/hybrid/tests/planning.rs:1164-1182` |  |
| S-181 | 786 | Limits / The embedding-text limit | "Lambo checks this when the call arrives, before the ack, and refuses it as a bad parameter that names the part that is too long" | CODE-ONLY | `check_embed_context` in `src/graph/hybrid.rs` | The message is tested in `planning.rs`; timing before the ack is not. Could pin: an MCP derive over the limit asserting no receipt. |
| S-182 | 786 | Limits / The embedding-text limit | "It checks every concept and end, because whether one matches an existing concept is only known when the write is applied" | CODE-ONLY | `src/graph/hybrid.rs:437-480` | Could pin: an over-limit concept that matches an existing one. |
| S-183 | 786 | Limits / The embedding-text limit | "For `lambo_derive_image` only its `parent_of` ends are framed, with the caption and its suffix" | CODE-ONLY | `src/graph/hybrid.rs` (`supplied` skipped) | Could pin: `src/mcp/server/tests/derive_image.rs:586` region. |
| S-184 | 786 | Limits / The embedding-text limit | "A store without vector search embeds nothing and takes any string up to 16 KB." | CODE-ONLY | `validate_embed_context` in `src/graph/hybrid.rs` (`embeds` flag) | Could pin: a derive at 16 KB on a store without vector search. |
| S-185 | 788 | Limits | "`lambo_inspect` renders at most 200 neighbours in total across every hop, not 200 per hop." | CODE-ONLY | `src/surface/neighbourhood.rs:155` (one budget before the hop loop) | Could pin: a two-hop graph with 150 nodes per hop. |

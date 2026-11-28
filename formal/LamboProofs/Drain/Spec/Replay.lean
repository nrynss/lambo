/-
# Write-queue drain: the replay

The replay of a session's durable intents at serve: its step (`stepQ`), the
loop that defers an agent at a transient answer or a quarantined id (`loopD`),
the retry pass (`replayP`), the block reason (`serveQ`, reported by
`Worker.lean`'s `serveR`), and the load order (`replayOrder`).

Rust: `src/writeq/replay.rs` (`spawn_replay`, `replay_order`);
`src/store/replay_flush.rs`; `ReceiptId` (`src/writeq/receipts.rs`);
`ReplayBlockReason` (`src/writeq/counters.rs`); the adapters' load order
(`src/store/{sqlite,pg}/session_load.rs`); `is_cycle_refusal`,
`is_input_refusal` (`src/types/mod.rs`).

Results:
* `stepQ_failed`, `stepQ_skip`: which intents the replay settles `failed`, and which it
  leaves owed with their agent deferred.
* `unavailable_skips`, `unavailable_stops`, `stepQ_sessionWide`: a transient answer counts
  toward the threshold, the third in a row stops the replay, and so does any other error
  that is not an input refusal.
* `loopD_no_overtake`: no write applies while an earlier one of its agent is left owed.
* `replayOrder_sorted`: each process's intents load in sequence order, with no clock assumption.
* `replayOrder_epochs`, `replayOrder_agrees`: across processes the adapters' order is kept, and
  while the clock behaves the load is the adapters'.
* `replayP_progress`: if the retry pass gets an answer for every write, nothing stays owed.
* `replayP_preserves`: a serve applies each agent's writes in order, none after one left owed.
* `replay_dead_letter_two_restarts`: a rejected mixed batch settles the bad intent and
  leaves its neighbour owed once.

Boundary: each replay step is atomic and a run's result is an input per
write. A deferred agent stays deferred for the rest of the serve, and the
retry pass is one more attempt, not a timer. A deferred agent's intent is
passed over before its run result is read, where the Rust checks the lease
and the seal first: that moves only where a halting replay stops. `replayOrder`
regroups a row whose id does not parse with its process, where
`replay_order` leaves it in place; such a row is never applied.
-/

import LamboProofs.Drain.Spec.Base
import LamboProofs.Flush.Loop

namespace Lambo.Drain

open Lambo.Receipts (Answer Entry settle Lane)

/-! ## The step -/

/-- The errors the replay settles `failed` and goes on past (`spawn_replay`'s content arm):
`Embed`, `ImageIdTaken`, `Reference`, and an input refusal (`StoreError::is_input_refusal`),
a cycle refusal among them. -/
def Err.refusesInput : Err → Bool
  | .embed => true
  | .imageIdTaken => true
  | .reference => true
  | .cycle => true
  | .inputRefusal => true
  | _ => false

/-- `spawn_replay`'s step: what the loop does with one intent it reaches, and the streaks
after it, arm by arm in source order. -/
def stepQ (image : Bool) (rr : RR) (s : Streaks) : Step × Streaks :=
  match rr with
  | .halt => (.stop .unset, s)
  | .unknownFormat => (.skip, s)
  | .badId => (.failed, s)
  | .decodeRefused => (.failed, s)
  | .run .ok => (.applied, ⟨0, 0⟩)
  | .run (.err e) =>
    match e with
    | .lookupTimeout =>
      if lookupTimeoutLimit ≤ s.lookup + 1 then (.stop .other, { s with lookup := s.lookup + 1 })
      else (.failed, { s with lookup := s.lookup + 1 })
    | .unavailable =>
      if sickThreshold ≤ s.transient + 1 then
        (.stop .embedder, { s with transient := s.transient + 1 })
      else (.skip, { s with transient := s.transient + 1 })
    -- Only `Embed` and `ImageIdTaken` prove the embedder answered and reset its streak.
    | .embed => (.failed, { s with transient := 0 })
    | .imageIdTaken => (.failed, { s with transient := 0 })
    | .reference => (.failed, s)
    | .cycle => (.failed, s)
    | .inputRefusal => (.failed, s)
    | .config => (.stop (if image then .imageConfig else .other), s)
    | .store => (.stop .other, s)
    | .conflict => (.stop .other, s)
    | .softLock => (.stop .other, s)
    | .other => (.stop .other, s)

/-- The replay settles an intent `failed` exactly when its receipt id is malformed, its payload
does not decode, its run is refused for its input, or its vector lookup times out below the
limit. Rust test `an_intent_with_an_unparseable_receipt_id_is_settled_failed`. -/
abbrev Spec.stepQ_failed : Prop :=
  ∀ (img : Bool) (rr : RR) (s : Streaks),
    (stepQ img rr s).1 = .failed ↔
      rr = .badId ∨ rr = .decodeRefused ∨
        ∃ e, rr = .run (.err e) ∧
          (e.refusesInput = true ∨ (e = .lookupTimeout ∧ s.lookup + 1 < lookupTimeoutLimit))

/-- The replay leaves an intent owed and defers its agent exactly at a receipt id of another
format version or a transient embedder answer below the threshold. Rust test
`an_intent_in_another_receipt_format_is_quarantined_not_settled`. -/
abbrev Spec.stepQ_skip : Prop :=
  ∀ (img : Bool) (rr : RR) (s : Streaks),
    (stepQ img rr s).1 = .skip ↔
      rr = .unknownFormat ∨ (rr = .run (.err .unavailable) ∧ s.transient + 1 < sickThreshold)

/-- A transient embedder answer below the threshold leaves the intent owed and adds one to the
transient streak. -/
abbrev Spec.unavailable_skips : Prop :=
  ∀ (img : Bool) (s : Streaks),
    s.transient + 1 < sickThreshold →
    stepQ img (.run (.err .unavailable)) s = (.skip, { s with transient := s.transient + 1 })

/-- The third transient in a row with nothing answered between stops the replay as `embedder`
(`EMBEDDER_SICK_THRESHOLD`). -/
abbrev Spec.unavailable_stops : Prop :=
  ∀ (img : Bool) (s : Streaks),
    sickThreshold ≤ s.transient + 1 →
    (stepQ img (.run (.err .unavailable)) s).1 = .stop .embedder

/-- Any error that is neither an input refusal nor transient stops the replay: a store error
that can mean an inconsistent graph or store, `Config`, a lost lease, anything else. -/
abbrev Spec.stepQ_sessionWide : Prop :=
  ∀ (img : Bool) (e : Err) (s : Streaks),
    e.refusesInput = false →
    e.transient = false →
    ∃ b, (stepQ img (.run (.err e)) s).1 = .stop b

/-! ## The loop -/

/-- `spawn_replay`'s loop: `d` holds the deferred agents, whose intents are
passed over unconsumed; a `skip` defers the intent's agent. -/
def loopD (step : Bool → RR → Streaks → Step × Streaks) (rout : Job → RR) :
    Streaks → List Nat → List Intent → ROut
  | _, _, [] => ROut.empty
  | s, d, i :: rest =>
    if i.job.agent ∈ d then loopD step rout s d rest
    else
      match step i.job.image (rout i.job) s with
      | (.applied, s') =>
        let o := loopD step rout s' d rest
        { o with
          answers := (i.job.key, .appliedAfterRestart) :: o.answers
          log := [.write i.job.key, .consume i.job.key .appliedAfterRestart] :: o.log
          applied := i.job :: o.applied }
      | (.failed, s') =>
        let o := loopD step rout s' d rest
        { o with
          answers := (i.job.key, .failed) :: o.answers
          log := [.consume i.job.key .failed] :: o.log
          failed := i.job :: o.failed }
      | (.skip, s') => loopD step rout s' (i.job.agent :: d) rest
      | (.stop b, _) => { ROut.empty with block := some b }

/-- `spawn_replay`'s first pass: nothing owed, nothing to do; otherwise the
liveness embed gates the loop. -/
def replayD (step : Bool → RR → Streaks → Step × Streaks) (live : Bool) (rout : Job → RR)
    (intents : List Intent) : ROut :=
  match pendingOf intents with
  | [] => ROut.empty
  | p => if live then loopD step rout ⟨0, 0⟩ [] p else { ROut.empty with block := some .embedder }

/-- **No write overtakes an earlier one of its agent within a serve**: when the
loop applies an intent, every earlier intent of its agent was settled in that
serve, for any step and any run results. Rust test
`a_transient_answer_at_replay_defers_the_agent_instead_of_reordering_it`. -/
abbrev Spec.loopD_no_overtake : Prop :=
  ∀ (step : Bool → RR → Streaks → Step × Streaks) (rout : Job → RR),
    ∀ (pre : List Intent) (ix : Intent) (post : List Intent) (s : Streaks) (d : List Nat),
    ((pre ++ ix :: post).map (·.job)).Nodup →
    ix.job ∈ (loopD step rout s d (pre ++ ix :: post)).applied →
    ∀ i ∈ pre, i.job.agent = ix.job.agent →
      i.job ∈ (loopD step rout s d (pre ++ ix :: post)).applied ∨
        i.job ∈ (loopD step rout s d (pre ++ ix :: post)).failed

/-- Per-epoch sequence order of a list of rows. -/
abbrev EpochSorted (l : List Intent) : Prop :=
  l.Pairwise (fun a b => a.job.epoch = b.job.epoch → a.job.rid ≤ b.job.rid)

/-! ## The load order (`replay_order`) -/

/-- The intent with the smallest sequence number among `x` and those of `l`
in `x`'s epoch (`x` itself, or the first such, on a tie). -/
def minE (x : Intent) : List Intent → Intent
  | [] => x
  | y :: ys =>
    minE (if y.job.epoch = x.job.epoch ∧ y.job.rid < x.job.rid then y else x) ys

/-- `l` with its first `m` replaced by `x`. -/
def swapIn (m x : Intent) : List Intent → List Intent
  | [] => []
  | y :: ys => if y = m then x :: ys else y :: swapIn m x ys

/-- Selection within epochs: each position keeps its epoch, and an epoch's
positions take its intents in sequence order. `n` is fuel (`regroup` passes
the length). -/
def regroupN : Nat → List Intent → List Intent
  | 0, l => l
  | _, [] => []
  | n + 1, x :: xs =>
    if minE x xs = x then x :: regroupN n xs
    else minE x xs :: regroupN n (swapIn (minE x xs) x xs)

def regroup (l : List Intent) : List Intent := regroupN l.length l

/-- `replay_order`: the adapters' (`issued_ms`, `lane_seq`) order picks each
position's process, and each process's intents fill its positions in
`lane_seq` order. -/
def replayOrder (l : List Intent) : List Intent := regroup (loadOrder l)

/-- **Each process's intents load in sequence order, with no clock
assumption.** Rust test
`a_clock_step_between_two_admissions_does_not_reorder_their_replay`. -/
abbrev Spec.replayOrder_sorted : Prop :=
  ∀ (l : List Intent),
    EpochSorted (replayOrder l)

/-- **The adapters' order across processes is kept**: each position of the
load belongs to the same process as in the (`issued_ms`, `lane_seq`) order. -/
abbrev Spec.replayOrder_epochs : Prop :=
  ∀ (l : List Intent),
    (replayOrder l).map (·.job.epoch) = (loadOrder l).map (·.job.epoch)

/-- **While the clock behaves the load is the adapters'**: when no later
sequence number of a process has an earlier issue time, it is `loadOrder`. -/
abbrev Spec.replayOrder_agrees : Prop :=
  ∀ (l : List Intent),
    (∀ a ∈ l, ∀ b ∈ l, a.job.epoch = b.job.epoch → a.job.rid < b.job.rid →
      a.job.ms ≤ b.job.ms) →
    replayOrder l = loadOrder l

/-! ## The retry pass and the block reason -/

/-- One serve: the first pass, then, unless it stopped, one retry pass over
the rows it left owed, from streaks `s'` (the Rust carries the first pass's). -/
def replayP (step : Bool → RR → Streaks → Step × Streaks) (live : Bool) (rout rout' : Job → RR)
    (s' : Streaks) (intents : List Intent) : ROut :=
  let r1 := replayD step live rout intents
  match r1.block with
  | some _ => r1
  | none =>
    let r2 := loopD step rout' s' [] (pendingOf (applyLog intents r1.log))
    { answers := r1.answers ++ r2.answers
      log := r1.log ++ r2.log
      applied := r1.applied ++ r2.applied
      failed := r1.failed ++ r2.failed
      block := r2.block }

/-- The writes applied so far keep each agent's writes of one process in
sequence order, and none is later in sequence than a write of its agent and
process still owed in `rows`. -/
def OrderInv (rows : List Intent) (applied : List Job) : Prop :=
  applied.Pairwise (fun a b => a.agent = b.agent → a.epoch = b.epoch → a.rid ≤ b.rid) ∧
  ∀ x ∈ applied, ∀ i ∈ rows, i.outcome = none → x.agent = i.job.agent →
    x.epoch = i.job.epoch → x.rid ≤ i.job.rid

/-- **A serve keeps each agent's order through both passes**: what it applies
stays in sequence order per agent and process, and none of it is later than a
write of its agent and process left owed. -/
abbrev Spec.replayP_preserves : Prop :=
  ∀ (step : Bool → RR → Streaks → Step × Streaks) (live : Bool) (rout rout' : Job → RR)
    (s' : Streaks) (rows : List Intent) (A : List Job),
    (rows.map (·.job.key)).Nodup →
    EpochSorted rows →
    OrderInv rows A →
    OrderInv (applyLog rows (replayP step live rout rout' s' rows).log)
      (A ++ (replayP step live rout rout' s' rows).applied)

/-- What the loop met at each intent it deferred an agent at, in order. -/
def skipsOf (step : Bool → RR → Streaks → Step × Streaks) (rout : Job → RR) :
    Streaks → List Nat → List Intent → List RR
  | _, _, [] => []
  | s, d, i :: rest =>
    if i.job.agent ∈ d then skipsOf step rout s d rest
    else
      match step i.job.image (rout i.job) s with
      | (.applied, s') => skipsOf step rout s' d rest
      | (.failed, s') => skipsOf step rout s' d rest
      | (.skip, s') => rout i.job :: skipsOf step rout s' (i.job.agent :: d) rest
      | (.stop _, _) => []

/-- The serve with its block reason: ended with writes owed and no stop, it is
`embedder` if the retry pass deferred an agent at a transient, else `other`. -/
def serveQ (live : Bool) (rout rout' : Job → RR) (s' : Streaks) (intents : List Intent) : ROut :=
  let r := replayP stepQ live rout rout' s' intents
  if r.block = none ∧ pendingOf (applyLog intents r.log) ≠ [] then
    let left := pendingOf (applyLog intents (replayD stepQ live rout intents).log)
    { r with
      block := some (if (skipsOf stepQ rout' s' [] left).contains (.run (.err .unavailable))
        then .embedder else .other) }
  else r

/-- **The retry pass leaves nothing owed when it gets an answer for every
write** (applied or refused), after a first pass that did not stop. Rust test
`a_deferred_agent_is_retried_once_at_the_end_of_the_pass`. -/
abbrev Spec.replayP_progress : Prop :=
  ∀ (step : Bool → RR → Streaks → Step × Streaks) (live : Bool) (rout rout' : Job → RR)
    (s' : Streaks) (rows : List Intent),
    (replayD step live rout rows).block = none →
    (∀ j s, (step j.image (rout' j) s).1 = .applied ∨ (step j.image (rout' j) s).1 = .failed) →
    pendingOf (applyLog rows (replayP step live rout rout' s' rows).log) = []

/-- **A rejected mixed batch settles the bad intent and leaves its neighbour
owed once**: after the second restart's commit neither is owed. Rust test
`a_dead_letter_does_not_replay_the_bad_intent_on_every_restart`. -/
abbrev Spec.replay_dead_letter_two_restarts : Prop :=
  ∀ (bad good : Job),
    bad.key ≠ good.key →
    let rows : List Intent := [⟨bad, none⟩, ⟨good, none⟩]
    let goodSpan : Batch := [.write good.key, .consume good.key .appliedAfterRestart]
    let first := applyLog rows (Flush.replayRecoveryLog
      [.settledRejection [.consume bad.key .failed], .committed goodSpan])
    pendingOf first = [⟨good, none⟩] ∧
      applyLog first [goodSpan] = [⟨bad, some .failed⟩, ⟨good, some .appliedAfterRestart⟩]

end Lambo.Drain

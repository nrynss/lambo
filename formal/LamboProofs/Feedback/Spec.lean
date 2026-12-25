/-
# Recall feedback: the handle table (#380)

The table of `src/feedback.rs` (`Table`), which nothing calls yet: the serve
path that issues handles and carries feedback is the next change. The proofs
are in `Feedback/Proofs.lean`.

A successful recall is issued a handle and its exposure is kept in one table
in memory: who asked (agent and session), when, and which hits were shown
(`Table::issue`). A later call may carry feedback that names the handle and,
for most effects, one shown hit. `judge` (`Table::judge`) accepts it only for
a live handle issued to the same agent id and session, inside the lifetime,
once, and with a pick only when it names exactly one hit that was shown;
everything else is a refusal that changes nothing. The table is under one
mutex, so `issue` and `judge` are one step each. Entries leave by eviction; a
restart empties the table. The accepted records (`State.log`) stand for the
`feedback` lines of the event file, which a restart does not empty.

`Op` is what can happen to the table: `issue`, `judge`, `evict`, `restart`.
`issue` carries one handle that was drawn. A draw that is live changes nothing
here, and the Rust draws again: one `Table::issue` is up to eight `issue`
steps, of which only the last can store. When all eight are live the recall
goes without a handle, and nothing changed. `evict` takes any one handle out;
the Rust evicts only the oldest, at the cap, just before the `issue` that
stores, whoever's recall that is. `restart` is a new process, or another one
taking the lease: each starts from an empty table.

Results: every accepted record comes from an `issue` of that handle for the
same agent id and session, with no restart and no eviction of it in between,
judged inside the lifetime; feedback without a pick records no hit, and with
one it records the only hit shown at that recall that the pick names
(`accepted_names_one_shown`); if no handle is drawn again once it has left the
table, there is at most one accepted record per handle, whatever ran in
between (`one_accepted_per_handle`); anything but an acceptance leaves the
table and the log as they were, so a corrected feedback can still be accepted
(`refusal_keeps_state`).

Boundary: an agent id is what the caller says, unchecked, and conversations of
one model often share one; for them only the random handle keeps one's
feedback off another's recall. A call with no agent id that is a string owns
no handle: here it is an agent number that no `issue` carries. A handle is 40
random bits, so "not drawn again" is very likely, not certain; the last
example is what a repeat does. Agents, sessions, hits, picks and effects are
numbers; a hit stands for one entry of the shown list, and whether a pick
names a hit is the parameter `m`. The results hold for every `m`, so for the
Rust's: a pick names a hit by the hit's own id or by the id of a copy merged
into it (`Shown.also`), each in full or by its first 8 hex characters. The
answer of an entry is the pick as parsed, so the same hit named once by its
short id and once by its full id is not a duplicate. Not modelled: parsing and
the shape rule between effect and pick (`malformed`, which returns before the
table is read), the event lines, `intent` and the work tag, the cap's size,
the replay. That feedback changes nothing in the graph holds by construction
in the Rust: `src/feedback.rs` has no access to one.
-/

namespace Lambo.Feedback

/-! ## The table -/

/-- One live handle: the exposure of a recall, and its answer once feedback
was accepted (the pick as sent, and the effect). -/
structure Entry where
  handle : Nat
  agent : Nat
  session : Nat
  issued : Nat
  shown : List Nat
  answer : Option (Option Nat × Nat) := none
  deriving DecidableEq, Repr

/-- A parsed `feedback` object. -/
structure Fb where
  handle : Nat
  pick : Option Nat
  effect : Nat
  deriving DecidableEq, Repr

/-- An accepted feedback, as the `feedback` event line records it: the hit is
the shown hit the pick named. -/
structure Record where
  handle : Nat
  agent : Nat
  session : Nat
  hit : Option Nat
  effect : Nat
  deriving DecidableEq, Repr

/-- The table (oldest entry first) and the accepted records. -/
structure State where
  live : List Entry := []
  log : List Record := []
  deriving DecidableEq, Repr

/-- The answer to a well-formed feedback. A handle that is unknown and one
that is another agent's or session's get the same answer. -/
inductive Verdict where
  | accepted | duplicate | unknownRecall | alreadyAnswered | expired | notShown | ambiguousPick
  deriving DecidableEq, Repr

inductive Op where
  /-- A successful recall by `agent` in `session` at `now` drew `handle`. -/
  | issue (handle agent session now : Nat) (shown : List Nat)
  /-- A call by `agent` in `session` at `now` carried `fb`. -/
  | judge (fb : Fb) (agent session now : Nat)
  /-- The entry of `handle` is dropped. -/
  | evict (handle : Nat)
  /-- The process restarts, or another one takes the lease. -/
  | restart
  deriving DecidableEq, Repr

/-- `issue`: a drawn handle that is live is drawn again, so nothing is
stored for it; otherwise the exposure is stored, unanswered. -/
def issue (st : State) (h agent session now : Nat) (shown : List Nat) : State :=
  if st.live.any (fun e => e.handle == h) then st
  else { st with live := st.live ++ [⟨h, agent, session, now, shown, none⟩] }

/-- What an acceptance does: the handle is answered, and one record is
appended. -/
def accept (st : State) (e : Entry) (fb : Fb) (hit : Option Nat) : State :=
  { live := st.live.map fun x =>
      if x.handle = fb.handle then { x with answer := some (fb.pick, fb.effect) } else x
    log := st.log ++ [⟨e.handle, e.agent, e.session, hit, fb.effect⟩] }

/-- `judge`, the checks in order: a live handle issued to the same agent id
and session, not yet answered, inside the lifetime `life`, and a pick that
names exactly one shown hit. `m pick hit` says whether the pick names the
hit. -/
def judge (m : Nat → Nat → Bool) (life : Nat) (st : State) (fb : Fb) (agent session now : Nat) :
    Verdict × State :=
  match st.live.find? (fun e => e.handle == fb.handle) with
  | none => (.unknownRecall, st)
  | some e =>
    if e.agent ≠ agent ∨ e.session ≠ session then (.unknownRecall, st)
    else
      match e.answer with
      | some a => (if a = (fb.pick, fb.effect) then .duplicate else .alreadyAnswered, st)
      | none =>
        if life ≤ now - e.issued then (.expired, st)
        else
          match fb.pick with
          | none => (.accepted, accept st e fb none)
          | some p =>
            match e.shown.filter (m p) with
            | [] => (.notShown, st)
            | [i] => (.accepted, accept st e fb (some i))
            | _ => (.ambiguousPick, st)

def step (m : Nat → Nat → Bool) (life : Nat) (st : State) : Op → State
  | .issue h a s t shown => issue st h a s t shown
  | .judge fb a s t => (judge m life st fb a s t).2
  | .evict h => { st with live := st.live.filter fun e => e.handle != h }
  | .restart => { st with live := [] }

/-- The table and the log after `ops`, from an empty table. -/
def run (m : Nat → Nat → Bool) (life : Nat) (ops : List Op) : State :=
  ops.foldl (step m life) {}

/-! ## Drawn handles -/

/-- The handles drawn in `ops`, in order. -/
def draws (ops : List Op) : List Nat :=
  ops.filterMap fun
    | .issue h _ _ _ _ => some h
    | _ => none

/-- No handle is drawn again once it has left the table: a handle drawn
before is live when it is drawn. -/
def NotRedrawn (m : Nat → Nat → Bool) (life : Nat) (ops : List Op) : Prop :=
  ∀ pre h a s t shown post, ops = pre ++ Op.issue h a s t shown :: post → h ∈ draws pre →
    (run m life pre).live.any (fun e => e.handle == h) = true

/-! ## Results -/

/-- The recorded hit is what the pick says: none without a pick, and with one
the only shown hit that the pick names. -/
def Named (m : Nat → Nat → Bool) (shown : List Nat) : Option Nat → Option Nat → Prop
  | none, hit => hit = none
  | some p, hit => ∃ i, hit = some i ∧ shown.filter (m p) = [i]

/-- **A refusal does not use the handle up.** Any answer but `accepted`, a
duplicate included, leaves the table and the log as they were, so a corrected
feedback for the same handle can still be accepted. -/
abbrev Spec.refusal_keeps_state : Prop :=
  ∀ (m : Nat → Nat → Bool) (life : Nat) (st : State) (fb : Fb) (agent session now : Nat),
    (judge m life st fb agent session now).1 ≠ .accepted →
    (judge m life st fb agent session now).2 = st

/-- **Feedback is accepted only for a live handle issued to the same agent id
and session, and its hit is the one shown hit it names.** For every accepted
record, the operations split at the `issue` of its handle for that agent id
and session and at the `judge` that accepted it: no restart and no eviction of
the handle between the two, less than the lifetime between their times, and
the record has no hit when the feedback had no pick, and otherwise the only
hit shown at that recall that the pick names. -/
abbrev Spec.accepted_names_one_shown : Prop :=
  ∀ (m : Nat → Nat → Bool) (life : Nat) (ops : List Op) (r : Record),
    r ∈ (run m life ops).log →
    ∃ pre mid post t shown fb now,
      ops = pre ++ Op.issue r.handle r.agent r.session t shown ::
        (mid ++ Op.judge fb r.agent r.session now :: post) ∧
      fb.handle = r.handle ∧ fb.effect = r.effect ∧ now - t < life ∧
      (∀ op ∈ mid, op ≠ .restart ∧ op ≠ .evict r.handle) ∧
      Named m shown fb.pick r.hit

/-- **At most one accepted feedback per handle.** If no handle is drawn again
once it has left the table, no two accepted records name the same handle,
whatever ran in between: retries, other agents' calls, a live handle drawn
again, evictions, restarts. -/
abbrev Spec.one_accepted_per_handle : Prop :=
  ∀ (m : Nat → Nat → Bool) (life : Nat) (ops : List Op),
    NotRedrawn m life ops →
    ((run m life ops).log.map (·.handle)).Nodup

/-! ## Cases

A pick names a hit by its full id or by the id's last digit, which stands for
the 8 hex characters; the lifetime is 100. Agent `1` in session `1` recalls
at time `0` and is shown hits `11`, `21` and `12`. -/

/-- A pick names a hit: the full id, or its short form. -/
def exM (p i : Nat) : Bool := i == p || i % 10 == p

def exIssue : Op := .issue 7 1 1 0 [11, 21, 12]

/-- The answers, in the order of the checks: a handle never issued; another
agent's, and another session's, answered as unknown; a hit not shown; a short
pick two shown hits share; too late; and then the corrected feedback, which
the refusals did not use up. After it, the same again is a duplicate and
anything else is refused. -/
example :
    let st := run exM 100 [exIssue]
    (judge exM 100 st ⟨8, some 12, 0⟩ 1 1 5).1 = .unknownRecall ∧
    (judge exM 100 st ⟨7, some 12, 0⟩ 2 1 5).1 = .unknownRecall ∧
    (judge exM 100 st ⟨7, some 12, 0⟩ 1 2 5).1 = .unknownRecall ∧
    (judge exM 100 st ⟨7, some 13, 0⟩ 1 1 5).1 = .notShown ∧
    (judge exM 100 st ⟨7, some 1, 0⟩ 1 1 5).1 = .ambiguousPick ∧
    (judge exM 100 st ⟨7, some 12, 0⟩ 1 1 100).1 = .expired ∧
    (judge exM 100 st ⟨7, some 21, 0⟩ 1 1 5).1 = .accepted ∧
    (let st' := (judge exM 100 st ⟨7, some 21, 0⟩ 1 1 5).2
     st'.log = [⟨7, 1, 1, some 21, 0⟩] ∧
     (judge exM 100 st' ⟨7, some 21, 0⟩ 1 1 6).1 = .duplicate ∧
     (judge exM 100 st' ⟨7, some 12, 0⟩ 1 1 6).1 = .alreadyAnswered) := by decide

/-- After a restart every handle is unknown. -/
example : (judge exM 100 (run exM 100 [exIssue, .restart]) ⟨7, some 12, 0⟩ 1 1 5).1 =
    .unknownRecall := by decide

/-- `one_accepted_per_handle` needs its hypothesis. Handle `7` is answered and
evicted, then drawn again for a later recall of the same agent; a retry of the
old message is accepted on the wrong recall, and the log has two records for
one handle. So a handle is random bits and not a counter that starts again. -/
example :
    let old : Op := .judge ⟨7, some 12, 0⟩ 1 1 5
    (run exM 100 [exIssue, old, .evict 7, .issue 7 1 1 50 [12, 30], old]).log =
      [⟨7, 1, 1, some 12, 0⟩, ⟨7, 1, 1, some 12, 0⟩] := by decide

end Lambo.Feedback

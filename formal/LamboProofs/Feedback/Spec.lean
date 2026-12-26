/-
# Recall feedback: the handle table (#380)

The table of `src/feedback.rs` (`Table`). `lambo serve --feedback` keeps one:
`src/mcp/server/feedback.rs` issues a handle at each successful recall and
judges the feedback a later call carries. That wire is not modelled here. The
proofs are in `Feedback/Proofs.lean`, concrete cases in
`Feedback/Examples.lean`.

A successful recall is issued a handle and its exposure is kept in one table
in memory: who asked (agent and session), when, and which ids were shown
(`Table::issue`). A later call may carry feedback that names the handle and,
for most effects, one shown id. `judge` (`Table::judge`) accepts it only for a
live handle issued to the same agent id and session, inside the lifetime,
once, and with a pick only when it names exactly one id that was shown;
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
judged inside the lifetime; feedback without a pick records no id, and with
one it records the only id shown at that recall that the pick names
(`accepted_names_one_shown`); the answer is `accepted` exactly when a record
of that feedback is added (`accepted_iff_recorded`); if no handle is drawn
again once it has left the table, there is at most one accepted record per
handle, whatever ran in between (`one_accepted_per_handle`); anything but an
acceptance leaves the table and the log as they were, so a corrected feedback
can still be accepted (`refusal_keeps_state`).

Boundary: an agent id is what the caller says, unchecked, and conversations of
one model often share one; for them only the random handle keeps one's
feedback off another's recall. A call with no agent id that is a string owns
no handle: here it is an agent number that no `issue` carries. A handle is 40
random bits, so "not drawn again" is very likely, not certain; the last case
in `Feedback/Examples.lean` is what a repeat does. Agents, sessions, ids,
picks and effects are numbers. A number in the shown list, and the `hit` of a
record, stands for one id under one hit: the hit's own, or one printed beside
it as `also <id>`, once per hit (`Shown::ids`). Whether a pick names it is the
parameter `m`. The results hold for every `m`, so for the Rust's, which
compares the full id or its first 8 hex characters. The answer of an entry is
the pick as parsed, so the same id named once by its short form and once in
full is not a duplicate. Not modelled: parsing and the shape rule between
effect and pick (`malformed`, which returns before the table is read), the
event lines, `intent` and the work tag, the cap's size, the replay. That
feedback changes nothing in the graph holds by construction in the Rust:
`src/feedback.rs` has no access to one.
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

/-- An accepted feedback, as the `feedback` event line records it: `hit` is
the shown id that the pick named. -/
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
names exactly one shown id. `m pick id` says whether the pick names the
id. -/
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

/-- The recorded id is what the pick says: none without a pick, and with one
the only shown id that the pick names. -/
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
and session, and it records the one shown id it names.** For every accepted
record, the operations split at the `issue` of its handle for that agent id
and session and at the `judge` that accepted it: no restart and no eviction of
the handle between the two, less than the lifetime between their times, and
the record has no id when the feedback had no pick, and otherwise the only id
shown at that recall that the pick names. -/
abbrev Spec.accepted_names_one_shown : Prop :=
  ∀ (m : Nat → Nat → Bool) (life : Nat) (ops : List Op) (r : Record),
    r ∈ (run m life ops).log →
    ∃ pre mid post t shown fb now,
      ops = pre ++ Op.issue r.handle r.agent r.session t shown ::
        (mid ++ Op.judge fb r.agent r.session now :: post) ∧
      fb.handle = r.handle ∧ fb.effect = r.effect ∧ now - t < life ∧
      (∀ op ∈ mid, op ≠ .restart ∧ op ≠ .evict r.handle) ∧
      Named m shown fb.pick r.hit

/-- **The answer is `accepted` exactly when the feedback is recorded.** When it
is, the log gains one record, with the handle and the effect of the feedback
and the agent id and session of the caller; at any other answer it does not. -/
abbrev Spec.accepted_iff_recorded : Prop :=
  ∀ (m : Nat → Nat → Bool) (life : Nat) (st : State) (fb : Fb) (agent session now : Nat),
    (judge m life st fb agent session now).1 = .accepted ↔
      ∃ hit, (judge m life st fb agent session now).2.log =
        st.log ++ [⟨fb.handle, agent, session, hit, fb.effect⟩]

/-- **At most one accepted feedback per handle.** If no handle is drawn again
once it has left the table, no two accepted records name the same handle,
whatever ran in between: retries, other agents' calls, a live handle drawn
again, evictions, restarts. -/
abbrev Spec.one_accepted_per_handle : Prop :=
  ∀ (m : Nat → Nat → Bool) (life : Nat) (ops : List Op),
    NotRedrawn m life ops →
    ((run m life ops).log.map (·.handle)).Nodup

end Lambo.Feedback

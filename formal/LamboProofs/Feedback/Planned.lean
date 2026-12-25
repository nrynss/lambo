/-
# Recall feedback: the handle table (#380), the planned rule

Not in the Rust yet: there is no `src/feedback.rs`. This file states the rule
its table is to follow, so that the Rust can be written against it.

A successful recall is issued a handle and its exposure is kept in one table
in memory: who asked (agent and session), when, and which hits were shown. A
later call may carry feedback that names the handle and, for most effects, one
shown hit. `judge` accepts it only for a live handle issued to the same agent
id and session, inside the lifetime, once, and only for a hit that was shown;
everything else is a refusal that changes nothing. The table is under one
mutex, so `issue` and `judge` are one step each. Entries leave by eviction; a
restart empties the table. The accepted records (`State.log`) stand for the
event file, which a restart does not empty.

`Op` is what can happen to the table: `issue`, `judge`, `evict`, `restart`.
`issue` carries the handle that was drawn; a draw that is live is drawn again,
so it changes nothing here. `evict` takes any one handle out, which covers
"the oldest out first" at the cap.

Results: every accepted record comes from an `issue` of that handle for the
same agent id and session, with no restart and no eviction of it in between,
judged inside the lifetime, and its hit, if any, was shown at that recall and
is the one the pick names (`accepted_was_shown`); if no handle is drawn again
once it has left the table, there is at most one accepted record per handle,
whatever ran in between (`one_accepted_per_handle`); anything but an
acceptance leaves the table and the log as they were, so a corrected feedback
can still be accepted (`refusal_keeps_state`).

Boundary: an agent id is what the caller says, unchecked, and conversations
of one model often share one; for them only the random handle keeps one's
feedback off another's recall. A handle is 40 random bits, so "not drawn
again" is very likely, not certain; the last example is what a repeat does.
Agents, sessions, hits, picks and effects are numbers; whether a pick names a
hit is the parameter `m` (the full id, or its first 8 hex characters). Not
modelled: parsing and the shape rule between effect and pick (`malformed`),
the event lines, `intent` and the work tag, the cap's size, the replay. That
feedback changes nothing in the graph holds by construction in the Rust and is
a test there.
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

/-! ## One judgement -/

/-- A judgement leaves the state as it was, or accepted: then it found an
unanswered entry of the caller's agent id and session for that handle, inside
the lifetime, and the hit, if any, is a shown hit the pick names. -/
theorem judge_spec (m : Nat → Nat → Bool) (life : Nat) (st : State) (fb : Fb)
    (agent session now : Nat) :
    (judge m life st fb agent session now).2 = st ∨
      ∃ e hit, e ∈ st.live ∧ e.handle = fb.handle ∧ e.agent = agent ∧ e.session = session ∧
        e.answer = none ∧ now - e.issued < life ∧
        (∀ i, hit = some i → i ∈ e.shown ∧ ∃ p, fb.pick = some p ∧ m p i = true) ∧
        (judge m life st fb agent session now).2 = accept st e fb hit := by
  unfold judge
  split
  · exact Or.inl rfl
  · rename_i e hfind
    have hmem := List.mem_of_find?_eq_some hfind
    have hh : e.handle = fb.handle := by simpa using List.find?_some hfind
    split
    · exact Or.inl rfl
    · rename_i hown
      have ha : e.agent = agent := Decidable.byContradiction fun h => hown (Or.inl h)
      have hs : e.session = session := Decidable.byContradiction fun h => hown (Or.inr h)
      split
      · exact Or.inl rfl
      · rename_i hans
        split
        · exact Or.inl rfl
        · rename_i hlife
          split
          · exact Or.inr ⟨e, none, hmem, hh, ha, hs, hans, by omega, by simp, rfl⟩
          · rename_i p hp
            split
            · exact Or.inl rfl
            · rename_i i hi
              have hin : i ∈ e.shown.filter (m p) := by rw [hi]; exact List.mem_singleton.2 rfl
              refine Or.inr ⟨e, some i, hmem, hh, ha, hs, hans, by omega, ?_, rfl⟩
              intro j hj
              cases hj
              exact ⟨(List.mem_filter.1 hin).1, p, hp, (List.mem_filter.1 hin).2⟩
            · exact Or.inl rfl

/-- **A refusal does not use the handle up.** Any answer but `accepted`, a
duplicate included, leaves the table and the log as they were, so a corrected
feedback for the same handle can still be accepted. -/
theorem refusal_keeps_state (m : Nat → Nat → Bool) (life : Nat) (st : State) (fb : Fb)
    (agent session now : Nat) (h : (judge m life st fb agent session now).1 ≠ .accepted) :
    (judge m life st fb agent session now).2 = st := by
  generalize hj : judge m life st fb agent session now = out at h ⊢
  unfold judge at hj
  repeat' split at hj
  all_goals
    subst hj
    first | rfl | exact absurd rfl h

/-! ## An accepted feedback was shown -/

/-- The entry was issued in `ops` and has been live since: no restart and no
eviction of its handle after it. -/
def Issued (ops : List Op) (e : Entry) : Prop :=
  ∃ pre mid, ops = pre ++ Op.issue e.handle e.agent e.session e.issued e.shown :: mid ∧
    ∀ op ∈ mid, op ≠ .restart ∧ op ≠ .evict e.handle

/-- What `accepted_was_shown` says of one record. -/
def Shown (m : Nat → Nat → Bool) (life : Nat) (ops : List Op) (r : Record) : Prop :=
  ∃ pre mid post t shown fb now,
    ops = pre ++ Op.issue r.handle r.agent r.session t shown ::
      (mid ++ Op.judge fb r.agent r.session now :: post) ∧
    fb.handle = r.handle ∧ fb.effect = r.effect ∧ now - t < life ∧
    (∀ op ∈ mid, op ≠ .restart ∧ op ≠ .evict r.handle) ∧
    ∀ i, r.hit = some i → i ∈ shown ∧ ∃ p, fb.pick = some p ∧ m p i = true

theorem Issued.snoc {ops : List Op} {e : Entry} (h : Issued ops e) (op : Op)
    (hop : op ≠ .restart ∧ op ≠ .evict e.handle) : Issued (ops ++ [op]) e := by
  obtain ⟨pre, mid, rfl, hmid⟩ := h
  refine ⟨pre, mid ++ [op], by simp, ?_⟩
  intro o ho
  rcases List.mem_append.1 ho with ho | ho
  · exact hmid o ho
  · rw [List.mem_singleton.1 ho]; exact hop

theorem Shown.snoc {m : Nat → Nat → Bool} {life : Nat} {ops : List Op} {r : Record}
    (h : Shown m life ops r) (op : Op) : Shown m life (ops ++ [op]) r := by
  obtain ⟨pre, mid, post, t, shown, fb, now, rfl, h1, h2, h3, h4, h5⟩ := h
  exact ⟨pre, mid, post ++ [op], t, shown, fb, now, by simp, h1, h2, h3, h4, h5⟩

/-- One step keeps: every live entry was issued and has been live since, and
every record is as `accepted_was_shown` says. -/
theorem step_shown (m : Nat → Nat → Bool) (life : Nat) (done : List Op) (st : State) (op : Op)
    (hl : ∀ e ∈ st.live, Issued done e) (hr : ∀ r ∈ st.log, Shown m life done r) :
    (∀ e ∈ (step m life st op).live, Issued (done ++ [op]) e) ∧
      ∀ r ∈ (step m life st op).log, Shown m life (done ++ [op]) r := by
  cases op with
  | issue h a s t shown =>
    simp only [step, issue]
    split
    · exact ⟨fun e he => (hl e he).snoc _ ⟨by simp, by simp⟩, fun r hx => (hr r hx).snoc _⟩
    · refine ⟨fun e he => ?_, fun r hx => (hr r hx).snoc _⟩
      rcases List.mem_append.1 he with he | he
      · exact (hl e he).snoc _ ⟨by simp, by simp⟩
      · rw [List.mem_singleton.1 he]
        exact ⟨done, [], rfl, by simp⟩
  | judge fb a s t =>
    simp only [step]
    rcases judge_spec m life st fb a s t with
      hsame | ⟨e, hit, hmem, hh, ha, hs, -, hlife, hhit, hacc⟩
    · rw [hsame]
      exact ⟨fun e he => (hl e he).snoc _ ⟨by simp, by simp⟩, fun r hx => (hr r hx).snoc _⟩
    · rw [hacc]
      refine ⟨fun e' he' => ?_, fun r hx => ?_⟩
      · obtain ⟨x, hx, rfl⟩ := List.mem_map.1 he'
        have hix : Issued (done ++ [Op.judge fb a s t]) x := (hl x hx).snoc _ ⟨by simp, by simp⟩
        split
        · exact hix
        · exact hix
      · rcases List.mem_append.1 hx with hx | hx
        · exact (hr r hx).snoc _
        · rw [List.mem_singleton.1 hx]
          obtain ⟨pre, mid, rfl, hmid⟩ := hl e hmem
          exact ⟨pre, mid, [], e.issued, e.shown, fb, t, by simp [ha, hs], hh.symm, rfl, hlife,
            hmid, hhit⟩
  | evict h =>
    simp only [step]
    refine ⟨fun e he => ?_, fun r hx => (hr r hx).snoc _⟩
    obtain ⟨he1, he2⟩ := List.mem_filter.1 he
    refine (hl e he1).snoc _ ⟨by simp, ?_⟩
    intro heq
    injection heq with heq
    simp [heq] at he2
  | restart =>
    simp only [step]
    exact ⟨fun e he => by simp at he, fun r hx => (hr r hx).snoc _⟩

theorem run_shown (m : Nat → Nat → Bool) (life : Nat) :
    ∀ (ops done : List Op) (st : State), (∀ e ∈ st.live, Issued done e) →
      (∀ r ∈ st.log, Shown m life done r) →
      ∀ r ∈ (ops.foldl (step m life) st).log, Shown m life (done ++ ops) r
  | [], done, st, _, hr => by simpa using hr
  | op :: rest, done, st, hl, hr => by
    have h := step_shown m life done st op hl hr
    have := run_shown m life rest (done ++ [op]) (step m life st op) h.1 h.2
    simpa using this

/-- **Feedback is accepted only for a live handle issued to the same agent id
and session, and for a hit that recall showed.** For every accepted record,
the operations split at the `issue` of its handle for that agent id and
session and at the `judge` that accepted it: no restart and no eviction of
the handle between the two, less than the lifetime between their times, and
the hit, if any, is a shown hit of that recall that the pick names. -/
theorem accepted_was_shown (m : Nat → Nat → Bool) (life : Nat) (ops : List Op) (r : Record)
    (hr : r ∈ (run m life ops).log) :
    ∃ pre mid post t shown fb now,
      ops = pre ++ Op.issue r.handle r.agent r.session t shown ::
        (mid ++ Op.judge fb r.agent r.session now :: post) ∧
      fb.handle = r.handle ∧ fb.effect = r.effect ∧ now - t < life ∧
      (∀ op ∈ mid, op ≠ .restart ∧ op ≠ .evict r.handle) ∧
      ∀ i, r.hit = some i → i ∈ shown ∧ ∃ p, fb.pick = some p ∧ m p i = true := by
  have := run_shown m life ops [] {} (by simp) (by simp) r hr
  simpa [Shown] using this

/-! ## One accepted feedback per handle -/

/-- The handles drawn in `ops`, in order. -/
def draws (ops : List Op) : List Nat :=
  ops.filterMap fun
    | .issue h _ _ _ _ => some h
    | _ => none

/-- What a run keeps when no handle that left the table is drawn again: live
and recorded handles were drawn, a recorded handle that is live is answered, and no handle is
recorded twice. -/
structure Once (done : List Op) (st : State) : Prop where
  live : ∀ e ∈ st.live, e.handle ∈ draws done
  log : ∀ r ∈ st.log, r.handle ∈ draws done
  answered : ∀ r ∈ st.log, ∀ e ∈ st.live, e.handle = r.handle → e.answer ≠ none
  nodup : (st.log.map (·.handle)).Nodup

theorem draws_snoc_issue (done : List Op) (h a s t : Nat) (shown : List Nat) :
    draws (done ++ [Op.issue h a s t shown]) = draws done ++ [h] := by
  simp [draws, List.filterMap_append]

theorem draws_snoc_other (done : List Op) (op : Op)
    (h : ∀ h a s t shown, op ≠ .issue h a s t shown) :
    draws (done ++ [op]) = draws done := by
  cases op with
  | issue h' a s t shown => exact absurd rfl (h h' a s t shown)
  | _ => simp [draws, List.filterMap_append]

theorem step_once (m : Nat → Nat → Bool) (life : Nat) (done : List Op) (st : State) (op : Op)
    (inv : Once done st)
    (hfresh : ∀ h a s t shown, op = .issue h a s t shown → h ∈ draws done →
      st.live.any (fun e => e.handle == h) = true) :
    Once (done ++ [op]) (step m life st op) := by
  cases op with
  | issue h a s t shown =>
    have hnew := hfresh h a s t shown rfl
    simp only [step, issue]
    split
    · exact ⟨fun e he => by rw [draws_snoc_issue]; exact List.mem_append_left _ (inv.live e he),
        fun r hx => by rw [draws_snoc_issue]; exact List.mem_append_left _ (inv.log r hx),
        inv.answered, inv.nodup⟩
    · rename_i hlive
      refine ⟨fun e he => ?_, fun r hx => ?_, fun r hx e he heq => ?_, inv.nodup⟩
      · rw [draws_snoc_issue]
        rcases List.mem_append.1 he with he | he
        · exact List.mem_append_left _ (inv.live e he)
        · rw [List.mem_singleton.1 he]; simp
      · rw [draws_snoc_issue]; exact List.mem_append_left _ (inv.log r hx)
      · rcases List.mem_append.1 he with he | he
        · exact inv.answered r hx e he heq
        · rw [List.mem_singleton.1 he] at heq
          have hrh : h = r.handle := heq
          exact absurd (hnew (hrh ▸ inv.log r hx)) hlive
  | judge fb a s t =>
    have hd : draws (done ++ [Op.judge fb a s t]) = draws done :=
      draws_snoc_other done _ (by intros; simp)
    simp only [step]
    rcases judge_spec m life st fb a s t with hsame | ⟨e, hit, hmem, hh, -, -, hans, -, -, hacc⟩
    · rw [hsame]
      exact ⟨fun e he => hd ▸ inv.live e he, fun r hx => hd ▸ inv.log r hx, inv.answered,
        inv.nodup⟩
    · rw [hacc]
      have hnot : e.handle ∉ st.log.map (·.handle) := by
        intro hin
        obtain ⟨r, hx, hrh⟩ := List.mem_map.1 hin
        exact inv.answered r hx e hmem hrh.symm hans
      refine ⟨fun e' he' => ?_, fun r hx => ?_, fun r hx e' he' heq => ?_, ?_⟩
      · obtain ⟨x, hx, rfl⟩ := List.mem_map.1 he'
        rw [hd]
        split
        · exact inv.live x hx
        · exact inv.live x hx
      · rw [hd]
        rcases List.mem_append.1 hx with hx | hx
        · exact inv.log r hx
        · rw [List.mem_singleton.1 hx]; exact inv.live e hmem
      · obtain ⟨x, hxm, rfl⟩ := List.mem_map.1 he'
        by_cases hxh : x.handle = fb.handle
        · simp [hxh]
        · simp only [hxh, ↓reduceIte] at heq ⊢
          rcases List.mem_append.1 hx with hx | hx
          · exact inv.answered r hx x hxm heq
          · rw [List.mem_singleton.1 hx] at heq
            exact absurd (heq.trans hh) hxh
      · show ((st.log ++ [(⟨e.handle, e.agent, e.session, hit, fb.effect⟩ : Record)]).map
          (·.handle)).Nodup
        rw [List.map_append, List.nodup_append]
        refine ⟨inv.nodup, by simp, ?_⟩
        intro x hx y hy
        simp only [List.map_cons, List.map_nil, List.mem_singleton] at hy
        rw [hy]
        exact fun heq => hnot (heq ▸ hx)
  | evict h =>
    have hd : draws (done ++ [Op.evict h]) = draws done :=
      draws_snoc_other done _ (by intros; simp)
    simp only [step]
    exact ⟨fun e he => hd ▸ inv.live e (List.mem_filter.1 he).1, fun r hx => hd ▸ inv.log r hx,
      fun r hx e he => inv.answered r hx e (List.mem_filter.1 he).1, inv.nodup⟩
  | restart =>
    have hd : draws (done ++ [Op.restart]) = draws done :=
      draws_snoc_other done _ (by intros; simp)
    simp only [step]
    exact ⟨fun e he => by simp at he, fun r hx => hd ▸ inv.log r hx,
      fun r _ e he => by simp at he, inv.nodup⟩

/-- No handle is drawn again once it has left the table: a handle drawn
before is live when it is drawn. -/
def NotRedrawn (m : Nat → Nat → Bool) (life : Nat) (ops : List Op) : Prop :=
  ∀ pre h a s t shown post, ops = pre ++ Op.issue h a s t shown :: post → h ∈ draws pre →
    (run m life pre).live.any (fun e => e.handle == h) = true

theorem run_once (m : Nat → Nat → Bool) (life : Nat) :
    ∀ ops done : List Op, Once done (run m life done) → NotRedrawn m life (done ++ ops) →
      Once (done ++ ops) (run m life (done ++ ops))
  | [], done, inv, _ => by simpa using inv
  | op :: rest, done, inv, hn => by
    have hstep : Once (done ++ [op]) (run m life (done ++ [op])) := by
      have := step_once m life done _ op inv
        (fun h a s t shown hop => hn done h a s t shown rest (by rw [hop]))
      simpa [run, List.foldl_append] using this
    have := run_once m life rest (done ++ [op]) hstep (by simpa using hn)
    simpa using this

/-- **At most one accepted feedback per handle.** If no handle is drawn again
once it has left the table, no two accepted records name the same handle,
whatever ran in between: retries, other agents' calls, a live handle drawn
again, evictions, restarts. -/
theorem one_accepted_per_handle (m : Nat → Nat → Bool) (life : Nat) (ops : List Op)
    (h : NotRedrawn m life ops) : ((run m life ops).log.map (·.handle)).Nodup :=
  (run_once m life ops [] ⟨by simp [run], by simp [run], by simp [run],
    by simp [run, List.Nodup]⟩ (by simpa using h)).nodup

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

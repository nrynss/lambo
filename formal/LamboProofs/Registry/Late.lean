import LamboProofs.Registry.Runs

/-
# Every lease release of the registry counts as pending (#395)

`Step.lean` lets a store call land after its caller has gone on only for
`release_abandoned` (`aband`, `abandRun`), and applies every other release in
its event's own step. This file is `Step.lean`'s step relation with the three
other releases allowed to land late. Rust: `LeaseReleases::issue_release` and
its `LeaseReleaser` hook in `src/mcp/serve/registry/on_demand.rs`, installed by
`SessionRegistry::acquire`; `Memory::release_lease_once` and
`release_lease_after_abandoned_close` (`src/memory/leases.rs`) under
`close_bounded_until` and `release_lease_bounded`
(`src/mcp/serve/shutdown.rs`); the failed-load path of
`MemoryBuilder::build_attach` (`src/memory/builder.rs`); the failed erase of
`erase_attached` (`src/mcp/serve/registry/erase.rs`). The three:

* a detach's: the close's last step (step 10 of `Memory::close`,
  `release_lease_once`), whose wait is dropped at the deadline of
  `close_bounded_until`, or the bounded release after an earlier drop
  (`release_lease_bounded`), which outlives its wait. In `Step.lean` both are
  the one `relMe` of `evDetachRun`;
* a failed erase's (the `relMe` of `evEEnd` with `err`);
* a failed load's own: the attach is dropped while the builder still waits for
  it, and `release_abandoned` issues a second one.

Each is its base event with one release left in flight (`Late`, `stepL`).
`stepL true` is the Rust: every site issues its release through
`issue_release`, so it is counted in `PendingReleases` (`aband`) until the
store has answered. `stepL false` is the Rust before #395, where nothing
counted such a release (`loose`). The gate (`gated`) is the same in both.

Results. Before #395 each late release fenced the next attach (the runs
`lateDetachRun`, `lateEraseRun`, `lateLoadRun`; in the last `release_abandoned`'s
release was answered first, so the mark must be a count, not a flag), also when
the lease was lost before the release was sent (`lostEraseRun`, `lostLoadRun`).
Since: no session with a release pending has a handle in its slot, no release
is in flight uncounted, and a release that lands takes no such handle's lease,
over every interleaving (`counted_release_no_handle`,
`counted_release_spares_handles`); a detach cut in its release leaves the row
as it was and exactly one more release pending (`late_detach_release`, beside
`Step.lean`'s `detach_release` for the detach whose release is answered in its
close). The cost: an entry leaves only when the store answers, so a session
whose release never lands is never attached
(`unanswered_stays_unattachable`). The gate refuses no other session's grant
(`gate_refuses_iff`), but a waiting attach counts toward `unplaced_cap`, so
enough hung sessions use the cap up and the start of another is refused (the
last run).

Boundary: `Step.lean`'s, and: the gate is a test on the grant, so here an attach
it holds back can keep a permit and a place; in the Rust the wait comes before
the permit (`attach_outcome`, `retry`). The shutdown arms' releases stay in
their step, and so does the close of an attach that `admit_if` refuses, which
`Step.lean` proves never happens. A late detach leaves one release in flight,
as the Rust does (`lease_released`), and so does a late erase, whose close is
fenced and releases nothing. The Rust opens the mark while the slot is still
`Detaching`, `Erasing` or `Attaching`, the model in the step that gives the
slot up; and the Rust counts every release from its issue to its answer, the
ones answered in time too, which the model applies in their event's step. A
counted release always takes effect here; one the store answers with an error
leaves the row at the old token, which fences nobody. **Any answer is taken as
final**: an entry leaves `aband` in the step that applies its release, so
nothing of a release is left once it is answered. On SQLite that holds. On
PostgreSQL and CockroachDB it does not when the answer is a lost connection:
the server may still be running the `UPDATE` (up to its `statement_timeout`,
20 s) while `PendingReleases` is closed by the `Err`, and one that commits after
the next grant takes that lease. The theorems below say nothing of that case.
On `Held` a failed erase
sends no release, and the model is wider there (`Late.of`). Not modelled: the
ERROR line after `ATTACH_TIMEOUT`; what a cut close reports of its flush
(`Memory::close_result_before_release`); the process exit, which drops a release
still pending with the runtime (the lease then lapses at its TTL, `rowLapse`);
a handle built without the hook (a one-session serve), whose release is the
store call its caller drops; and a panic inside the store call, which ends the
pending mark without an answer.
-/

namespace Lambo.Registry

/-! ## The late cases -/

/-- A release that is still in flight when its caller has gone on: the close's
own or the bounded one after it (`detach`), a failed erase's (`erase`), and a
failed load's own, left behind when the attach is dropped by `ATTACH_TIMEOUT`
or the shutdown (`loadTimeout`, `late` as in `evFTimeout`), by a panic
(`loadDrop`), or in the pinned retry (`loadRetry`). -/
inductive Late where
  | detach (i : Nat)
  | erase (i : Nat)
  | loadTimeout (i : Nat) (late : Bool)
  | loadDrop (i : Nat)
  | loadRetry (late : Bool)
  deriving DecidableEq, Repr

/-- The event of `Step.lean` the case is a variant of. A failed load had been
granted the lease, so `took` is `true`; if the lease was lost since, the event's
own release leaves the other writer's row as it is. -/
def Late.ev : Late → Ev
  | .detach i => .detachRun i
  | .erase i => .eEnd i true
  | .loadTimeout i late => .fTimeout i true late
  | .loadDrop i => .fDrop i true
  | .loadRetry late => .rResult (.timeout true late)

/-- The session whose release is left in flight, `none` when the case does not
exist: no such detach, erase of an attached session or load is under way, or
the detached handle is fenced, whose close releases nothing. The row is not
looked at. A lease lost during the load still has its release sent
(`lostLoadRun`); one lost during the erase only when the store answers the
erase with an error (`lostEraseRun`). On `Held`, its answer when it reads
another writer's live row, `registry/erase.rs` sends none, so the model is
wider there: it lets a release be in flight after that answer too. -/
def Late.of (s : St) : Late → Option Nat
  | .detach i =>
    match s.slots i with
    | some (.detaching h _) => if h.fenced = true then none else some i
    | _ => none
  | .erase i =>
    match s.slots i with
    | some (.erasing (some _) _) => some i
    | _ => none
  | .loadTimeout i _ =>
    match s.slots i with
    | some (.attaching _ .acquiring) => some i
    | _ => none
  | .loadDrop i =>
    match s.slots i with
    | some (.attaching _ .acquiring) => some i
    | _ => none
  | .loadRetry _ =>
    match s.retry with
    | some (i, true) => some i
    | _ => none

/-- Whether the release the base event applies is the late one, so that the row
stays as it was. For a failed load the base event's release is
`release_abandoned`'s, and the load's own is one more. -/
def Late.keepsRow : Late → Bool
  | .detach _ => true
  | .erase _ => true
  | _ => false

/-- The registry with the releases nothing counts: `loose` has one entry for
each release in flight that is not in `PendingReleases`. -/
structure StL where
  st : St
  loose : List Nat

/-- An event of `Step.lean`, a late case, or an uncounted release landing. -/
inductive EvL where
  | base (e : Ev)
  | late (l : Late)
  | looseRun (i : Nat)
  deriving DecidableEq, Repr

/-- A release is issued for session `i`. `counts`: `issue_release`, which
opens the session's mark first. Otherwise the Rust before #395 at these sites:
the call is in flight and no mark is open. -/
def issue (counts : Bool) (s : St) (loose : List Nat) (i : Nat) : StL :=
  if counts = true then ⟨{ s with aband := i :: s.aband }, loose⟩ else ⟨s, i :: loose⟩

/-- One step. A late case is its base event with one release left in flight; a
counted release lands by `abandRun`, an uncounted one by `looseRun`. -/
def stepL (counts : Bool) (c : Cfg) (p : StL) : EvL → Option StL
  | .base e => (step c p.st e).map (fun s' => ⟨s', p.loose⟩)
  | .late l =>
    match l.of p.st, step c p.st l.ev with
    | some i, some s' =>
      some (issue counts { s' with rows := if l.keepsRow = true then p.st.rows else s'.rows }
        p.loose i)
    | _, _ => none
  | .looseRun i =>
    if i ∈ p.loose then
      some ⟨{ p.st with rows := upd p.st.rows i (relMe (p.st.rows i)) }, p.loose.erase i⟩
    else none

/-- The rule for #313, unchanged: it reads `aband` alone. What #395 widened is
which releases are entered there. -/
def gatedL (p : StL) : EvL → Bool
  | .base e => gated p.st e
  | .late l => gated p.st l.ev
  | .looseRun _ => true

/-- The states reachable under the rule, from a start with no release in
flight. -/
inductive ReachL (counts : Bool) (c : Cfg) : StL → Prop
  | init {s : St} : Init c s → s.aband = [] → ReachL counts c ⟨s, []⟩
  | step {p p' : StL} (e : EvL) :
      ReachL counts c p → gatedL p e = true → stepL counts c p e = some p' → ReachL counts c p'

/-- Run a list of events under the rule; `none` as soon as one is not enabled
or the rule holds it back. -/
def runL (counts : Bool) (c : Cfg) (p : StL) : List EvL → Option StL
  | [] => some p
  | e :: es =>
    if gatedL p e = true then
      match stepL counts c p e with
      | some p' => runL counts c p' es
      | none => none
    else none

theorem runL_reach {counts : Bool} {c : Cfg} {p : StL} (hp : ReachL counts c p) :
    ∀ {es : List EvL} {p' : StL}, runL counts c p es = some p' → ReachL counts c p'
  | [], p', h => by cases h; exact hp
  | e :: es, p', h => by
    unfold runL at h
    split at h
    · rename_i hg
      split at h
      · rename_i p1 h1
        exact runL_reach (ReachL.step e hp hg h1) h
      · cases h
    · cases h

/-! ## The rule: no release takes the lease of a handle in a slot -/

section Rule

variable {c : Cfg} {counts : Bool} {p p' : StL}

theorem stepL_late {l : Late} (h : stepL counts c p (.late l) = some p') :
    ∃ i s', l.of p.st = some i ∧ step c p.st l.ev = some s' ∧
      p' = issue counts { s' with rows := if l.keepsRow = true then p.st.rows else s'.rows }
        p.loose i := by
  simp only [stepL] at h
  split at h
  · rename_i i s' hi hs
    cases h
    exact ⟨i, s', hi, hs, rfl⟩
  · cases h

/-- `Step.lean`'s invariant holds over the extended step: no late case changes
anything it reads. -/
theorem reachL_inv (hc : WF c) (h : ReachL counts c p) : Inv c p.st := by
  induction h with
  | init hi _ => exact inv_init hc hi
  | step e _ _ hs ih =>
    cases e with
    | base e =>
      simp only [stepL] at hs
      cases h1 : step c _ e with
      | none => rw [h1] at hs; cases hs
      | some s1 => rw [h1] at hs; cases hs; exact inv_step hc ih h1
    | late l =>
      obtain ⟨i, s1, -, h1, rfl⟩ := stepL_late hs
      have hI := inv_step hc ih h1
      unfold issue
      split <;> exact inv_congr hI rfl rfl rfl rfl
    | looseRun i =>
      simp only [stepL] at hs
      split at hs
      · cases hs; exact inv_congr ih rfl rfl rfl rfl
      · cases hs

/-- A late case leaves its session's slot without a handle: the release is
issued by the step that gives the slot up. -/
theorem late_slot {s s' : St} {l : Late} {i : Nat} (hI : Inv c s) (hi : l.of s = some i)
    (h : step c s l.ev = some s') : slotHandle (s'.slots i) = none := by
  cases l with
  | detach k =>
    simp only [Late.of] at hi
    split at hi
    · rename_i hd w hk
      split at hi
      · cases hi
      · cases hi
        rcases detach_leaves hk h with ⟨-, e⟩ | ⟨-, e, -⟩ <;> rw [e] <;> rfl
    · cases hi
  | erase k =>
    simp only [Late.of] at hi
    split at hi
    · rename_i hd q hk
      cases hi
      change evEEnd c s i true = some s' at h
      unfold evEEnd at h
      simp only [hk] at h
      split at h
      · cases h; unfold afterFailed; split <;> simp [slotHandle, Slot.handle]
      · cases h; unfold markErased; split <;> simp [slotHandle, Slot.handle]
      · simp only [ite_true] at h
        cases h; unfold afterFailed; split <;> simp [slotHandle, Slot.handle]
    · cases hi
  | loadTimeout k late =>
    simp only [Late.of] at hi
    split at hi
    · rename_i cr hk
      cases hi
      obtain ⟨s1, h1, e, -⟩ := timeout_clears (took := true) (late := late) hk
      rw [show step c s (Late.loadTimeout i late).ev = evFTimeout s i true late from rfl, h1] at h
      cases h; rw [e]; rfl
    · cases hi
  | loadDrop k =>
    simp only [Late.of] at hi
    split at hi
    · rename_i cr hk
      cases hi
      obtain ⟨s1, h1, e, -⟩ := drop_clears (took := true) hk
      rw [show step c s (Late.loadDrop i).ev = evFDrop s i true from rfl, h1] at h
      cases h; rw [e]; rfl
    · cases hi
  | loadRetry late =>
    simp only [Late.of] at hi
    split at hi
    · rename_i k hr
      cases hi
      have hh := hI.retryHeld i hr
      change evRResult c s (.timeout true late) = some s' at h
      unfold evRResult at h
      simp only [hr] at h
      cases h
      show slotHandle (replaceHeld s.slots i _ i) = none
      cases e : s.slots i with
      | none => rw [e] at hh; cases hh
      | some y =>
        cases y <;> rw [e] at hh <;>
          first | (simp [replaceHeld, e, upd, slotHandle, Slot.handle]; done) | cases hh
    · cases hi

/-- Every step under the rule keeps `Spared`: `spared_step` for the base
events, and a late case enters its release as its slot is given up. -/
theorem sparedL_step (hI : Inv c p.st) (hJ : Spared p.st) {e : EvL} (hg : gatedL p e = true)
    (h : stepL true c p e = some p') : Spared p'.st := by
  cases e with
  | base e =>
    simp only [stepL] at h
    cases h1 : step c p.st e with
    | none => rw [h1] at h; cases h
    | some s1 => rw [h1] at h; cases h; exact spared_step hI hJ hg h1
  | late l =>
    obtain ⟨i, s1, hi, h1, rfl⟩ := stepL_late h
    have hS : Spared s1 := spared_step hI hJ hg h1
    have hi' := late_slot hI hi h1
    intro j hj
    simp only [issue, ite_true, List.mem_cons] at hj
    rcases hj with rfl | hj
    · exact hi'
    · exact hS j hj
  | looseRun i =>
    simp only [stepL] at h
    split at h
    · cases h; exact hJ
    · cases h

/-- **A session with any release of this process pending has no handle**
(`PendingReleases`, #395), over every interleaving, and no release is in flight uncounted: its
slot is not live, not detaching and not the erase of an attached session, the
releases of a detach, a failed erase and a failed load included. In the Rust
the mark is also open for the end of the detach or erase that issues the
release, which the model puts in one step. -/
theorem counted_release_no_handle (hc : WF c) (h : ReachL true c p) :
    Spared p.st ∧ p.loose = [] := by
  induction h with
  | init _ ha => exact ⟨fun j hj => by rw [ha] at hj; exact absurd hj List.not_mem_nil, rfl⟩
  | step e hr hg hs ih =>
    refine ⟨sparedL_step (reachL_inv hc hr) ih.1 hg hs, ?_⟩
    cases e with
    | base e =>
      simp only [stepL] at hs
      cases h1 : step c _ e with
      | none => rw [h1] at hs; cases hs
      | some s1 => rw [h1] at hs; cases hs; exact ih.2
    | late l =>
      obtain ⟨i, s1, -, -, rfl⟩ := stepL_late hs
      exact ih.2
    | looseRun i =>
      simp only [stepL, ih.2] at hs
      cases hs

/-- **A release that lands takes no handle's lease** (#395; tests
`late_release` in `src/mcp/serve/tests/registry/on_demand/`). When any release
this process issued reaches the store after its own step, the row of every
session whose slot holds a handle is as it was, and no slot changes. -/
theorem counted_release_spares_handles (hc : WF c) (h : ReachL true c p) {i j : Nat} {hd : H}
    (hl : slotHandle (p.st.slots j) = some hd) {e : EvL}
    (he : e = .base (.abandRun i) ∨ e = .looseRun i) (hs : stepL true c p e = some p') :
    p'.st.rows j = p.st.rows j ∧ p'.st.slots = p.st.slots := by
  obtain ⟨hS, hL⟩ := counted_release_no_handle hc h
  rcases he with rfl | rfl
  · simp only [stepL, step, evAbandRun] at hs
    split at hs
    · rename_i hi
      cases hs
      have hne : j ≠ i := by
        intro e
        rw [e, hS i hi] at hl
        cases hl
      exact ⟨upd_ne _ _ hne, rfl⟩
    · cases hs
  · simp only [stepL, hL] at hs
    cases hs

/-- **A detach cut in its release has issued it exactly once** (step 10 of
`Memory::close` under `close_bounded_until`, and `release_lease_bounded`;
test `a_close_cut_in_its_lease_release_does_not_take_the_next_attachs_lease`):
the handle is unfenced, the row is as it was, and exactly one more release of
the session is pending and none is in flight uncounted. With `Step.lean`'s
`detach_release`, for the detach whose release the store answers inside its
close: an unfenced detach releases in its step or leaves one release pending,
and a fenced one does neither. -/
theorem late_detach_release {i : Nat} {h : H} {w : Option Nat}
    (hd : p.st.slots i = some (.detaching h w))
    (he : stepL true c p (.late (.detach i)) = some p') :
    h.fenced = false ∧ p'.st.rows = p.st.rows ∧ p'.st.aband = i :: p.st.aband ∧
      p'.loose = p.loose := by
  obtain ⟨k, s1, hk, h1, rfl⟩ := stepL_late he
  simp only [Late.of, hd] at hk
  cases hf : h.fenced
  · have h1' : evDetachRun c p.st i = some s1 := h1
    unfold evDetachRun at h1'
    rw [hd] at h1'
    simp only at h1'
    have ha : s1.aband = p.st.aband := by
      split at h1' <;> cases h1' <;> rfl
    simp only [hf] at hk
    cases hk
    simp [issue, Late.keepsRow, ha]
  · simp [hf] at hk

end Rule

/-! ## What the rule costs -/

/-- The session an event has the store grant this process the lease of. -/
def grantOf (s : St) : Ev → Option Nat
  | .fAdmit i _ => some i
  | .fTimeout i took _ => if took = true then some i else none
  | .fDrop i took => if took = true then some i else none
  | .rResult .acquired => s.retry.map (·.1)
  | .rResult (.timeout took _) => if took = true then s.retry.map (·.1) else none
  | _ => none

/-- **The gate refuses no other session's grant**: it holds an event back
exactly when the event is a grant of a session that has a release pending. It
does not say that no other session waits: an attach held back is still in its
slot and counts toward `unplaced_cap` (the last run). -/
theorem gate_refuses_iff (s : St) (e : Ev) :
    gated s e = false ↔ ∃ i, grantOf s e = some i ∧ i ∈ s.aband := by
  cases e with
  | fAdmit i ok => simp [gated, grantOf]
  | fTimeout i took late => cases took <;> simp [gated, grantOf]
  | fDrop i took => cases took <;> simp [gated, grantOf]
  | rResult o =>
    cases o with
    | acquired => cases hr : s.retry with
      | none => simp [gated, grantOf, hr]
      | some x => simp [gated, grantOf, hr]
    | timeout took late => cases took <;> cases hr : s.retry <;> simp [gated, grantOf, hr]
    | _ => simp [gated, grantOf]
  | _ => simp [gated, grantOf]

/-- A pending entry leaves only when its store call lands: no other event of
`Step.lean` removes one, and there is no timer that gives up. -/
theorem aband_keeps {c : Cfg} {s s' : St} {e : Ev} {i : Nat} (h : step c s e = some s')
    (hne : e ≠ .abandRun i) (hi : i ∈ s.aband) : i ∈ s'.aband := by
  cases e <;> simp only [step] at h
  case tick => cases h; exact hi
  case abandRun k =>
    unfold evAbandRun at h
    split at h
    · cases h
      exact (List.mem_erase_of_ne (fun e => hne (by rw [e]))).2 hi
    · cases h
  all_goals
    simp only [evStart, evEnter, evLeave, evWrite, evFPermit, evFProbe, evFGo, evFTimeout, evFDrop,
      evFAdmit, evRRound, evRStart, evRPermit, evRResult, evSweep, evWatchPark, evWatchFire,
      evLostRun, evDetachRun, evStrayDrop, evRowLapse, evOtherTake, evBeat, evStale, evEClaim,
      evEEnd, evNegEvict, evClose, evCloseSet, endFlight, reserve, retryDone, afterFailed] at h
    repeat' split at h
    all_goals first | cases h | skip
    all_goals first | exact hi | exact List.mem_cons_of_mem _ hi

theorem stepL_keeps {counts : Bool} {c : Cfg} {p p' : StL} {e : EvL} {i : Nat}
    (h : stepL counts c p e = some p') (hne : e ≠ .base (.abandRun i)) (hi : i ∈ p.st.aband) :
    i ∈ p'.st.aband := by
  cases e with
  | base e =>
    simp only [stepL] at h
    cases h1 : step c p.st e with
    | none => rw [h1] at h; cases h
    | some s1 =>
      rw [h1] at h; cases h
      exact aband_keeps h1 (fun e' => hne (by rw [e'])) hi
  | late l =>
    obtain ⟨k, s1, -, h1, rfl⟩ := stepL_late h
    have := aband_keeps (i := i) h1 (by cases l <;> simp [Late.ev]) hi
    unfold issue
    split
    · exact List.mem_cons_of_mem _ this
    · exact this
  | looseRun k =>
    simp only [stepL] at h
    split at h
    · cases h; exact hi
    · cases h

/-- **The cost: a session whose release never lands is never attached.**
There is no timer that gives up: while the store has not answered a release
of session `i`, whatever else happens, the release stays pending and the
session's slot holds no handle; a request for it waits and gets 503. Only the
store's answer ends this (or a restart: the lease then lapses at its TTL). -/
theorem unanswered_stays_unattachable {c : Cfg} (hc : WF c) {p p' : StL}
    (h : ReachL true c p) {i : Nat} (hi : i ∈ p.st.aband) {es : List EvL}
    (hes : ∀ e ∈ es, e ≠ .base (.abandRun i)) (hr : runL true c p es = some p') :
    i ∈ p'.st.aband ∧ slotHandle (p'.st.slots i) = none := by
  have key : ∀ (es : List EvL) (p : StL), i ∈ p.st.aband →
      (∀ e ∈ es, e ≠ .base (.abandRun i)) → runL true c p es = some p' → i ∈ p'.st.aband := by
    intro es
    induction es with
    | nil => intro p hi _ hr; cases hr; exact hi
    | cons e es ih =>
      intro p hi hes hr
      unfold runL at hr
      split at hr
      · split at hr
        · rename_i p1 h1
          exact ih p1 (stepL_keeps h1 (hes e List.mem_cons_self) hi)
            (fun e' he' => hes e' (List.mem_cons_of_mem _ he')) hr
        · cases hr
      · cases hr
  have hi' := key es p hi hes hr
  exact ⟨hi', (counted_release_no_handle hc (runL_reach h hr)).1 i hi'⟩

/-! ## Runs: the Rust before #395, and since

On `Runs.lean`'s witness serve. `counts = false` is the Rust before #395. -/

/-- The serve just started, no release in flight: a start of `ReachL`, by
`s0_init`. -/
def l0 : StL := ⟨s0, []⟩

def bases (es : List Ev) : List EvL := es.map .base

/-- The second handle of session `1`, fenced by its own heartbeat after a late
release took its lease: what each run below ends in. -/
def fencedAt (p : StL) (tok : Nat) : Bool :=
  p.st.rows 1 == ⟨.me, tok⟩ && match p.st.slots 1 with
    | some (.live h) => h.fenced && !h.beating
    | _ => false

/-- An idle detach of session `1` whose close is cut in its release; the old
handle is dropped, and the session is attached again (a refresh, same token)
before the release lands. -/
def lateDetachRun : List EvL :=
  bases attach1 ++ [.base (.tick 60000), .base .sweep, .late (.detach 1), .base (.strayDrop 0)] ++
    bases attach1 ++ [.looseRun 1, .base (.beat 1)]

/-- **Before #395 a detach's late release fenced the next attach**: the gate
did not see it, the release took the new handle's lease, and the handle's
next beat re-took the row at token 2 and fenced a healthy session. -/
example : (runL false cfgEx l0 lateDetachRun).any (fencedAt · 2) = true := by decide

/-- A failed in-serve erase of the attached session `1` whose release outlives
its wait, then the same. -/
def lateEraseRun : List EvL :=
  bases attach1 ++ [.base (.eClaim 1), .late (.erase 1), .base (.strayDrop 0)] ++
    bases attach1 ++ [.looseRun 1, .base (.beat 1)]

/-- **Before #395 a failed erase's late release fenced the next attach.** -/
example : (runL false cfgEx l0 lateEraseRun).any (fencedAt · 2) = true := by decide

/-- An attach of session `1` is granted the lease, its load fails, and
`ATTACH_TIMEOUT` drops it while the builder's own release is in flight.
`release_abandoned` issues a second release, which is counted, and the store
answers that one. The next attach takes the released row at token 2; then the
builder's release lands. -/
def lateLoadRun : List EvL :=
  bases [.start 1 true, .fPermit 1, .fProbe 1 false none] ++
    [.late (.loadTimeout 1 true), .base (.abandRun 1)] ++ bases attach1 ++
    [.looseRun 1, .base (.beat 1)]

/-- **Before #395 a failed load's own release fenced the next attach, after
`release_abandoned`'s was answered.** So the mark is a count: a flag that the
first answer clears is clear here with one release in flight. -/
example : (runL false cfgEx l0 lateLoadRun).any (fencedAt · 3) = true := by decide

/-- An erase of the attached session `1` during which the lease lapses and
another writer takes it. The store answers the erase with an error, not with
`Held`, so the release is still sent; that writer's lease lapses, session `1`
is attached again, and then the release lands. -/
def lostEraseRun : List EvL :=
  bases attach1 ++ [.base (.eClaim 1), .base (.rowLapse 1), .base (.otherTake 1),
    .late (.erase 1), .base (.strayDrop 0), .base (.rowLapse 1)] ++
    bases attach1 ++ [.looseRun 1, .base (.beat 1)]

/-- The same with the lease lost while the attach was loading, and the attach
dropped with its load's release in flight. -/
def lostLoadRun : List EvL :=
  bases [.start 1 true, .fPermit 1, .fProbe 1 false none, .otherTake 1] ++
    [.late (.loadTimeout 1 false), .base (.rowLapse 1)] ++ bases attach1 ++
    [.looseRun 1, .base (.beat 1)]

/-- **Before #395 a release sent after the lease was lost fenced the next
attach too.** When it is sent the row is another writer's, and it would change
nothing; by the time it lands the row is the next handle's. -/
example : (runL false cfgEx l0 lostEraseRun).any (fencedAt · 4) = true := by decide
example : (runL false cfgEx l0 lostLoadRun).any (fencedAt · 3) = true := by decide

/-- The same schedules in the Rust since #395, each release counted and landing
by `abandRun`. -/
def counted (es : List EvL) : List EvL :=
  es.map (fun e => match e with
    | .looseRun i => .base (.abandRun i)
    | e => e)

/-- Since #395 none of the five runs exists; the second attach is not granted
the lease while a release is pending. -/
example : (runL true cfgEx l0 (counted lateDetachRun)).isNone = true := by decide
example : (runL true cfgEx l0 (counted lateEraseRun)).isNone = true := by decide
example : (runL true cfgEx l0 (counted lateLoadRun)).isNone = true := by decide
example : (runL true cfgEx l0 (counted lostEraseRun)).isNone = true := by decide
example : (runL true cfgEx l0 (counted lostLoadRun)).isNone = true := by decide

/-- After a late detach the row is still this process's, one release is
pending, and the slot is gone (`late_detach_release`). So a session whose
detach has ended cannot always be attached at once. -/
example : (runL true cfgEx l0 (bases attach1 ++ [.base (.tick 60000), .base .sweep,
    .late (.detach 1)])).any
    (fun p => p.st.rows 1 == ⟨.me, 1⟩ && p.st.aband == [1] && p.st.slots 1 == none) = true := by
  decide

/-- The attach waits for the release, then takes the row at the next token,
and its heartbeat finds its own generation. -/
example : (runL true cfgEx l0 (bases attach1 ++ [.base (.tick 60000), .base .sweep,
    .late (.detach 1), .base (.strayDrop 0)] ++
    bases [.start 1 true, .abandRun 1, .fPermit 1, .fProbe 1 false none, .fAdmit 1 true,
      .beat 1])).any
    (fun p => p.st.rows 1 == ⟨.me, 2⟩ && p.st.aband == [] && match p.st.slots 1 with
      | some (.live h) => h.token == 2 && !h.fenced
      | _ => false) = true := by decide

/-- After the failed load both releases are pending, and after the first
answer one still is. -/
example : (runL true cfgEx l0 (bases [.start 1 true, .fPermit 1, .fProbe 1 false none] ++
    [.late (.loadTimeout 1 true), .base (.abandRun 1)])).any
    (fun p => p.st.aband == [1] && p.st.rows 1 == ⟨.released, 1⟩) = true := by decide

/-- The cost: while session `1`'s release is unanswered, session `2`
attaches on the freed place and beats on its own generation, and session `1`
is not granted its lease. -/
example : (runL true cfgEx l0 (bases attach1 ++ [.base (.tick 60000), .base .sweep,
    .late (.detach 1), .base (.strayDrop 0)] ++
    bases [.start 2 true, .fPermit 2, .fProbe 2 false none, .fAdmit 2 true, .beat 2])).any
    (fun p => p.st.aband == [1] && match p.st.slots 2 with
      | some (.live h) => !h.fenced
      | _ => false) = true := by decide
example : (runL true cfgEx l0 (bases attach1 ++ [.base (.tick 60000), .base .sweep,
    .late (.detach 1), .base (.strayDrop 0)] ++
    bases [.start 1 true, .fPermit 1, .fProbe 1 false none, .fAdmit 1 true])).isNone = true := by
  decide

/-- Four sessions, one place, and so at most two unplaced attaches. -/
def cfgCap : Cfg := { cfgEx with ids := [0, 1, 2, 3], cap := unplacedCap 1 }

/-- Session `i` attached, detached when idle, its release unanswered; `k` is
the handle's number. -/
def hung (i k : Nat) : List EvL :=
  bases [.start i true, .fPermit i, .fProbe i false none, .fAdmit i true, .tick 60000, .sweep] ++
    [.late (.detach i), .base (.strayDrop k)]

/-- The other cost: two hung sessions that are asked for again wait
for their releases as unplaced attaches and fill the cap, so the start of the
healthy session `3` is refused. Without those two waiting it starts. -/
example : (runL true cfgCap l0 (hung 1 0 ++ hung 2 1 ++
      bases [.start 1 true, .start 2 true])).isSome = true ∧
    (runL true cfgCap l0 (hung 1 0 ++ hung 2 1 ++
      bases [.start 1 true, .start 2 true, .start 3 true])).isNone = true ∧
    (runL true cfgCap l0 (hung 1 0 ++ hung 2 1 ++ bases [.start 3 true])).isSome = true := by
  decide

end Lambo.Registry

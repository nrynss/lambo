import LamboProofs.Lease

/-
# The pin is swapped while the re-embed still holds the lease (#396)

A full `lambo re-embed` embeds the canaries, appends its rewrite and closes
with one step of its own between the close's final flush and its lease release
(`Memory::close_with`, run only when the close's result is `Ok`): renew the
lease, swap the pin, refresh the lease once more, the confirm. Then the lease
is released, whatever the step did. After a last flush that failed (also when
it landed and only the answer was lost), a crash or a panic it is not: it
lapses 45 s after its last renewal. Before #396 the command flushed, released
the lease (`close_writer`) and only then embedded the canaries and swapped the
pin (`canary::repin`), so a writer of another build could attach in between
and be judged against the pin that was about to be replaced.

The confirm must answer the token the re-embed attached with
(`LeaseCheck::Ours`). Otherwise: another writer holds the lease, exit 1 naming
it; the holder is the erasure tombstone, so the session was erased, exit 1
with nothing to repair; the lease is the re-embed's again at a later token, so
a writer came and went or an operator released the lease by hand, exit 1 with
no holder to name; the store did not answer, a warning that leaves the exit
status to the pin step, unless the renewal before the swap had already found
the lease lost, which is then one of the cases before, told as what the store
last answered. A lease the renewal finds lost does not stop the swap: `swap`
below asks only that a flush landed, and so does the Rust. When the canaries
could not be embedded there is no swap, and the step still asks about the
lease.

The model: one session's lease row (`Lease.Row`, with `Lease.acquire` and
`Lease.release`), the pin cell of its contract, which every session under the
contract shares, the build of the session's durable vectors, and the writers
the session admitted. A writer acquires the lease and reads the pin afterwards
(`acq`, then `judge`, as the builder does). All steps interleave in any order,
and each store call names its own clock reading, so a lease may lapse at any
point. How a swap is judged and retried is `Reembed.lean`'s `PinRow`; here it
is one write.

Results: `pinned_before_admitted`, `stale_flush_no_pin`, on top of
`Lease.refresh_same_token_unbroken`. In the Rust, "the swap landed" is
`Repin::Replaced` and "the confirm answered the token" is `LeaseCheck::Ours`;
the command reports the two separately, so a confirmed lease beside a pin that
was not replaced says nothing here. The examples are the outcomes of the
confirm, the orders not taken and the window that stays: whatever keeps the
swap from landing after the flush (a crash, a close that failed although its
flush landed, a swap refused or failed, canaries that cannot be embedded)
leaves the old pin over the new vectors, and the lease is then released or
lapses.

Boundary: only writers of this session, which acquire this lease; a writer of
another session under the contract can read the cell at any time
(`judgeElsewhere`). A writer that acquired before the re-embed's attach and
reads the pin after it is left out: the re-embed's acquire took its lease, so
its token is refused. Under `canary = "warn"` a writer that does not reproduce
the pin is admitted, with a warning unless a check against that pin passed in
the last 10 minutes; `Adm.passes` is `verify`'s verdict on a writer it could
compare. `verify` also admits one whose canaries could not be
embedded and one that attaches with `--allow-embedding-mismatch`. The
heartbeat's refresh is a `renew`, at any point. `durable` is "some flush of
the re-embed landed"; that it was the last one is the Rust's to supply, and it
does: the step runs only in a close whose result is `Ok`. Not modelled: the
refusals of `repin_guard`, `--missing-only` and `canary = "off"` (no pin
step), and that the store calls of the step have no time limit. A step that
waits does not keep the lease: no `renew` comes from it, so the lease lapses
and another writer may acquire, which the interleavings cover.
-/

namespace Lambo.Contract.PinLease

open Lambo.Lease (Row acquire release Step Steps)

/-- The reserved holder `"lambo:released"`. -/
def released : Nat := 0

/-- The re-embed's holder. Every other number but `released` is another writer. -/
def reembed : Nat := 1

/-- A writer the session admitted: who, its build, the pin cell it was judged
against, whether the re-embed's swap had landed when it read the cell, and the
row its acquire left. -/
structure Adm where
  who : Nat
  build : Nat
  cell : Nat
  afterSwap : Bool
  row : Row Nat

/-- `canary = "verify"`: the writer's build reproduces the pin. -/
def Adm.passes (a : Adm) : Bool := a.cell == a.build

/-- `row`: the session's lease. `cell`: the build whose canaries are pinned.
`vecs`: the build of the session's durable vectors. `durable`: a flush of the
re-embed landed. `swapped`: its pin swap landed. `confirmed`: a refresh after
the swap answered its own token. `waiting`: writers that hold a grant and have
not read the pin yet. `elsewhere`: reads of the cell by writers of other
sessions, each with whether the swap had landed. -/
structure St where
  row : Row Nat
  cell : Nat
  vecs : Nat
  durable : Bool
  swapped : Bool
  confirmed : Bool
  waiting : List (Nat × Row Nat)
  admitted : List Adm
  elsewhere : List (Nat × Bool)

/-- The re-embed: the token its attach was given, its build, and whether it
swaps the pin only after its flush landed (the rule; `false` is the order not
taken, for an example). -/
structure Cfg where
  token : Nat
  build : Nat
  pinLast : Bool

/-- Another writer's acquire, its canary gate and its release; another
session's write of the cell and a read of it by another session's writer; and
the re-embed's final flush, lease renewal, pin swap, confirm and release. -/
inductive Ev where
  | acq (w : Nat) (now ttl : Int)
  | judge (w build : Nat)
  | rel (w : Nat) (now : Int)
  | otherPin (v : Nat)
  | judgeElsewhere
  | flush
  | renew (now ttl : Int)
  | swap
  | confirm (now ttl : Int)
  | release (now : Int)

/-- One step. The flush is fenced by the re-embed's token
(`lease_permits_write`); the swap is not fenced at all (`store_meta` takes no
token); the confirm counts only after the swap. -/
def step (c : Cfg) (s : St) : Ev → St
  | .acq w now ttl =>
    if w = released ∨ w = reembed then s
    else
      { s with
        row := acquire w now ttl s.row,
        waiting := if (acquire w now ttl s.row).holder = w then
          (w, acquire w now ttl s.row) :: s.waiting else s.waiting }
  | .judge w build =>
    match s.waiting.find? (fun p => p.1 == w) with
    | some p =>
      { s with waiting := s.waiting.filter (fun q => q.1 != w),
               admitted := ⟨w, build, s.cell, s.swapped, p.2⟩ :: s.admitted }
    | none => s
  | .rel w now => if w = reembed then s else { s with row := release released w now s.row }
  | .otherPin v => { s with cell := v }
  | .judgeElsewhere => { s with elsewhere := (s.cell, s.swapped) :: s.elsewhere }
  | .flush => if s.row.token ≤ c.token then { s with vecs := c.build, durable := true } else s
  | .renew now ttl => { s with row := acquire reembed now ttl s.row }
  | .swap =>
    if c.pinLast = true ∧ s.durable = false then s
    else { s with cell := c.build, swapped := true }
  | .confirm now ttl =>
    { s with
      row := acquire reembed now ttl s.row,
      confirmed := s.confirmed || (s.swapped &&
        decide ((acquire reembed now ttl s.row).holder = reembed ∧
          (acquire reembed now ttl s.row).token = c.token)) }
  | .release now => { s with row := release released reembed now s.row }

/-- Any interleaving. -/
def run (c : Cfg) (s : St) (evs : List Ev) : St := evs.foldl (step c) s

/-- The session just after the re-embed's attach: it holds the lease at its
token, and no other writer has acquired since. -/
structure Start (c : Cfg) (s : St) : Prop where
  holder : s.row.holder = reembed
  token : s.row.token = c.token
  swapped : s.swapped = false
  confirmed : s.confirmed = false
  waiting : s.waiting = []
  admitted : s.admitted = []

/-! ## The proofs -/

/-- What the run keeps: the row's history since the attach, through the row
each later writer's acquire left; and once confirmed, every admitted writer
read the cell after the swap. -/
structure Kept (s0 s : St) : Prop where
  steps : Steps released s0.row s.row
  wait : ∀ p ∈ s.waiting, p.2.holder ≠ reembed ∧ Steps released s0.row p.2 ∧
    Steps released p.2 s.row
  adm : ∀ a ∈ s.admitted, a.afterSwap = false →
    a.row.holder ≠ reembed ∧ Steps released s0.row a.row ∧ Steps released a.row s.row
  conf : s.confirmed = true → s.swapped = true ∧ ∀ a ∈ s.admitted, a.afterSwap = true

/-- A step that only moves the row, by one lease operation or not at all. -/
theorem kept_row {s0 s s' : St} (h : Kept s0 s)
    (hr : s'.row = s.row ∨ Step released s.row s'.row) (hw : s'.waiting = s.waiting)
    (ha : s'.admitted = s.admitted) (hs : s'.swapped = s.swapped)
    (hc : s'.confirmed = s.confirmed) : Kept s0 s' := by
  have ext : ∀ {x : Row Nat}, Steps released x s.row → Steps released x s'.row := by
    intro x hx
    rcases hr with e | e
    · rw [e]; exact hx
    · exact Steps.tail hx e
  refine ⟨ext h.steps, ?_, ?_, ?_⟩
  · intro p hp
    rw [hw] at hp
    obtain ⟨a, b, d⟩ := h.wait p hp
    exact ⟨a, b, ext d⟩
  · intro a ha' hf
    rw [ha] at ha'
    obtain ⟨x, y, z⟩ := h.adm a ha' hf
    exact ⟨x, y, ext z⟩
  · rw [hc, hs, ha]; exact h.conf

theorem kept_step (c : Cfg) {s0 s : St} (h0 : Start c s0) (h : Kept s0 s) (e : Ev) :
    Kept s0 (step c s e) := by
  cases e with
  | acq w now ttl =>
    simp only [step]
    split
    · exact h
    · rename_i hw
      have hw' : w ≠ released ∧ w ≠ reembed := by
        constructor <;> intro e <;> exact hw (by simp [e])
      have hst : Step released s.row (acquire w now ttl s.row) := Step.acq w now ttl s.row hw'.1
      refine ⟨Steps.tail h.steps hst, ?_, ?_, h.conf⟩
      · intro p hp
        have old : p ∈ s.waiting → p.2.holder ≠ reembed ∧ Steps released s0.row p.2 ∧
            Steps released p.2 (acquire w now ttl s.row) := fun hp => by
          obtain ⟨a, b, d⟩ := h.wait p hp
          exact ⟨a, b, Steps.tail d hst⟩
        simp only at hp
        split at hp
        · rename_i hh
          rcases List.mem_cons.1 hp with rfl | hp
          · exact ⟨by rw [hh]; exact hw'.2, Steps.tail h.steps hst, Steps.refl _⟩
          · exact old hp
        · exact old hp
      · intro a ha hf
        obtain ⟨x, y, z⟩ := h.adm a ha hf
        exact ⟨x, y, Steps.tail z hst⟩
  | judge w build =>
    simp only [step]
    split
    · rename_i p hp
      have hmem := List.mem_of_find?_eq_some hp
      refine ⟨h.steps, ?_, ?_, ?_⟩
      · intro q hq
        exact h.wait q (List.mem_filter.1 hq).1
      · intro a ha hf
        rcases List.mem_cons.1 ha with rfl | ha
        · exact h.wait p hmem
        · exact h.adm a ha hf
      · intro hc
        obtain ⟨hsw, hall⟩ := h.conf hc
        refine ⟨hsw, ?_⟩
        intro a ha
        rcases List.mem_cons.1 ha with rfl | ha
        · exact hsw
        · exact hall a ha
    · exact h
  | rel w now =>
    simp only [step]
    split
    · exact h
    · exact kept_row h (Or.inr (Step.rel w now s.row)) rfl rfl rfl rfl
  | otherPin v => exact kept_row h (Or.inl rfl) rfl rfl rfl rfl
  | judgeElsewhere => exact kept_row h (Or.inl rfl) rfl rfl rfl rfl
  | flush =>
    simp only [step]
    split
    · exact kept_row h (Or.inl rfl) rfl rfl rfl rfl
    · exact h
  | renew now ttl =>
    exact kept_row h (Or.inr (Step.acq reembed now ttl s.row (by decide))) rfl rfl rfl rfl
  | swap =>
    simp only [step]
    split
    · exact h
    · exact ⟨h.steps, h.wait, h.adm, fun hc => ⟨rfl, (h.conf hc).2⟩⟩
  | confirm now ttl =>
    have hst : Step released s.row (acquire reembed now ttl s.row) :=
      Step.acq reembed now ttl s.row (by decide)
    have base : Kept s0 { s with row := acquire reembed now ttl s.row } :=
      kept_row h (Or.inr hst) rfl rfl rfl rfl
    refine ⟨base.steps, base.wait, base.adm, ?_⟩
    intro hc
    simp only [step, Bool.or_eq_true, Bool.and_eq_true, decide_eq_true_eq] at hc
    rcases hc with hc | ⟨hsw, hh, ht⟩
    · exact h.conf hc
    · refine ⟨hsw, ?_⟩
      intro a ha
      cases hf : a.afterSwap with
      | true => rfl
      | false =>
        obtain ⟨x, y, z⟩ := h.adm a ha hf
        have := Lease.refresh_same_token_unbroken (released := released) (A := reembed)
          (by decide) h0.holder y (Steps.tail z hst) hh (ht.trans h0.token.symm)
        exact absurd this.1 x
  | release now =>
    exact kept_row h (Or.inr (Step.rel reembed now s.row)) rfl rfl rfl rfl

theorem kept_run (c : Cfg) {s0 : St} (h0 : Start c s0) :
    ∀ (evs : List Ev) (s : St), Kept s0 s → Kept s0 (run c s evs)
  | [], _, h => h
  | e :: evs, _, h => kept_run c h0 evs _ (kept_step c h0 h e)

/-- **A writer admitted since the attach read the pin after the swap.** If the
re-embed's refresh after its pin swap answers the token its attach was given,
then every writer of this session that acquired the lease since that attach
read the pin cell after the swap, whatever the interleaving and whenever the
lease lapsed. Which pin it read is not said: another session's re-embed can
replace it again (an example below). -/
theorem pinned_before_admitted (c : Cfg) {s0 : St} (h0 : Start c s0) (evs : List Ev)
    (hc : (run c s0 evs).confirmed = true) :
    (run c s0 evs).swapped = true ∧ ∀ a ∈ (run c s0 evs).admitted, a.afterSwap = true := by
  have hk : Kept s0 s0 :=
    ⟨Steps.refl _, fun p hp => by rw [h0.waiting] at hp; exact absurd hp List.not_mem_nil,
      fun a ha => by rw [h0.admitted] at ha; exact absurd ha List.not_mem_nil,
      fun hc => by rw [h0.confirmed] at hc; cases hc⟩
  exact (kept_run c h0 evs s0 hk).conf hc

/-- **No new pin over old vectors.** The re-embed swaps the pin only
after its flush landed (the test in `swap`): when the flush was refused as
stale, or never ran, the cell is not written by it, whatever the interleaving. -/
theorem stale_flush_no_pin (c : Cfg) (hp : c.pinLast = true) {s0 : St}
    (h0 : s0.swapped = false) (evs : List Ev) (hs : (run c s0 evs).swapped = true) :
    (run c s0 evs).durable = true := by
  have key : ∀ (evs : List Ev) (s : St), (s.swapped = true → s.durable = true) →
      (run c s evs).swapped = true → (run c s evs).durable = true := by
    intro evs
    induction evs with
    | nil => intro s h hs; exact h hs
    | cons e evs ih =>
      intro s h
      refine ih (step c s e) ?_
      cases e <;> simp only [step] <;> (try split) <;> first
        | exact h
        | (intro _; rfl)
        | (intro _; simp_all)
  exact key evs s0 (fun h => by rw [h0] at h; cases h) hs

/-! ## The orders not taken, and the window that stays

Builds are numbers: the session's vectors and the pin are build 1's, the
re-embed runs build 2 and attached at token 1 with a lease to time 45. Writer
`2` is another process. -/

def exCfg : Cfg := ⟨1, 2, true⟩

def ex0 : St :=
  { row := ⟨reembed, 1, 45⟩, cell := 1, vecs := 1, durable := false, swapped := false,
    confirmed := false, waiting := [], admitted := [], elsewhere := [] }

/-- What an example reads of an admitted writer: who, the pin it was judged
against, whether it passed `verify`, and whether that was after the swap. -/
def seen (s : St) : List (Nat × Nat × Bool × Bool) :=
  s.admitted.map (fun a => (a.who, a.cell, a.passes, a.afterSwap))

/-- The order before #396: flush, release, then the swap. A writer of build 1
attaches in between, passes against build 1's pin over build 2's vectors, and
the pin is then replaced under it. -/
example : let s := run exCfg ex0 [.flush, .release 10, .acq 2 11 45, .judge 2 1, .swap]
    seen s = [(2, 1, true, false)] ∧ s.cell = 2 ∧ s.vecs = 2 := by decide

/-- The order without the confirm: the lease lapses during the close,
the same writer gets in before the swap, and nothing reports it. With the
confirm the refresh is answered `Held`, and the command exits 1 naming writer
`2`. -/
example : let evs : List Ev := [.flush, .acq 2 100 45, .judge 2 1, .renew 101 45, .swap]
    seen (run exCfg ex0 evs) = [(2, 1, true, false)] ∧
      (let s := run exCfg ex0 (evs ++ [.confirm 102 45])
       s.confirmed = false ∧ s.row.holder = 2) := by decide

/-- The other refused confirm: the same writer took the lapsed lease and gave
it back before the renewal. The refresh answers `Acquired`, at token 3 and not
at 1, and the row's holder is the re-embed itself, so there is no writer to
name. -/
example : let s := run exCfg ex0 [.flush, .acq 2 100 45, .judge 2 1, .rel 2 101, .renew 102 45,
      .swap, .confirm 103 45]
    s.confirmed = false ∧ s.row.holder = reembed ∧ s.row.token = 3 ∧
      seen s = [(2, 1, true, false)] := by decide

/-- The window that stays, by a crash between the flush and the swap, or by a
close that failed although its flush landed: build 1's pin is left over build
2's vectors. After the lease lapses a writer of build 1 passes and would mix;
a writer of build 2 is refused under `verify`. -/
example : let s := run exCfg ex0 [.flush, .acq 2 100 45, .judge 2 1, .rel 2 101, .acq 3 102 45,
      .judge 3 2]
    seen s = [(3, 1, false, false), (2, 1, true, false)] ∧ s.vecs = 2 := by decide

/-- The same window without a crash: the swap was refused or failed, or the
canaries could not be embedded, so there is no swap, and the re-embed releases
its lease. The next writer of build 1 passes at once. -/
example : let s := run exCfg ex0 [.flush, .renew 5 45, .confirm 6 45, .release 10, .acq 2 11 45,
      .judge 2 1]
    s.confirmed = false ∧ seen s = [(2, 1, true, false)] ∧ s.vecs = 2 := by decide

/-- Why the pin is last: with the swap first, a crash before the flush leaves
build 2's pin over build 1's vectors, and the build most likely to come next,
the configured one, passes. Under the rule the swap does not run. -/
example : let evs : List Ev := [.swap, .acq 2 100 45, .judge 2 2]
    seen (run { exCfg with pinLast := false } ex0 evs) = [(2, 2, true, true)] ∧
      (run { exCfg with pinLast := false } ex0 evs).vecs = 1 ∧
      (run exCfg ex0 evs).cell = 1 := by decide

/-- The order as it is, lease kept: the next writer of build 1 is judged against
build 2's pin and refused under `verify`. -/
example : let s := run exCfg ex0 [.flush, .renew 5 45, .swap, .confirm 6 45, .release 7,
      .acq 2 8 45, .judge 2 1]
    s.confirmed = true ∧ seen s = [(2, 2, false, true)] := by decide

/-- "Confirmed" does not say that the pin stays: another session's re-embed
puts build 1's pin back after the confirm, and the next writer of build 1
reads it, after the swap, and passes over build 2's vectors. -/
example : let s := run exCfg ex0 [.flush, .renew 5 45, .swap, .confirm 6 45, .otherPin 1,
      .release 7, .acq 2 8 45, .judge 2 1]
    s.confirmed = true ∧ seen s = [(2, 1, true, true)] ∧ s.vecs = 2 := by decide

/-- Only this session's writers: a writer of another session under the contract
holds another lease and can read the old pin during a confirmed re-embed. -/
example : let s := run exCfg ex0 [.flush, .judgeElsewhere, .swap, .confirm 6 45]
    s.confirmed = true ∧ s.elsewhere = [(1, false)] := by decide

end Lambo.Contract.PinLease

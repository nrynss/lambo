import LamboProofs.Contract.Reembed

/-
# The override checks the canary pin before it relabels (#307): the planned rule

Not in the Rust yet. `Reembed.lean` describes the writer attach as it is:
with `--allow-embedding-mismatch`, a stored contract of the same kind and
width is relabelled as the live one whatever model made the stored vectors
(`attach_override_ok_iff`, `attach_override_relabel_mixes`). This file states
the guard #307 is to put in front of that relabel.

For an attach whose stored contract differs from the live one and whose
session holds a vector, the live embedder must reproduce the canary pin the
store holds for the *stored* contract, and the pin for the live contract if
there is one. No pin for the stored contract, a pin not reproduced and an
embedder out of reach each refuse (`attachGuarded_ok_iff`); everything else is
today's attach (`attachGuarded_only_refuses`, `attachGuarded_no_vectors`).
The guard compares the pins itself (`compare_pin`) and never takes
`RecentlyVerified` for an answer: under `canary = "warn"` a check the old
model passed within the last ten minutes would accept the new one.

"Reproduces" is every canary phrase at cosine `CANARY_MIN_COSINE` (0.99) or
more: noise passes, a re-quantised model may not. It is a relation here
(`rep`), and not transitive. So an admitted relabel carries the old pin's
vectors to the new contract: written if absent and before the relabel is
flushed, whatever `[embedder] canary` says; if another pin got there first,
that one is judged. Then every rename in a chain is judged against the first
pin (`renames_judged_by_first_pin`), where fresh pins would let it drift.

An accepted limit: a name that has another pin keeps it, because a pin belongs
to the name for the whole store, and the next rename is judged against that
one. Such a rename must reproduce both pins, so each moves by at most one
tolerance. To refuse it would block a legitimate rename in a shared store.

What a guarded relabel says about the vectors (`guarded_relabel_reproduces`)
assumes they are in the space the old pin was taken from. The Rust does not
ensure it. The ordinary way it fails: vectors written after an admitted rename
are near the pin, not in its space, and a second rename that reproduces the
pin need not reproduce them. Also: `--repin-canary` moves a pin that other
sessions share; under `warn`, the config's default, a drifted embedder writes
under the old pin; and a first pin taken after vectors exist trusts whatever
is live, the pin got by attaching once under the old name included.

Left out: which error each refusal is, preparing the embedder ahead of the
relabel, and image vectors, which the text phrases do not see.
-/

namespace Lambo.Contract

variable {K M : Type} [DecidableEq K] [DecidableEq M]

/-! ## The guard -/

/-- Whether the override may relabel (`relabel_verdict` is "admitted"). `old`
is what the stored contract's pin says about the live embedder, `new` what
the live contract's pin says. A session without vectors needs no pin. -/
def overrideAdmits (hasVectors sameKind : Bool) (old new : PinState) : Bool :=
  !hasVectors ||
    (sameKind && decide (old = .agrees) && (decide (new = .absent) || decide (new = .agrees)))

/-- The planned writer attach (`build_attach` step (2)): on a contract that
differs from the stored one the guard runs first, then today's attach.

The ways through, which the refusals are to name: attach once under the old
name, with the canary on (`off`, the library's default, writes no pin), or
re-embed; if the new name is pinned to another space, a plain re-embed refuses
too, and it takes `--repin-canary` or another model name. -/
def attachGuarded (s : Session K M) (live : Contract K M) (allow : Bool) (old new : PinState) :
    Option (Session K M × List (Mut K M)) :=
  match s.contract with
  | none => attach s live allow
  | some e =>
    if decide (e = live) || overrideAdmits (hasVectors s) (decide (e.kind = live.kind)) old new
    then attach s live allow
    else none

/-- **What the override is to permit.** On a session stamped `e ≠ live`, the
attach with the override succeeds exactly when the widths agree and either no
concept carries a vector, or the kind is unchanged, the live embedder
reproduces the stored contract's pin, and the live contract's pin is absent
or reproduced too. -/
theorem attachGuarded_ok_iff (s : Session K M) (e live : Contract K M) (old new : PinState)
    (hc : s.contract = some e) (hne : e ≠ live) :
    (attachGuarded s live true old new).isSome = true ↔
      e.dim = live.dim ∧ (hasVectors s = false ∨
        (e.kind = live.kind ∧ old = .agrees ∧ (new = .absent ∨ new = .agrees))) := by
  have h0 := attach_override_ok_iff s e live hc hne
  unfold attachGuarded
  rw [hc]
  simp only [hne, decide_false, Bool.false_or]
  cases hv : hasVectors s <;> by_cases hk : e.kind = live.kind <;> cases old <;> cases new <;>
    simp_all [overrideAdmits]

/-- The guard only refuses: an attach it lets through is today's attach, with
the same session and the same mutations. So the width and kind refusals, the
unchanged contract and the attach without the flag are as they were. -/
theorem attachGuarded_only_refuses (s : Session K M) (live : Contract K M) (allow : Bool)
    (old new : PinState) (r : Session K M × List (Mut K M))
    (h : attachGuarded s live allow old new = some r) : attach s live allow = some r := by
  unfold attachGuarded at h
  cases hc : s.contract with
  | none => rw [hc] at h; exact h
  | some e =>
    rw [hc] at h
    dsimp only at h
    split at h
    · exact h
    · cases h

/-- Without stored vectors the guard asks for no pin: the attach is today's,
a relabel to another kind included. -/
theorem attachGuarded_no_vectors (s : Session K M) (live : Contract K M) (allow : Bool)
    (old new : PinState) (hv : hasVectors s = false) :
    attachGuarded s live allow old new = attach s live allow := by
  unfold attachGuarded
  cases hc : s.contract with
  | none => rfl
  | some e => simp [overrideAdmits, hv]

/-! ## The guard and the vectors -/

section Space

variable {S : Type}

/-- What a pin says about the live embedder (`compare_pin`'s verdict): `pin`
is the space the store's pin for a contract was taken from, `live` the space
the embedder now produces, `reach` whether the canary phrases could be
embedded at all. `rep p l`: an embedder in space `l` reproduces a pin taken
from space `p`. Nothing is assumed about it; it is not transitive. -/
def pinSays (rep : S → S → Bool) (reach : Bool) (pin : Option S) (live : S) : PinState :=
  if reach then
    match pin with
    | none => .absent
    | some p => if rep p live then .agrees else .drifted
  else .unchecked

theorem pinSays_agrees {rep : S → S → Bool} {reach : Bool} {p live : S}
    (h : pinSays rep reach (some p) live = .agrees) : rep p live = true := by
  unfold pinSays at h
  cases reach <;> cases hr : rep p live <;> simp [hr] at h ⊢

/-- **A guarded relabel leaves only vectors the live embedder reproduces.**
`sp` gives the space each stored vector is really in. If every stored vector
is in the space the stored contract's pin was taken from, then after an attach
that relabelled a session holding vectors, the live embedder reproduces the
space of each. -/
theorem guarded_relabel_reproduces (rep : S → S → Bool) (s s' : Session K M)
    (e live : Contract K M) (m : List (Mut K M)) (sp : Nat → S) (liveSp : S)
    (oldPin newPin : Option S) (reach : Bool)
    (hc : s.contract = some e) (hne : e ≠ live) (hv : hasVectors s = true)
    (hpin : ∀ c ∈ s.concepts, c.vec.isSome = true → oldPin = some (sp c.id))
    (h : attachGuarded s live true (pinSays rep reach oldPin liveSp)
      (pinSays rep reach newPin liveSp) = some (s', m)) :
    ∀ c ∈ s'.concepts, c.vec.isSome = true → rep (sp c.id) liveSp = true := by
  have hok := (attachGuarded_ok_iff s e live _ _ hc hne).1 (by rw [h]; rfl)
  have hcon := attach_keeps_concepts s s' live true m (attachGuarded_only_refuses _ _ _ _ _ _ h)
  rcases hok.2 with hnv | ⟨-, hold, -⟩
  · rw [hv] at hnv; cases hnv
  · intro c hcm hvec
    rw [hcon] at hcm
    rw [hpin c hcm hvec] at hold
    exact pinSays_agrees hold

/-! ## A chain of renames -/

/-- The store's canary pins: the space each contract's pin was taken from. -/
abbrev Pins (K M S : Type) := Contract K M → Option S

/-- One rename: a writer attach with the override under another contract
`x.1`, by an embedder in space `x.2`. `write old live` is the pin the relabel
of a session holding vectors leaves under a contract that has none. -/
def rename (rep : S → S → Bool) (write : Option S → S → Option S)
    (st : Session K M × Pins K M S) (x : Contract K M × S) :
    Option (Session K M × Pins K M S) :=
  match st.1.contract with
  | none => none
  | some e =>
    if e = x.1 then none
    else
      match attachGuarded st.1 x.1 true (pinSays rep true (st.2 e) x.2)
          (pinSays rep true (st.2 x.1) x.2) with
      | none => none
      | some r => some (r.1, fun c =>
          if c = x.1 ∧ hasVectors st.1 = true ∧ st.2 c = none then write (st.2 e) x.2 else st.2 c)

/-- The planned write: the old contract's pin, vectors and all. -/
def carried (old : Option S) (_live : S) : Option S := old

/-- What a first pin does today: the live embedder's own vectors. -/
def fresh (_old : Option S) (live : S) : Option S := some live

/-- A chain of renames, one after another; `none` as soon as one is refused. -/
def renames (rep : S → S → Bool) (write : Option S → S → Option S) :
    Session K M × Pins K M S → List (Contract K M × S) → Option (Session K M × Pins K M S)
  | st, [] => some st
  | st, x :: xs =>
    match rename rep write st x with
    | none => none
    | some st' => renames rep write st' xs

/-- **Every rename is judged against the first pin.** A session holding
vectors is under a contract pinned to `p`, and each name of the chain has no
pin or already holds `p`. If the whole chain is admitted, no vector was
touched and every embedder on the way reproduces `p` itself, not only the
embedder before it. -/
theorem renames_judged_by_first_pin (rep : S → S → Bool) (p : S) :
    ∀ (chain : List (Contract K M × S)) (st r : Session K M × Pins K M S) (e : Contract K M),
      st.1.contract = some e → hasVectors st.1 = true → st.2 e = some p →
      (∀ x ∈ chain, st.2 x.1 = none ∨ st.2 x.1 = some p) →
      renames rep carried st chain = some r →
      r.1.concepts = st.1.concepts ∧ ∀ x ∈ chain, rep p x.2 = true
  | [], st, r, e, _, _, _, _, h => by
    cases h
    exact ⟨rfl, fun x hx => by cases hx⟩
  | x :: xs, st, r, e, hc, hv, hp, hn, h => by
    unfold renames at h
    split at h
    · cases h
    · rename_i st' hst
      unfold rename at hst
      rw [hc] at hst
      dsimp only at hst
      split at hst
      · cases hst
      · rename_i hne
        split at hst
        · cases hst
        · rename_i a ha
          cases hst
          have hat := attachGuarded_only_refuses _ _ _ _ _ _ ha
          have hcon := attach_keeps_concepts _ _ _ _ _ hat
          have hct := attach_ok_contract_live _ _ _ _ _ hat
          have hok := (attachGuarded_ok_iff st.1 e x.1 _ _ hc hne).1 (by rw [ha]; rfl)
          have hrep : rep p x.2 = true := by
            rcases hok.2 with hnv | ⟨-, hold, -⟩
            · rw [hv] at hnv; cases hnv
            · rw [hp] at hold; exact pinSays_agrees hold
          have ih := renames_judged_by_first_pin rep p xs _ r x.1 hct
            (by unfold hasVectors; rw [hcon]; exact hv)
            (by
              rcases hn x List.mem_cons_self with h0 | h0
              · simp [h0, hv, hp, carried]
              · simp [h0])
            (fun y hy => by
              rcases hn y (List.mem_cons_of_mem _ hy) with h0 | h0
              · by_cases hyx : y.1 = x.1
                · right; simp [hyx, hv, hp, carried, hyx ▸ h0]
                · left; simp [h0, hyx]
              · right; simp [h0]) h
          refine ⟨ih.1.trans hcon, fun y hy => ?_⟩
          rcases List.mem_cons.1 hy with rfl | hy
          · exact hrep
          · exact ih.2 y hy

end Space

/-! ## Cases

`cA`, `cB` (the same kind and width, another model name), `cC` (another kind)
and the sessions `sA` (one vector) and `sEmpty` (none) are `Reembed.lean`'s.
Spaces are numbers, `sA`'s vector is in space `0`, and an embedder reproduces
a pin at most 8 away. -/

def near (p l : Nat) : Bool := decide (p ≤ l + 8 ∧ l ≤ p + 8)

/-- A third name of the same kind and width. -/
def cE : Contract Nat Nat := ⟨0, some 2, 4⟩

/-- `cA` is pinned to space `0`, nothing else is pinned. -/
def pinsA : Pins Nat Nat Nat := fun c => if c = cA then some 0 else none

/-- The issue: `sA`'s vector and its pin are from space `0`, the embedder
behind the new name produces space `30`. Today the override relabels; planned,
it is refused. -/
example : (attach sA cB true).isSome = true ∧
    attachGuarded sA cB true (pinSays near true (some 0) 30) (pinSays near true none 30) =
      none := by decide

/-- A rename of the same space still attaches, with today's result, and so
does one whose cosines moved a little. -/
example : attachGuarded sA cB true (pinSays near true (some 0) 0) (pinSays near true none 0) =
      attach sA cB true ∧
    attachGuarded sA cB true (pinSays near true (some 0) 3) (pinSays near true none 3) =
      attach sA cB true ∧
    (attach sA cB true).isSome = true := by decide

/-- No pin for the stored contract, an embedder that cannot be reached, and a
new name already pinned to another space each refuse. -/
example : attachGuarded sA cB true (pinSays near true none 0) (pinSays near true none 0) = none ∧
    attachGuarded sA cB true (pinSays near false (some 0) 0) (pinSays near false none 0) = none ∧
    attachGuarded sA cB true (pinSays near true (some 0) 0) (pinSays near true (some 30) 0) =
      none := by decide

/-- Without vectors no pin is needed, for another kind too, and none is
carried: the new contract gets its own first pin. An unchanged contract
attaches through a drifted pin, as today: it relabels nothing. -/
example : (attachGuarded sEmpty cC true .absent .absent).isSome = true ∧
    (rename near carried (sEmpty, pinsA) (cC, 30)).map (fun r => r.2 cC) = some none ∧
    attachGuarded sA cA true .drifted .drifted = some (sA, []) := by decide

/-- `guarded_relabel_reproduces` needs its assumption. A re-embed of another
session with `--repin-canary` moved the stored contract's pin to space `30`;
this session was never re-embedded and its vector is in space `0`. The pin
and the embedder agree, the guard admits, and the embedder does not reproduce
the vector's space: the pin belongs to the store and the contract, not to a
session. -/
example :
    let sp : Nat → Nat := fun _ => 0
    (attachGuarded sA cB true (pinSays near true (some 30) 30) (pinSays near true none 30)).isSome =
      true ∧ near (sp 1) 30 = false := by decide

/-- The ordinary way the assumption fails: vectors written after an admitted
rename. `cA` is pinned to space `8`. A rename to `cB` with an embedder in space
`16` is admitted, a vector is written there, and a rename to `cE` with an
embedder in space `0` is admitted too, because both reproduce the pin. The last
embedder does not reproduce the vector written in between. -/
example :
    let pins : Pins Nat Nat Nat := fun c => if c = cA then some 8 else none
    (renames near carried (sA, pins) [(cB, 16), (cE, 0)]).isSome = true ∧
      near 8 16 = true ∧ near 8 0 = true ∧ near 16 0 = false := by decide

/-- Two renames, each to an embedder 8 further off. If a relabel pinned the
live embedder's own vectors, both would be admitted, and the vectors of space
`0` would be read by an embedder that does not reproduce them. With the old
pin carried the second is refused, and going back to the first name is judged
against the same pin. -/
example :
    (renames near fresh (sA, pinsA) [(cB, 8), (cE, 16)]).isSome = true ∧ near 0 16 = false ∧
      (renames near carried (sA, pinsA) [(cB, 8)]).isSome = true ∧
      (renames near carried (sA, pinsA) [(cB, 8), (cE, 16)]).isSome = false ∧
      (renames near carried (sA, pinsA) [(cB, 8), (cA, 16)]).isSome = false := by decide

/-- `renames_judged_by_first_pin` needs its assumption on the names; this is
the accepted limit. Another session pinned `cB` to space `8` before the first
rename. The embedder there reproduces both pins, the write finds a pin and
leaves it, and the next rename is judged against `8`. After it the vectors of
space `0` are read by an embedder that does not reproduce them. -/
example :
    let pins : Pins Nat Nat Nat := fun c => if c = cB then some 8 else pinsA c
    (renames near carried (sA, pins) [(cB, 8), (cE, 16)]).isSome = true ∧
      near 0 16 = false := by decide

end Lambo.Contract

import LamboProofs.Contract.Reembed

/-
# The override checks the canary pin before it relabels (#307): the planned rule

Not in the Rust yet. `Reembed.lean` describes the writer attach as it is:
with `--allow-embedding-mismatch`, a stored contract of the same kind and
width is relabelled as the live one whatever model made the stored vectors
(`attach_override_ok_iff`, `attach_override_relabel_mixes`). This file states
the guard #307 is to put in front of that relabel, built on `attach` and
`PinState`.

The rule, for an attach whose stored contract differs from the live one and
whose session holds a vector: the live embedder must reproduce the canary pin
the store holds for the *stored* contract, and the pin it holds for the live
contract if there is one. No pin for the stored contract, a pin the embedder
does not reproduce, and an embedder that cannot be reached each refuse; the
flag does not get past any of them. Everything else is today's attach: the
width and kind checks, a session without vectors, an unchanged contract.

Results: with the flag, a mismatched attach succeeds exactly when the widths
agree and either no vector exists, or the kind is the same, the old pin
agrees and the new pin is absent or agrees (`attachGuarded_ok_iff`); the guard
only refuses, and what it lets through is today's result
(`attachGuarded_only_refuses`); without vectors it is today's attach
(`attachGuarded_no_vectors`); and if every stored vector is in the space the
old pin was taken from, then after a guarded relabel every vector is in the
live embedder's space (`guarded_relabel_one_space`).

Boundary: a space is a value the model is given, for each stored vector
(`sp`), for the live embedder and for each pin; "reproduces" is equality of
spaces, where the Rust compares canary phrases at `CANARY_MIN_COSINE`. The
pin belongs to the store and the contract, not to a session, so the last
result needs its assumption (the example after it). The phrases are text: a
change that moves only image vectors is not seen. Which error each refusal
is, and that the embedder is prepared ahead of the relabel, are not modelled.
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
differs from the stored one the guard runs first, then today's attach. -/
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

variable {S : Type} [DecidableEq S]

/-- What a pin says about the live embedder (`compare_pin`'s verdict): `pin`
is the space the store's pin for a contract was taken from, `live` the space
the embedder now produces, `reach` whether the canary phrases could be
embedded at all. -/
def pinSays (reach : Bool) (pin : Option S) (live : S) : PinState :=
  if reach then
    match pin with
    | none => .absent
    | some p => if p = live then .agrees else .drifted
  else .unchecked

/-- **A guarded relabel does not mix.** `sp` gives the space each stored
vector is really in. If every stored vector is in the space the stored
contract's pin was taken from, then after an attach that relabelled a session
holding vectors, every vector is in the live embedder's space. -/
theorem guarded_relabel_one_space (s s' : Session K M) (e live : Contract K M)
    (m : List (Mut K M)) (sp : Nat → S) (liveSp : S) (oldPin newPin : Option S) (reach : Bool)
    (hc : s.contract = some e) (hne : e ≠ live) (hv : hasVectors s = true)
    (hpin : ∀ c ∈ s.concepts, c.vec.isSome = true → oldPin = some (sp c.id))
    (h : attachGuarded s live true (pinSays reach oldPin liveSp) (pinSays reach newPin liveSp) =
      some (s', m)) :
    ∀ c ∈ s'.concepts, c.vec.isSome = true → sp c.id = liveSp := by
  have hok := (attachGuarded_ok_iff s e live _ _ hc hne).1 (by rw [h]; rfl)
  have hcon := attach_keeps_concepts s s' live true m (attachGuarded_only_refuses _ _ _ _ _ _ h)
  rcases hok.2 with hnv | ⟨-, hold, -⟩
  · rw [hv] at hnv; cases hnv
  · intro c hcm hvec
    rw [hcon] at hcm
    have hp := hpin c hcm hvec
    rw [hp] at hold
    unfold pinSays at hold
    by_cases hr : reach = true
    · by_cases hs : sp c.id = liveSp
      · exact hs
      · simp [hr, hs] at hold
    · simp [hr] at hold

end Space

/-! ## Cases

`cA`, `cB` (the same kind and width, another model name), `cC` (another kind)
and the sessions `sA` (one vector) and `sEmpty` (none) are `Reembed.lean`'s.
Spaces are numbers: `0` is the space `sA`'s vector is in. -/

/-- The issue: `sA`'s vector and its pin are from space `0`, the embedder
behind the new name produces space `1`. Today the override relabels; planned,
it is refused. -/
example : (attach sA cB true).isSome = true ∧
    attachGuarded sA cB true (pinSays true (some 0) 1) (pinSays true none 1) = none := by decide

/-- A rename of the same space still attaches, with today's result. -/
example : attachGuarded sA cB true (pinSays true (some 0) 0) (pinSays true none 0) =
    attach sA cB true ∧ (attach sA cB true).isSome = true := by decide

/-- No pin for the stored contract, an embedder that cannot be reached, and a
new name already pinned to another space each refuse. -/
example : attachGuarded sA cB true (pinSays true none 0) (pinSays true none 0) = none ∧
    attachGuarded sA cB true (pinSays false (some 0) 0) (pinSays false none 0) = none ∧
    attachGuarded sA cB true (pinSays true (some 0) 0) (pinSays true (some 1) 0) = none := by
  decide

/-- Without vectors no pin is needed, for another kind too; and an unchanged
contract attaches through a drifted pin, as today: it relabels nothing. -/
example : (attachGuarded sEmpty cC true .absent .absent).isSome = true ∧
    attachGuarded sA cA true .drifted .drifted = some (sA, []) := by decide

/-- `guarded_relabel_one_space` needs its assumption. A re-embed of another
session with `--repin-canary` moved the stored contract's pin to space `1`;
this session was never re-embedded and its vector is in space `0`. The pin
and the embedder agree, the guard admits, and the vector is not in the live
space: the pin belongs to the store and the contract, not to a session. -/
example :
    let sp : Nat → Nat := fun _ => 0
    (attachGuarded sA cB true (pinSays true (some 1) 1) (pinSays true none 1)).isSome = true ∧
      sp 1 ≠ 1 := by decide

end Lambo.Contract

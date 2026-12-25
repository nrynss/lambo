/-
# Planned: `demote` stores a whole chunk or nothing (#386)

Not in the Rust yet. Today `demote` (`src/graph/demote.rs`, `Memory::demote` in
`src/memory/writes.rs`) inserts one Observation per sentence, each through `insert_concept`, with
no transaction. A sentence whose key a durable name holds is refused by the insert gate, and the
sentences before it are already stored (`demoteOld`). The planned rule plans the whole chunk
first, reading only, and writes it in one transaction:

* a sentence whose key no name holds is a new Observation, as today;
* a sentence whose key a name holds, in the word order of the name's target, is that target: no
  second concept is stored, and the target's id is returned at the sentence's place;
* any other sentence whose key a name holds refuses the whole call (`NameOrder`, or `Retired` when
  the target is gone), and nothing is written.

The registry is asked with the key the Observation would be stored under (`canonical_key_for`,
which follows the text's synonym), the insert gate's own question. Whether a name accepts a
sentence is `accepts` of `Spec.lean`. The order sequence is a parameter, as there, so every result
holds before and after #374.

Results: `demote_refused_unchanged`, `demote_refused_iff`, `demote_ids`, `demote_names_ok`,
`demote_load_ok`, `demote_unnamed`. The cases show today's partial write, that the returned ids
may repeat and may be old, two refusals that are not about word order, and a sentence with a full
stop, which reaches a name only after #374.

Boundary: the interaction, which the transaction also covers; the re-upsert of a held target and
its edge (the concept list does not change); the index mirror and the daemon; the empty group id
and the replay check, which refuse before the plan; how a chunk is cut into sentences. Fresh ids
are an input. A name whose target is gone is refused here as any name that does not accept the
sentence is; the model does not tell `Retired` from `NameOrder`.
-/

import LamboProofs.Statement.Examples

namespace Lambo.Statement

open Lambo.Canonical (Text Token stop0 keyF)

variable {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω]

/-! ## The rule -/

/-- Two lists of one length whose members are related place by place. -/
inductive Paired {α β : Type} (R : α → β → Prop) : List α → List β → Prop where
  | nil : Paired R [] []
  | cons {a : α} {b : β} {as : List α} {bs : List β} :
    R a b → Paired R as bs → Paired R (a :: as) (b :: bs)

/-- One planned sentence: a new Observation under a fresh id, or the target of the name that
holds the sentence's key. -/
inductive Piece (ι κ τ : Type) where
  | new (a : Item κ τ) (fresh : ι)
  | held (target : ι)
  deriving DecidableEq

/-- The id `demote` returns for a sentence. -/
def Piece.id : Piece ι κ τ → ι
  | .new _ fresh => fresh
  | .held target => target

/-- The concept a piece stores, if any. -/
def Piece.stored : Piece ι κ τ → Option (Concept ι κ τ)
  | .new a fresh => some { toItem := a, id := fresh }
  | .held _ => none

/-- The plan for one sentence; `none` is a refusal. -/
def demoteOne (ord : τ → ω) (named : κ → Option (Name ι)) (g : List (Concept ι κ τ))
    (a : Item κ τ) (fresh : ι) : Option (Piece ι κ τ) :=
  match named a.key with
  | none => some (.new a fresh)
  | some n => if accepts ord g a n then some (.held n.target) else none

/-- The plan for a chunk, each sentence with its fresh id; `none` if any sentence is refused.
It reads the graph and writes nothing. -/
def demotePlan (ord : τ → ω) (named : κ → Option (Name ι)) (g : List (Concept ι κ τ)) :
    List (Item κ τ × ι) → Option (List (Piece ι κ τ))
  | [] => some []
  | p :: rest =>
    match demoteOne ord named g p.1 p.2, demotePlan ord named g rest with
    | some q, some qs => some (q :: qs)
    | _, _ => none

/-- `demote`, planned: the graph after the call and the ids it returns, or the graph it was given
and `none` for a refusal. -/
def demote (ord : τ → ω) (named : κ → Option (Name ι)) (g : List (Concept ι κ τ))
    (ss : List (Item κ τ × ι)) : List (Concept ι κ τ) × Option (List ι) :=
  match demotePlan ord named g ss with
  | none => (g, none)
  | some qs => (g ++ qs.filterMap Piece.stored, some (qs.map Piece.id))

/-- `demote` today: each sentence is inserted in turn, and the insert gate refuses the first whose
key a name holds (a fresh Observation is never the name's target). What was inserted stays. -/
def demoteOld (named : κ → Option (Name ι)) :
    List (Concept ι κ τ) → List (Item κ τ × ι) → List (Concept ι κ τ) × Option (List ι)
  | g, [] => (g, some [])
  | g, p :: rest =>
    match named p.1.key with
    | some _ => (g, none)
    | none =>
      let r := demoteOld named (g ++ [{ toItem := p.1, id := p.2 }]) rest
      (r.1, r.2.map (p.2 :: ·))

/-! ## Results -/

omit [DecidableEq κ] in
theorem demoteOne_none {ord : τ → ω} {named : κ → Option (Name ι)} {g : List (Concept ι κ τ)}
    {a : Item κ τ} {fresh : ι} :
    demoteOne ord named g a fresh = none ↔
      ∃ n, named a.key = some n ∧ accepts ord g a n = false := by
  unfold demoteOne
  cases named a.key with
  | none => simp
  | some n => by_cases ha : accepts ord g a n = true <;> simp [ha]

omit [DecidableEq κ] in
theorem demotePlan_none {ord : τ → ω} {named : κ → Option (Name ι)} {g : List (Concept ι κ τ)} :
    ∀ ss : List (Item κ τ × ι), demotePlan ord named g ss = none ↔
      ∃ p ∈ ss, demoteOne ord named g p.1 p.2 = none
  | [] => by simp [demotePlan]
  | p :: rest => by
    have ih := demotePlan_none (ord := ord) (named := named) (g := g) rest
    unfold demotePlan
    cases h1 : demoteOne ord named g p.1 p.2 with
    | none => simp [h1]
    | some q =>
      cases h2 : demotePlan ord named g rest with
      | none => simpa [h1, h2] using ih.mp h2
      | some qs =>
        have : ¬ ∃ p ∈ rest, demoteOne ord named g p.1 p.2 = none := fun h => by
          rw [← ih, h2] at h; cases h
        simpa [h1, h2] using this

omit [DecidableEq κ] in
/-- Each piece of a plan is the plan of its sentence, in order. -/
theorem demotePlan_some {ord : τ → ω} {named : κ → Option (Name ι)} {g : List (Concept ι κ τ)} :
    ∀ (ss : List (Item κ τ × ι)) (qs : List (Piece ι κ τ)), demotePlan ord named g ss = some qs →
      Paired (fun p q => demoteOne ord named g p.1 p.2 = some q) ss qs
  | [], qs, h => by
    cases Option.some.inj h
    exact .nil
  | p :: rest, qs, h => by
    unfold demotePlan at h
    cases h1 : demoteOne ord named g p.1 p.2 with
    | none => simp [h1] at h
    | some q =>
      cases h2 : demotePlan ord named g rest with
      | none => simp [h1, h2] at h
      | some qs' =>
        simp only [h1, h2, Option.some.injEq] at h
        subst h
        exact .cons h1 (demotePlan_some rest qs' h2)

omit [DecidableEq κ] in
/-- **All or nothing.** A refused call returns the graph it was given: no sentence of the chunk is
stored, where today those before the refused one are. -/
theorem demote_refused_unchanged (ord : τ → ω) (named : κ → Option (Name ι))
    (g : List (Concept ι κ τ)) (ss : List (Item κ τ × ι))
    (h : (demote ord named g ss).2 = none) : (demote ord named g ss).1 = g := by
  unfold demote at h ⊢
  cases hp : demotePlan ord named g ss with
  | none => rfl
  | some qs => simp [hp] at h

omit [DecidableEq κ] in
/-- **When a call is refused, exactly:** some sentence's key is held by a durable name whose
target is not in the graph with that sentence's word order. A chunk no name touches, and one that
quotes a named ruling in its own order, are never refused. -/
theorem demote_refused_iff (ord : τ → ω) (named : κ → Option (Name ι))
    (g : List (Concept ι κ τ)) (ss : List (Item κ τ × ι))
    (hobs : ∀ p ∈ ss, p.1.kind = .observation) :
    (demote ord named g ss).2 = none ↔
      ∃ p ∈ ss, ∃ n, named p.1.key = some n ∧
        ∀ d ∈ g, d.id = n.target → ord d.content ≠ ord p.1.content := by
  have hplan : (demote ord named g ss).2 = none ↔ demotePlan ord named g ss = none := by
    unfold demote
    cases demotePlan ord named g ss <;> simp
  rw [hplan, demotePlan_none]
  constructor
  · rintro ⟨p, hp, h⟩
    obtain ⟨n, hn, ha⟩ := demoteOne_none.mp h
    refine ⟨p, hp, n, hn, fun d hd hid ho => ?_⟩
    have := (accepts_iff ord g p.1 n).mpr (.inr ⟨d, hd, hid, ho⟩)
    rw [ha] at this
    cases this
  · rintro ⟨p, hp, n, hn, h⟩
    refine ⟨p, hp, demoteOne_none.mpr ⟨n, hn, ?_⟩⟩
    cases ha : accepts ord g p.1 n with
    | false => rfl
    | true =>
      rcases (accepts_iff ord g p.1 n).mp ha with hl | ⟨d, hd, hid, ho⟩
      · simp [hobs p hp, Kind.isLabel] at hl
      · exact absurd ho (h d hd hid)

omit [DecidableEq κ] in
/-- **No sentence is lost, and none is stored as another.** A call that succeeds returns one id
per sentence, in order. Each is the fresh id of a stored Observation with that sentence's own
content, when no name holds the sentence's key, or the target of the name that holds it, a concept
that was in the graph and whose content has the sentence's word order. -/
theorem demote_ids (ord : τ → ω) (named : κ → Option (Name ι)) (g g' : List (Concept ι κ τ))
    (ss : List (Item κ τ × ι)) (ids : List ι) (hobs : ∀ p ∈ ss, p.1.kind = .observation)
    (h : demote ord named g ss = (g', some ids)) :
    Paired (fun (p : Item κ τ × ι) (i : ι) =>
      (named p.1.key = none ∧ i = p.2 ∧ ({ toItem := p.1, id := p.2 } : Concept ι κ τ) ∈ g') ∨
        ∃ n, named p.1.key = some n ∧ i = n.target ∧
          ∃ d ∈ g, d.id = i ∧ ord d.content = ord p.1.content) ss ids := by
  unfold demote at h
  cases hp : demotePlan ord named g ss with
  | none => simp [hp] at h
  | some qs =>
    simp only [hp, Prod.mk.injEq, Option.some.injEq] at h
    obtain ⟨rfl, rfl⟩ := h
    have key : ∀ (ss : List (Item κ τ × ι)) (qs : List (Piece ι κ τ)),
        (∀ p ∈ ss, p.1.kind = .observation) →
        Paired (fun p q => demoteOne ord named g p.1 p.2 = some q) ss qs →
        ∀ new : List (Concept ι κ τ), (∀ q ∈ qs, ∀ c, q.stored = some c → c ∈ new) →
        Paired (fun (p : Item κ τ × ι) (i : ι) =>
          (named p.1.key = none ∧ i = p.2 ∧
              ({ toItem := p.1, id := p.2 } : Concept ι κ τ) ∈ g ++ new) ∨
            ∃ n, named p.1.key = some n ∧ i = n.target ∧
              ∃ d ∈ g, d.id = i ∧ ord d.content = ord p.1.content) ss (qs.map Piece.id) := by
      intro ss qs hobs hf
      induction hf with
      | nil => intro _ _; exact .nil
      | @cons p q ss qs h1 _ ih =>
        intro new hnew
        refine .cons ?_ (ih (fun p hp => hobs p (List.mem_cons_of_mem _ hp)) new
          (fun q hq => hnew q (List.mem_cons_of_mem _ hq)))
        unfold demoteOne at h1
        cases hn : named p.1.key with
        | none =>
          simp only [hn, Option.some.injEq] at h1
          subst h1
          exact .inl ⟨rfl, rfl, List.mem_append_right _ (hnew _ (List.mem_cons_self ..) _ rfl)⟩
        | some n =>
          simp only [hn] at h1
          split at h1
          · rename_i ha
            cases Option.some.inj h1
            rcases (accepts_iff ord g p.1 n).mp ha with hl | ⟨d, hd, hid, ho⟩
            · simp [hobs p (List.mem_cons_self ..), Kind.isLabel] at hl
            · exact .inr ⟨n, rfl, rfl, d, hd, hid, ho⟩
          · cases h1
    exact key ss qs hobs (demotePlan_some ss qs hp) _
      (fun q hq c hc => List.mem_filterMap.mpr ⟨q, hq, hc⟩)

omit [DecidableEq κ] in
/-- **The durable names keep their keys.** After a call no stored concept but a name's target
holds the name's key, so `insert_concept`'s name gate refuses nothing midway and the load check
does not refuse the result. -/
theorem demote_names_ok (ord : τ → ω) (named : κ → Option (Name ι)) (g : List (Concept ι κ τ))
    (ss : List (Item κ τ × ι)) (h : NamesOk named g) :
    NamesOk named (demote ord named g ss).1 := by
  unfold demote
  cases hp : demotePlan ord named g ss with
  | none => exact h
  | some qs =>
    have key : ∀ (ss : List (Item κ τ × ι)) (qs : List (Piece ι κ τ)),
        Paired (fun p q => demoteOne ord named g p.1 p.2 = some q) ss qs →
        ∀ q ∈ qs, ∀ c, q.stored = some c → named c.key = none := by
      intro ss qs hf
      induction hf with
      | nil => intro q hq; cases hq
      | @cons p q ss qs h1 _ ih =>
        intro q' hq' c hc
        rcases List.mem_cons.mp hq' with rfl | hq'
        · unfold demoteOne at h1
          cases hn : named p.1.key with
          | none =>
            simp only [hn, Option.some.injEq] at h1
            subst h1
            cases Option.some.inj hc
            exact hn
          | some n =>
            simp only [hn] at h1
            split at h1
            · cases Option.some.inj h1
              cases hc
            · cases h1
        · exact ih q' hq' c hc
    intro c hc n hn
    rcases List.mem_append.mp hc with hc | hc
    · exact h c hc n hn
    · obtain ⟨q, hq, hqc⟩ := List.mem_filterMap.mp hc
      rw [key ss qs (demotePlan_some ss qs hp) q hq c hqc] at hn
      cases hn

/-- **The load check is kept.** A graph that passes it still does after a call: what `demote`
stores is Observations, which the uniqueness rule does not count, duplicates in one chunk
included. -/
theorem demote_load_ok (ord : τ → ω) (named : κ → Option (Name ι)) (g : List (Concept ι κ τ))
    (ss : List (Item κ τ × ι)) (hobs : ∀ p ∈ ss, p.1.kind = .observation) (h : LoadOk ord g) :
    LoadOk ord (demote ord named g ss).1 := by
  unfold demote
  cases hp : demotePlan ord named g ss with
  | none => exact h
  | some qs =>
    have key : ∀ (ss : List (Item κ τ × ι)) (qs : List (Piece ι κ τ)),
        (∀ p ∈ ss, p.1.kind = .observation) →
        Paired (fun p q => demoteOne ord named g p.1 p.2 = some q) ss qs →
        ∀ q ∈ qs, ∀ c, q.stored = some c → c.kind = .observation := by
      intro ss qs hobs hf
      induction hf with
      | nil => intro q hq; cases hq
      | @cons p q ss qs h1 _ ih =>
        intro q' hq' c hc
        rcases List.mem_cons.mp hq' with rfl | hq'
        · unfold demoteOne at h1
          cases hn : named p.1.key with
          | none =>
            simp only [hn, Option.some.injEq] at h1
            subst h1
            cases Option.some.inj hc
            exact hobs p (List.mem_cons_self ..)
          | some n =>
            simp only [hn] at h1
            split at h1
            · cases Option.some.inj h1
              cases hc
            · cases h1
        · exact ih (fun p hp => hobs p (List.mem_cons_of_mem _ hp)) q' hq' c hc
    have old : ∀ c ∈ g ++ qs.filterMap Piece.stored, eligible ([] : List ι) c = true → c ∈ g := by
      intro c hc he
      rcases List.mem_append.mp hc with hc | hc
      · exact hc
      · obtain ⟨q, hq, hqc⟩ := List.mem_filterMap.mp hc
        have := key ss qs hobs (demotePlan_some ss qs hp) q hq c hqc
        simp [eligible, this] at he
    intro x hx y hy hex hey hs
    exact h x (old x hx hex) y (old y hy hey) hex hey hs

omit [DecidableEq κ] in
/-- **An unnamed chunk is stored as today.** When no sentence's key is held by a name the planned
call does what the loop did: the same Observations in the same order, duplicates included, and
the same ids. -/
theorem demote_unnamed (ord : τ → ω) (named : κ → Option (Name ι)) :
    ∀ (ss : List (Item κ τ × ι)) (g : List (Concept ι κ τ)),
      (∀ p ∈ ss, named p.1.key = none) → demote ord named g ss = demoteOld named g ss := by
  have plan : ∀ (ss : List (Item κ τ × ι)) (g : List (Concept ι κ τ)),
      (∀ p ∈ ss, named p.1.key = none) →
      demotePlan ord named g ss = some (ss.map (fun p => .new p.1 p.2)) := by
    intro ss g
    induction ss with
    | nil => intro _; rfl
    | cons p rest ih =>
      intro h
      simp [demotePlan, demoteOne, h p (List.mem_cons_self ..),
        ih (fun q hq => h q (List.mem_cons_of_mem _ hq))]
  intro ss
  induction ss with
  | nil => intro g _; simp [demote, demotePlan, demoteOld]
  | cons p rest ih =>
    intro g h
    have hr : ∀ q ∈ rest, named q.1.key = none := fun q hq => h q (List.mem_cons_of_mem _ hq)
    have := ih (g ++ [{ toItem := p.1, id := p.2 }]) hr
    simp only [demote, plan rest _ hr] at this
    simp only [demote, plan (p :: rest) g h, demoteOld, h p (List.mem_cons_self ..), ← this]
    simp [Piece.stored, Piece.id]

/-! ## Cases

The Logic `the single writer lease` is stored as concept 1 and named `single-writer-lease`. -/

/-- The graph of the cases. -/
def ruling : List (Concept Nat Text String) := [stored 1 .logic "the single writer lease"]

/-- Its durable name. -/
def rulingName : Text → Option (Name Nat) := named1 "single-writer-lease"

/-- A chunk under today's keys: its sentences as Observations, with fresh ids from 10. -/
def chunk (ss : List String) : List (Item Text String × Nat) :=
  (ss.map (item .observation)).zip (List.range' 10 ss.length)

/-- The same chunk under the planned keys of #374. -/
def chunkO (ss : List String) : List (Item Text String × Nat) :=
  (ss.map (itemO .observation)).zip (List.range' 10 ss.length)

-- Today: the second line is held by the name, the call fails, and the first line stays stored.
example : demoteOld rulingName ruling
      (chunk ["First fact.", "The lease of the single writer", "Last fact."]) =
    (ruling ++ [stored 10 .observation "First fact."], none) := by decide

-- Planned: the same chunk is refused and nothing is stored.
example : demote ord1 rulingName ruling
      (chunk ["First fact.", "The lease of the single writer", "Last fact."]) = (ruling, none) := by
  decide

-- A line that quotes the ruling in its own order is the ruling: the others are stored, and the
-- ruling's id is returned in the line's place. So not every returned id is new.
example : demote ord1 rulingName ruling
      (chunk ["First fact.", "The single writer lease", "Last fact."]) =
    (ruling ++ [stored 10 .observation "First fact.", stored 12 .observation "Last fact."],
      some [10, 1, 12]) := by decide

-- The ruling quoted twice: its id is returned twice. So the returned ids are not distinct.
example : (demote ord1 rulingName ruling
    (chunk ["The single writer lease", "the single-writer lease"])).2 = some [1, 1] := by decide

-- Not only another word order is refused. A name need not be spelled in its target's words: when
-- the target says something else, a line in the name's own words is not the target.
example : demote ord1 rulingName [stored 1 .logic "each session has one writer at a time"]
      (chunk ["First fact.", "Single writer lease", "Last fact."]) =
    ([stored 1 .logic "each session has one writer at a time"], none) := by decide

-- And when the target is gone, every line that holds the name's key is refused: the name stays
-- reserved.
example : demote ord1 rulingName [] (chunk ["First fact.", "The single writer lease"]) =
    ([], none) := by decide

-- A sentence with its full stop does not reach the name today: it is stored, in either order.
example : demote ord1 rulingName ruling (chunk ["The single writer lease."]) =
      (ruling ++ [stored 10 .observation "The single writer lease."], some [10]) ∧
    (demote ord1 rulingName ruling (chunk ["The lease of the single writer."])).2 = some [10] := by
  decide

-- After #374 it does: in the ruling's order it is the ruling, in another order the call is
-- refused. So the refusal is no longer a matter of headings and unfinished last lines.
example : demote ordO1 rulingName ruling (chunkO ["The single writer lease."]) =
      (ruling, some [1]) ∧
    demote ordO1 rulingName ruling
      (chunkO ["First fact.", "The lease of the single writer.", "Last fact."]) = (ruling, none) ∧
    (demoteOld rulingName ruling
      (chunkO ["First fact.", "The lease of the single writer.", "Last fact."])).1.length = 2 := by
  decide

end Lambo.Statement

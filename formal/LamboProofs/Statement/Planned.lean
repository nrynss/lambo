/-
# Statement identity: the planned write rule (#385, #402, #403)

**Not in the Rust yet, and not citable from the docs.** The rule that is to replace `lookup` on the
write path, over the definitions of `Spec.lean` that the Rust follows today (`orderF`, `same`,
`accepts`, `find`, `lookup`). Each result is stated in full beside its proof, as in a history layer.
When the Rust of an issue lands, its definitions move to `Spec.lean`, and each of its results becomes
a `Spec` proposition there, proved in `Proofs.lean`.

It rests on three decisions of the owner of 2026-12-24: a label that matches two concepts is refused,
not given to one of them; a sentence that reaches a durable name is accepted only in the target's own
word order, which replaces the decision of 2026-12-22 (`Spec.lean`); and an action keeps its type,
Resource, and carries its word order in its stored key. It also takes the plan's answers to two
questions the owner has not ruled on by themselves: a label still reaches a durable name in any order
(`ownOrder` and `nameOrder_iff` say so), and a `depends_on` text or an undeclared `parent_of` end is
still asked as a label.

## Results

* `match_never_moves`: a text that is a stored concept stays that concept, or is refused as
  ambiguous, whatever concepts and names are added later, as long as the text's key does not change
  and with two exceptions. A text that is an Observation its own call created is not that
  Observation in a later call: it is a new concept there, or another stored one
  (`call_observation_moves`). And a name declared on the words of a text that a legacy synonym row
  keys elsewhere takes the text over (`name_beside_row_moves_label`, both in `Examples.lean`).
* `ambiguous_iff`: only a label is ever ambiguous, between a label in another order and a sentence
  in its own (`Clash`), and the refusal lists those two.
* `sentence_own_order`: a sentence is only ever a concept in its own word order, with no exception
  for names or synonym rows. `nameOrder_iff`: exactly what a name refuses.
* `refusal_writes_nothing`; `planned_only_refuses`: for a text of a given kind the rule creates
  what `lookup`'s match-or-create does and matches nothing that `lookup` does not, so `Uniq` and
  `NamesOk` are kept. An action's text changes kind, from `resource` to `action`, so there the two
  differ further: its reverse is matched today and is created under the plan.
* An action is a sentence (`Kind.action`), so all of the above and every result about `same` hold
  for it. `actionKey_iff`, `actionKey_apart`: its stored key determines its canonical key and word
  order, and is no other concept's key. `write_keyOk`, `ofRow_toRow`: it reads back as the same
  action.
* `index_of_load`: rows that pass the load check satisfy the stores' unique index, provided each
  action key carries the word order of its row's content. Writes make only such rows
  (`toRow_actionRowsOk`). The load check alone does not give it (`load_check_misses_index` in
  `Examples.lean`).

Boundary: what `Spec.lean` leaves out is left out here too, except the stores' labels index, which is
stated as `IndexOk`, and the form of a repository-scoped path's key, which no action key has
(`scopedPrefix`, `actionKey_apart`). Not modelled either: that a refusal of one text refuses its whole call; the rule
that one text declared under two types in a call is one concept or the call is refused, which `judge`
applied text by text does not give (`text_twice_in_call` in `Examples.lean`); the edges an action
writes; how the stores search and re-key action keys; and builds that do not know the action key. Nor
is a path-like action text under a repository scope, which the plan leaves a label under its path's
key. That key drops a line reference, so `/etc/app.conf now listens on 0.0.0.0:443` and the same text
with `:80` have one key and stay one concept: nothing here is about such a text. Nor is a text's key
changing between two writes, which is a third way for a match to move. A `depends_on` text or
undeclared `parent_of` end under a repository scope takes its path's key once that path is stored
(`infer_from`), so `docs/reference` goes from an unscoped Resource to the scoped one with no refusal.
A tokenizer change (#374) changes keys too. Nor is the removal of a concept, which can move a match as
well: a label refused between two concepts is the other one once the first is retracted or collected,
and an alias repair makes the alias's text a name of the ruling.
-/

import LamboProofs.Statement.Proofs

namespace Lambo.Statement

open Lambo.Canonical (Text Token joinSp isSep Good NoSep canonicalKeyF stemOrKeep dropEmpty)

variable {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω]

/-! ## A write matches one concept or is refused (#402, #403)

`judge` is to replace `lookup` on the write path. A citation goes on looking a concept up as it does
now. -/

/-- The stored concepts a text is the same concept as, among those a write may match. `find` takes
one of them; `refCands` is this list for a content reference. -/
def cands (ord : τ → ω) (call : List ι) (g : List (Concept ι κ τ)) (a : Item κ τ) :
    List (Concept ι κ τ) :=
  g.filter (fun c => eligible call c && same ord a c.toItem)

/-- What the planned `canonicalize` answers for a text: no concept, one concept, or one of two
refusals. `nameOrder` is today's `NameOrder`; `ambiguous` is new and carries every candidate. -/
inductive Verdict (ι : Type) where
  | unmatched
  | matched (id : ι)
  | nameOrder (target : ι)
  | ambiguous (ids : List ι)
  deriving DecidableEq

/-- The planned `Graph::name_accepts` (#402): a label that reaches the durable name `n` is its
target in any order, as now; a sentence only in the word order of the target's own content. The
name's spelling and the text's synonym row no longer count, which are the first and third rules of
`accepts`. -/
def ownOrder (ord : τ → ω) (g : List (Concept ι κ τ)) (a : Item κ τ) (n : Name ι ω) : Bool :=
  a.kind.isLabel ||
    g.any (fun d => decide (d.id = n.target) && decide (ord d.content = ord a.content))

/-- The planned `canonicalize`: a durable name decides first, by `ownOrder`; a text that reaches
none is the one concept it is the same as, or a new one, or, with several, refused (#403). As for
`lookup`, a name whose target is gone refuses as `Retired` before either and is not modelled. -/
def judge (ord : τ → ω) (named : κ → Option (Name ι ω)) (s : St ι κ τ) (raw : κ) (a : Item κ τ) :
    Verdict ι :=
  match nameOf named raw a with
  | some n => if ownOrder ord s.g a n then .matched n.target else .nameOrder n.target
  | none =>
    match cands ord s.call s.g a with
    | [] => .unmatched
    | [c] => .matched c.id
    | cs => .ambiguous (cs.map (·.id))

/-- The planned match-or-create: `matchOrCreate` over `judge`. Both refusals leave the graph and
the call as they were; in the Rust either refuses the whole call. -/
def writeText (ord : τ → ω) (named : κ → Option (Name ι ω)) (s : St ι κ τ) (raw : κ)
    (a : Item κ τ) (fresh : ι) : St ι κ τ × Option ι :=
  match judge ord named s raw a with
  | .unmatched =>
    ({ g := s.g ++ [{ toItem := a, id := fresh }], call := fresh :: s.call }, some fresh)
  | .matched i => (s, some i)
  | .nameOrder _ => (s, none)
  | .ambiguous _ => (s, none)

/-- Two stored concepts a label text cannot be told between: `c`, a label with its key in another
word order, and `d`, a sentence with its key in its own. -/
def Clash (ord : τ → ω) (s : St ι κ τ) (a : Item κ τ) (c d : Concept ι κ τ) : Prop :=
  (c ∈ s.g ∧ eligible s.call c = true ∧ c.key = a.key ∧
      c.kind.isLabel = true ∧ ord c.content ≠ ord a.content) ∧
    d ∈ s.g ∧ eligible s.call d = true ∧ d.key = a.key ∧
      d.kind.isLabel = false ∧ ord d.content = ord a.content

theorem mem_cands {ord : τ → ω} {call : List ι} {g : List (Concept ι κ τ)} {a : Item κ τ}
    {c : Concept ι κ τ} :
    c ∈ cands ord call g a ↔ c ∈ g ∧ eligible call c = true ∧ same ord a c.toItem = true := by
  simp [cands]

omit [DecidableEq κ] in
theorem ownOrder_iff (ord : τ → ω) (g : List (Concept ι κ τ)) (a : Item κ τ) (n : Name ι ω) :
    ownOrder ord g a n = true ↔
      a.kind.isLabel = true ∨ ∃ d ∈ g, d.id = n.target ∧ ord d.content = ord a.content := by
  simp [ownOrder]

/-- `judge` for a text that reaches no name matches `c` exactly when `c` is its one candidate. -/
theorem judge_matched {ord : τ → ω} {named : κ → Option (Name ι ω)} {s : St ι κ τ} {raw : κ}
    {a : Item κ τ} {i : ι} (hn : nameOf named raw a = none) :
    judge ord named s raw a = .matched i ↔ ∃ c, cands ord s.call s.g a = [c] ∧ c.id = i := by
  unfold judge
  rw [hn]
  dsimp only
  constructor
  · intro h
    split at h
    · cases h
    · rename_i c hc
      cases h
      exact ⟨c, hc, rfl⟩
    · cases h
  · rintro ⟨c, hc, hi⟩
    rw [hc, ← hi]

/-- `judge` for a text that reaches no name is ambiguous exactly when it has two candidates or
more, and lists them all. -/
theorem judge_ambiguous {ord : τ → ω} {named : κ → Option (Name ι ω)} {s : St ι κ τ} {raw : κ}
    {a : Item κ τ} {ids : List ι} :
    judge ord named s raw a = .ambiguous ids ↔
      nameOf named raw a = none ∧ ∃ c d cs, cands ord s.call s.g a = c :: d :: cs ∧
        ids = (c :: d :: cs).map (·.id) := by
  unfold judge
  cases hn : nameOf named raw a with
  | some n =>
    dsimp only
    constructor
    · intro h; split at h <;> cases h
    · rintro ⟨h, _⟩; cases h
  | none =>
    dsimp only
    cases hc : cands ord s.call s.g a with
    | nil => simp
    | cons c cs =>
      cases cs with
      | nil => simp
      | cons d ds =>
        constructor
        · intro h
          cases h
          exact ⟨rfl, c, d, ds, rfl, rfl⟩
        · rintro ⟨_, c', d', ds', h, hi⟩
          cases h
          rw [hi]

/-- When the planned rule keeps a match. When a text is a stored concept, then after any concepts
are stored and any durable names declared, with none removed, it is still that concept, or it is
refused as ambiguous and the refusal lists that concept. So no later write redirects the text to
another concept (#403), with two exceptions, each the negation of a hypothesis:
* the text was matched, by no name, to an Observation its own call created. A later call does not
  match that Observation. There the text is a new concept, or, with no refusal, another stored
  concept it is the same as (`call_observation_moves` in `Examples.lean`);
* a name was declared on the words of a text whose legacy synonym row gives it another key
  (`name_beside_row_moves_label`).

The text is one `raw` and one `a` before and after, so this says nothing about a text whose key
changes in between (the boundary above). -/
theorem match_never_moves :
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named named' : κ → Option (Name ι ω)) (s s' : St ι κ τ) (raw : κ) (a : Item κ τ) (i : ι),
    (∀ c ∈ s.g, c ∈ s'.g) →
    (nameOf named raw a = none → ∀ c ∈ s.g, c.id = i → c.kind = .observation → i ∈ s'.call) →
    (∀ k n, named k = some n → named' k = some n) →
    NamesOk named' s'.g →
    raw = a.key ∨ named' raw = named raw →
    judge ord named s raw a = .matched i →
    judge ord named' s' raw a = .matched i ∨
      ∃ ids, judge ord named' s' raw a = .ambiguous ids ∧ i ∈ ids := by
  intro ι κ τ ω _ _ _ ord named named' s s' raw a i hg hcall hnames hok hraw h
  cases hn : nameOf named raw a with
  | some n =>
    -- A name decided: it still does, and its target still has the text's order.
    have hn' : nameOf named' raw a = some n := by
      rcases Option.or_eq_some_iff.mp hn with h1 | ⟨h1, h2⟩
      · simp [nameOf, hnames _ _ h1]
      · rcases hraw with hr | hr
        · rw [hr, h2] at h1; cases h1
        · simp [nameOf, hr, h1, hnames _ _ h2]
    left
    unfold judge at h ⊢
    rw [hn] at h
    rw [hn']
    dsimp only at h ⊢
    split at h
    · rename_i hacc
      cases h
      have : ownOrder ord s'.g a n = true := by
        rw [ownOrder_iff] at hacc ⊢
        exact hacc.imp id (fun ⟨d, hd, ht⟩ => ⟨d, hg d hd, ht⟩)
      simp [this]
    · cases h
  | none =>
    obtain ⟨c, hc, hi⟩ := (judge_matched hn).mp h
    have hcm := mem_cands.mp (hc ▸ List.mem_singleton.mpr rfl : c ∈ cands ord s.call s.g a)
    have he : eligible s'.call c = true := by
      rw [eligible_iff]
      by_cases ho : c.kind = .observation
      · exact .inr (hi ▸ hcall hn c hcm.1 hi ho)
      · exact .inl ho
    have hsame := (same_iff ord a c.toItem).mp hcm.2.2
    have hraw' : named' raw = none ∨ raw = a.key := by
      rcases hraw with hr | hr
      · exact .inr hr
      · exact .inl (hr.trans (nameOf_none.mp hn).1)
    cases hn' : nameOf named' raw a with
    | some n =>
      -- A name declared since holds the text's key, so its target is the concept matched.
      have hkey : named' a.key = some n := by
        rcases Option.or_eq_some_iff.mp hn' with h1 | h1
        · rcases hraw' with hr | hr
          · rw [hr] at h1; cases h1
          · rw [← hr]; exact h1
        · exact h1.2
      have ht : c.id = n.target := hok c (hg c hcm.1) n (hsame.1 ▸ hkey)
      left
      unfold judge
      rw [hn']
      have : ownOrder ord s'.g a n = true := by
        rw [ownOrder_iff]
        rcases hsame.2 with hl | ho
        · exact .inl hl.1
        · exact .inr ⟨c, hg c hcm.1, ht, ho.symm⟩
      simp [this, ← ht, hi]
    | none =>
      have hcm' : c ∈ cands ord s'.call s'.g a := mem_cands.mpr ⟨hg c hcm.1, he, hcm.2.2⟩
      cases hl : cands ord s'.call s'.g a with
      | nil => rw [hl] at hcm'; cases hcm'
      | cons d ds =>
        cases ds with
        | nil =>
          rw [hl] at hcm'
          have hcd := List.mem_singleton.mp hcm'
          exact .inl ((judge_matched hn').mpr ⟨d, hl, by rw [← hcd]; exact hi⟩)
        | cons e es =>
          refine .inr ⟨_, judge_ambiguous.mpr ⟨hn', d, e, es, hl, rfl⟩, ?_⟩
          rw [← hi, ← hl]
          exact List.mem_map.mpr ⟨c, hcm', rfl⟩

/-- Two different candidates of one text, under `Uniq`, are the two of a `Clash`. -/
theorem cands_clash {ord : τ → ω} {s : St ι κ τ} {a : Item κ τ} {c d : Concept ι κ τ}
    (hu : Uniq ord s.call s.g) (hc : c ∈ cands ord s.call s.g a)
    (hd : d ∈ cands ord s.call s.g a) (hne : c ≠ d) :
    a.kind.isLabel = true ∧ (Clash ord s a c d ∨ Clash ord s a d c) := by
  have mc := mem_cands.mp hc
  have md := mem_cands.mp hd
  have kc := ((same_iff ord a c.toItem).mp mc.2.2).1.symm
  have kd := ((same_iff ord a d.toItem).mp md.2.2).1.symm
  obtain ⟨hl, h⟩ := two_matches ord s.call s.g a c d hu mc.1 md.1 mc.2.1 md.2.1 mc.2.2 md.2.2 hne
  exact ⟨hl, h.imp
    (fun h => ⟨⟨mc.1, mc.2.1, kc, h.1, h.2.1⟩, md.1, md.2.1, kd, h.2.2.2, h.2.2.1⟩)
    (fun h => ⟨⟨md.1, md.2.1, kd, h.1, h.2.1⟩, mc.1, mc.2.1, kc, h.2.2.2, h.2.2.1⟩)⟩

/-- Under `Uniq` a text has one `Clash` at most. -/
theorem clash_unique {ord : τ → ω} {s : St ι κ τ} {a : Item κ τ} {c d c' d' : Concept ι κ τ}
    (hu : Uniq ord s.call s.g) (h : Clash ord s a c d) (h' : Clash ord s a c' d') :
    c' = c ∧ d' = d := by
  obtain ⟨⟨hc, ec, kc, lc, _⟩, hd, ed, kd, _, od⟩ := h
  obtain ⟨⟨hc', ec', kc', lc', _⟩, hd', ed', kd', _, od'⟩ := h'
  exact ⟨hu c' hc' c hc ec' ec ((same_iff ord _ _).mpr ⟨kc'.trans kc.symm, .inl ⟨lc', lc⟩⟩),
    hu d' hd' d hd ed' ed ((same_iff ord _ _).mpr ⟨kd'.trans kd.symm, .inr (od'.trans od.symm)⟩)⟩

/-- When a write is refused as ambiguous, exactly, on a graph that keeps `Uniq` and whose ids are
distinct, which a load checks and match-or-create keeps (`create_uniq`): the text reaches no durable
name and is a label, and beside a label with its key in another word order there is a sentence with
its key in its own word order (`Clash`). The refusal lists those two and nothing else. So a Logic, Constraint,
Observation or action text is never ambiguous, nor is a label while only labels hold its key. -/
theorem ambiguous_iff :
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι ω)) (s : St ι κ τ) (raw : κ) (a : Item κ τ),
    Uniq ord s.call s.g →
    (s.g.map (·.id)).Nodup →
    ((∃ ids, judge ord named s raw a = .ambiguous ids) ↔
        nameOf named raw a = none ∧ a.kind.isLabel = true ∧ ∃ c d, Clash ord s a c d) ∧
      ∀ ids, judge ord named s raw a = .ambiguous ids → ∀ c d, Clash ord s a c d →
        ids = [c.id, d.id] ∨ ids = [d.id, c.id] := by
  intro ι κ τ ω _ _ _ ord named s raw a hu hnd
  have hnd' : (cands ord s.call s.g a).Nodup :=
    (List.Pairwise.of_map (R := (· ≠ ·)) (S := (· ≠ ·)) (fun c : Concept ι κ τ => c.id)
      (fun _ _ h e => h (congrArg _ e)) hnd).sublist List.filter_sublist
  refine ⟨⟨?_, ?_⟩, ?_⟩
  · rintro ⟨ids, h⟩
    obtain ⟨hn, c, d, cs, hl, _⟩ := judge_ambiguous.mp h
    rw [hl] at hnd'
    have hne : c ≠ d := fun e => (List.nodup_cons.mp hnd').1 (e ▸ List.mem_cons_self ..)
    obtain ⟨ha, hcl⟩ := cands_clash hu (c := c) (d := d) (by rw [hl]; simp) (by rw [hl]; simp) hne
    exact ⟨hn, ha, hcl.elim (fun h => ⟨c, d, h⟩) (fun h => ⟨d, c, h⟩)⟩
  · rintro ⟨hn, ha, c, d, hcl⟩
    have hc : c ∈ cands ord s.call s.g a := mem_cands.mpr ⟨hcl.1.1, hcl.1.2.1,
      (same_iff ord a c.toItem).mpr ⟨hcl.1.2.2.1.symm, .inl ⟨ha, hcl.1.2.2.2.1⟩⟩⟩
    have hd : d ∈ cands ord s.call s.g a := mem_cands.mpr ⟨hcl.2.1, hcl.2.2.1,
      (same_iff ord a d.toItem).mpr ⟨hcl.2.2.2.1.symm, .inr hcl.2.2.2.2.2.symm⟩⟩
    have hne : c ≠ d := fun e => hcl.1.2.2.2.2 (e ▸ hcl.2.2.2.2.2)
    cases hl : cands ord s.call s.g a with
    | nil => rw [hl] at hc; cases hc
    | cons x xs =>
      cases xs with
      | nil =>
        rw [hl] at hc hd
        exact absurd ((List.mem_singleton.mp hc).trans (List.mem_singleton.mp hd).symm) hne
      | cons y ys => exact ⟨_, judge_ambiguous.mpr ⟨hn, x, y, ys, hl, rfl⟩⟩
  · intro ids h c d hcl
    obtain ⟨_, x, y, zs, hl, hi⟩ := judge_ambiguous.mp h
    have mem : ∀ z ∈ x :: y :: zs, z ∈ cands ord s.call s.g a := fun z hz => hl ▸ hz
    rw [hl] at hnd'
    obtain ⟨hx, hnd2⟩ := List.nodup_cons.mp hnd'
    obtain ⟨hy, _⟩ := List.nodup_cons.mp hnd2
    -- Every candidate is `c` or `d`, so there is no third.
    have two : ∀ z ∈ x :: y :: zs, z = c ∨ z = d := by
      intro z hz
      by_cases hzx : z = x
      · obtain ⟨_, h | h⟩ := cands_clash hu (mem x (by simp)) (mem y (by simp))
          (fun e => hx (e ▸ List.mem_cons_self ..))
        · exact .inl (hzx.trans (clash_unique hu hcl h).1)
        · exact .inr (hzx.trans (clash_unique hu hcl h).2)
      · obtain ⟨_, h | h⟩ := cands_clash hu (mem z hz) (mem x (by simp)) hzx
        · exact .inl (clash_unique hu hcl h).1
        · exact .inr (clash_unique hu hcl h).2
    have hzs : zs = [] := by
      cases zs with
      | nil => rfl
      | cons z zs =>
        exfalso
        have hzx : z ≠ x := fun e => hx (by rw [← e]; simp)
        have hzy : z ≠ y := fun e => hy (by rw [← e]; simp)
        have hxy : x ≠ y := fun e => hx (by rw [e]; simp)
        rcases two x (by simp) with h1 | h1 <;> rcases two y (by simp) with h2 | h2 <;>
          rcases two z (by simp) with h3 | h3 <;> simp_all
    subst hzs
    have hxy : x ≠ y := fun e => hx (by rw [e]; simp)
    rw [hi]
    rcases two x (by simp) with h1 | h1 <;> rcases two y (by simp) with h2 | h2
    · exact absurd (h1.trans h2.symm) hxy
    · left; simp [h1, h2]
    · right; simp [h1, h2]
    · exact absurd (h1.trans h2.symm) hxy

/-- Under the planned rule a sentence is only ever a concept in its own word order, a durable name
or a synonym row notwithstanding. `sentence_fold` without its exceptions (#402); for an action's
text it is #385's rule. -/
theorem sentence_own_order :
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι ω)) (s : St ι κ τ) (raw : κ) (a : Item κ τ) (i : ι),
    a.kind.isLabel = false →
    judge ord named s raw a = .matched i →
    ∃ c ∈ s.g, c.id = i ∧ ord c.content = ord a.content := by
  intro ι κ τ ω _ _ _ ord named s raw a i hl h
  cases hn : nameOf named raw a with
  | some n =>
    unfold judge at h
    rw [hn] at h
    dsimp only at h
    split at h
    · rename_i hacc
      cases h
      rcases (ownOrder_iff ord s.g a n).mp hacc with h | h
      · rw [hl] at h; cases h
      · exact h
    · cases h
  | none =>
    obtain ⟨c, hc, hi⟩ := (judge_matched hn).mp h
    have hcm := mem_cands.mp (hc ▸ List.mem_singleton.mpr rfl : c ∈ cands ord s.call s.g a)
    exact ⟨c, hcm.1, hi, (same_order ord a c.toItem hcm.2.2 (.inl hl)).symm⟩

/-- What the planned `NameOrder` refuses, exactly: a sentence that reaches a durable name and is
not in the word order of the name's target. A label is never refused by it, nor is a restatement of
the target in the target's order. -/
theorem nameOrder_iff :
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι ω)) (s : St ι κ τ) (raw : κ) (a : Item κ τ) (t : ι),
    judge ord named s raw a = .nameOrder t ↔
      ∃ n, nameOf named raw a = some n ∧ n.target = t ∧ a.kind.isLabel = false ∧
        ∀ d ∈ s.g, d.id = t → ord d.content ≠ ord a.content := by
  intro ι κ τ ω _ _ _ ord named s raw a t
  unfold judge
  cases hn : nameOf named raw a with
  | none =>
    dsimp only
    constructor
    · intro h; split at h <;> cases h
    · rintro ⟨n, h, _⟩; cases h
  | some n =>
    dsimp only
    by_cases hacc : ownOrder ord s.g a n = true
    · simp only [hacc, ↓reduceIte]
      constructor
      · intro h; cases h
      · rintro ⟨m, hm, ht, hl, hd⟩
        cases hm
        rcases (ownOrder_iff ord s.g a n).mp hacc with h | ⟨d, hdg, hdt, hdo⟩
        · rw [hl] at h; cases h
        · exact absurd hdo (hd d hdg (hdt.trans ht))
    · have hno := fun x => hacc ((ownOrder_iff ord s.g a n).mpr x)
      simp only [hacc, Bool.false_eq_true, ↓reduceIte]
      constructor
      · intro h
        cases h
        exact ⟨n, rfl, rfl, by simpa using fun h => hno (.inl h),
          fun d hdg hdt hdo => hno (.inr ⟨d, hdg, hdt, hdo⟩)⟩
      · rintro ⟨m, hm, ht, _⟩
        cases hm
        rw [ht]

/-- Under the planned rule a text refused for either reason writes nothing: no concept is created,
none is matched, and the call's set does not change. -/
theorem refusal_writes_nothing :
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι ω)) (s : St ι κ τ) (raw : κ) (a : Item κ τ) (fresh : ι),
    ((∃ t, judge ord named s raw a = .nameOrder t) ∨
      ∃ ids, judge ord named s raw a = .ambiguous ids) →
    writeText ord named s raw a fresh = (s, none) := by
  intro ι κ τ ω _ _ _ ord named s raw a fresh h
  rcases h with ⟨t, h⟩ | ⟨ids, h⟩ <;> simp [writeText, h]

/-- What the planned rule changes in `lookup`, for a text of a given kind: only that some matches
become refusals. It creates a concept exactly when `lookup` finds none, so what it writes is what
match-or-create writes, and the load check and the names' keys are kept as before (`create_uniq`,
`create_names_ok`); and when it matches, it is the concept `lookup` answers, whatever the text's
synonym row. It does not compare an action's text with what is done today, because that text is
looked up as a `resource` now and as an `action` under the plan. -/
theorem planned_only_refuses :
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι ω)) (row : Option (Row ι κ)) (s : St ι κ τ) (raw : κ) (a : Item κ τ)
    (fresh : ι),
    (writeText ord named s raw a fresh).1 = (matchOrCreate ord named row s raw a fresh).1 ∧
      ∀ i, judge ord named s raw a = .matched i → lookup ord named row s raw a = .matched i := by
  intro ι κ τ ω _ _ _ ord named row s raw a fresh
  cases hn : nameOf named raw a with
  | some n =>
    have hj : judge ord named s raw a = .matched n.target ∨
        judge ord named s raw a = .nameOrder n.target := by
      unfold judge; rw [hn]; dsimp only; split <;> simp
    have hk : lookup ord named row s raw a = .matched n.target ∨
        lookup ord named row s raw a = .refused n.target := by
      unfold lookup; rw [hn]; dsimp only; split <;> simp
    constructor
    · rcases hj with hj | hj <;> rcases hk with hk | hk <;> simp [writeText, matchOrCreate, hj, hk]
    · intro i hi
      unfold judge at hi
      rw [hn] at hi
      dsimp only at hi
      split at hi
      · rename_i hacc
        cases hi
        have : accepts ord s.g (rowLeads named s.g row a) a n = true :=
          (accepts_iff ord s.g _ a n).mpr
            (((ownOrder_iff ord s.g a n).mp hacc).imp id (fun h => .inr (.inl h)))
        simp [lookup, hn, this]
      · cases hi
  | none =>
    have hlook : lookup ord named row s raw a =
        match find ord s.call s.g a with
        | some c => .matched c.id
        | none => .unmatched := by
      cases hf : find ord s.call s.g a <;> simp [lookup, hn, hf]
    cases hc : cands ord s.call s.g a with
    | nil =>
      have hj : judge ord named s raw a = .unmatched := by simp [judge, hn, hc]
      have hf : find ord s.call s.g a = none := by
        cases hf : find ord s.call s.g a with
        | none => rfl
        | some c =>
          have := mem_cands.mpr (find_same ord s.call s.g a c hf)
          rw [hc] at this; cases this
      rw [hf] at hlook
      exact ⟨by simp [writeText, matchOrCreate, hj, hlook], by rw [hj]; intro i h; cases h⟩
    | cons c cs =>
      obtain ⟨d, hf⟩ : ∃ d, find ord s.call s.g a = some d := by
        cases hf : find ord s.call s.g a with
        | some d => exact ⟨d, rfl⟩
        | none =>
          have mc := mem_cands.mp (by rw [hc]; simp : c ∈ cands ord s.call s.g a)
          rw [find_none hf c mc.1 mc.2.1] at mc
          cases mc.2.2
      rw [hf] at hlook
      have hd := mem_cands.mpr (find_same ord s.call s.g a d hf)
      cases cs with
      | nil =>
        have hj : judge ord named s raw a = .matched c.id := by simp [judge, hn, hc]
        rw [hc] at hd
        rw [List.mem_singleton.mp hd] at hlook
        exact ⟨by simp [writeText, matchOrCreate, hj, hlook], by
          rw [hj]; intro i h; cases h; exact hlook⟩
      | cons e es =>
        have hj := judge_ambiguous.mpr ⟨hn, c, e, es, hc, rfl⟩
        exact ⟨by simp [writeText, matchOrCreate, hj, hlook], by rw [hj]; intro i h; cases h⟩

/-! ## The stored key of an action (#385)

In memory an action is a concept of kind `action` under its canonical key, so every rule above, and
every one of `Spec.lean`, treats it as a sentence. A store has no such type: it holds a Resource
whose key carries the word order. -/

/-- The start of an action's stored key. -/
def actionPrefix : Text := "Action:v1:".toList

/-- `RESOURCE_KEY_PREFIX` (`src/graph/resource.rs`), the start of a repository-scoped path's key. -/
def scopedPrefix : Text := "RepoResource:v1:".toList

/-- The stored key of an action: the prefix, its canonical key, a tab, its stems in the order
written. -/
def actionKey (key : Text) (order : List Token) : Text :=
  actionPrefix ++ (key ++ '\t' :: joinSp order)

/-- A text cut at its first tab, or `none` when it has none. -/
def cutTab : Text → Option (Text × Text)
  | [] => none
  | c :: cs => if c = '\t' then some ([], cs) else (cutTab cs).map (fun p => (c :: p.1, p.2))

/-- A stored key read back as an action's: its canonical key and its order half. `none` for a key
of any other form. -/
def readKey (k : Text) : Option (Text × Text) :=
  if actionPrefix.isPrefixOf k then cutTab (k.drop actionPrefix.length) else none

/-- The row a store holds for a concept: an action is a Resource under its action key, anything
else is itself. -/
def toRow (ord : τ → List Token) (c : Concept ι Text τ) : Concept ι Text τ :=
  if c.kind = .action then
    { c with kind := .resource, key := actionKey c.key (ord c.content) }
  else c

/-- The concept a row is read as: a Resource under a key of the action form is an action, under its
canonical key. -/
def ofRow (r : Concept ι Text τ) : Concept ι Text τ :=
  match r.kind, readKey r.key with
  | .resource, some (k, _) => { r with kind := .action, key := k }
  | _, _ => r

/-- The stores' unique index (`concepts_key_label_idx`): two rows of type Entity or Resource never
share a stored key. It reads no content. -/
def IndexOk (rows : List (Concept ι Text τ)) : Prop :=
  ∀ r ∈ rows, ∀ s ∈ rows, r.kind.isLabel = true → s.kind.isLabel = true → r.key = s.key → r = s

/-- The keys of a concept as a write makes them: an action's canonical key has no tab in it, and
no other concept's key has the action form. -/
def KeyOk (c : Concept ι Text τ) : Prop :=
  if c.kind = .action then '\t' ∉ c.key else readKey c.key = none

/-- Every stored key of the action form is on a Resource, and its order half is the word order of
the row's own content. -/
def ActionRowsOk (ord : τ → List Token) (rows : List (Concept ι Text τ)) : Prop :=
  ∀ r ∈ rows, ∀ k o, readKey r.key = some (k, o) →
    r.kind = .resource ∧ o = joinSp (ord r.content)

/-- A stemmer that puts no separator in a stem, the stem of `a` included: `orderF` stems an `A`
that `NoSep` does not cover, because `a` is a stopword. -/
def NoSepA (stop : Token → Bool) (stem : Token → Token) : Prop :=
  Lambo.Canonical.NoSep stop stem ∧ ∀ c ∈ stem ['a'], Lambo.Canonical.isSep c = false

/-- Joined words hold no tab when no word holds a separator. -/
theorem joinSp_noTab : ∀ L : List Token, (∀ t ∈ L, ∀ c ∈ t, isSep c = false) → '\t' ∉ joinSp L
  | [], _ => by simp [Lambo.Canonical.joinWith]
  | [t], h => by
    intro hc
    have := h t (by simp) _ (by simpa [Lambo.Canonical.joinWith] using hc)
    exact absurd this (by decide)
  | t :: u :: us, h => by
    intro hc
    simp only [joinSp, Lambo.Canonical.joinWith, List.mem_append, List.mem_cons] at hc
    rcases hc with hc | hc | hc
    · exact absurd (h t (by simp) _ hc) (by decide)
    · exact absurd hc (by decide)
    · exact joinSp_noTab (u :: us) (fun v hv => h v (List.mem_cons_of_mem _ hv)) hc

/-- A canonical key holds no tab. -/
theorem canonicalKeyF_noTab {stop : Token → Bool} {stem : Token → Token} (hn : NoSep stop stem)
    (syn : Text → Option Text) (s : Text) : '\t' ∉ canonicalKeyF stop stem syn s := by
  apply joinSp_noTab
  intro t ht
  exact (Lambo.Canonical.tokensF_good hn t ((Lambo.Canonical.sort_perm _).mem_iff.mp ht)).2

theorem cutTab_noTab : ∀ k : Text, '\t' ∉ k → cutTab k = none
  | [], _ => rfl
  | c :: cs, h => by
    have hc : c ≠ '\t' := fun e => h (by simp [e])
    simp [cutTab, hc, cutTab_noTab cs (fun e => h (List.mem_cons_of_mem _ e))]

theorem cutTab_append : ∀ (k o : Text), '\t' ∉ k → cutTab (k ++ '\t' :: o) = some (k, o)
  | [], _, _ => by simp [cutTab]
  | c :: cs, o, h => by
    have hc : c ≠ '\t' := fun e => h (by simp [e])
    simp [cutTab, hc, cutTab_append cs o (fun e => h (List.mem_cons_of_mem _ e))]

/-- An action's stored key reads back as the canonical key and the words it was made from. -/
theorem readKey_actionKey {k : Text} (o : List Token) (h : '\t' ∉ k) :
    readKey (actionKey k o) = some (k, joinSp o) := by
  have hp : actionPrefix.isPrefixOf (actionPrefix ++ (k ++ '\t' :: joinSp o)) = true :=
    List.isPrefixOf_iff_prefix.mpr (List.prefix_append ..)
  simp only [readKey, actionKey, hp, ↓reduceIte, List.drop_left]
  exact cutTab_append k _ h

theorem readKey_noTab {k : Text} (h : '\t' ∉ k) : readKey k = none := by
  unfold readKey
  split
  · exact cutTab_noTab _ (fun e => h (List.mem_of_mem_drop e))
  · rfl

theorem readKey_scoped (rest : Text) : readKey (scopedPrefix ++ rest) = none := by
  have : actionPrefix.isPrefixOf (scopedPrefix ++ rest) = false := by
    simp [actionPrefix, scopedPrefix, List.isPrefixOf]
  simp [readKey, this]

/-- The words kept for order are words of the text, lowercased; one that is a stopword was
written `A`. -/
theorem mem_keepOrder {stop : Token → Bool} {t : Token} :
    ∀ {l : List Token}, t ∈ keepOrder stop l →
      ∃ w ∈ l, t = lower w ∧ (stop (lower w) = false ∨ w = ['A'])
  | [], h => by cases h
  | w :: ws, h => by
    simp only [keepOrder, List.mem_map, List.mem_append, List.mem_filter, List.mem_singleton,
      Bool.not_eq_true', Bool.or_eq_true, beq_iff_eq] at h
    obtain ⟨v, hv, rfl⟩ := h
    rcases hv with ⟨rfl, hs⟩ | ⟨hv, hs⟩
    · exact ⟨v, List.mem_cons_self .., rfl, .inl hs⟩
    · exact ⟨v, List.mem_cons_of_mem _ hv, rfl, hs⟩

/-- Every stem of the order sequence is nonempty and holds no separator. -/
theorem orderF_good {stop : Token → Bool} {stem : Token → Token} (hn : NoSepA stop stem)
    (s : Text) : ∀ t ∈ orderF stop stem s, Good t := by
  intro t ht
  simp only [orderF, dropEmpty, List.mem_filter, List.mem_map, Bool.not_eq_true',
    List.isEmpty_eq_false_iff] at ht
  obtain ⟨⟨v, hv, rfl⟩, hne⟩ := ht
  refine ⟨hne, ?_⟩
  obtain ⟨w, hw, rfl, hs⟩ := mem_keepOrder hv
  have ⟨hg, hu⟩ := Lambo.Canonical.lowered_word (Lambo.Canonical.words_good _ w hw)
  unfold stemOrKeep
  split
  · exact hg.2
  · rename_i hid
    rcases hs with hs | rfl
    · exact hn.1 _ ⟨hg, hu, hs, by simpa using hid⟩
    · exact hn.2

/-- Action keys whose canonical keys hold no tab and whose words are words are equal only when both
halves are. -/
theorem actionKey_inj {k k' : Text} {o o' : List Token} (hk : '\t' ∉ k) (hk' : '\t' ∉ k')
    (ho : ∀ t ∈ o, Good t) (ho' : ∀ t ∈ o', Good t) (h : actionKey k o = actionKey k' o') :
    k = k' ∧ o = o' := by
  have hr := readKey_actionKey o hk
  rw [h, readKey_actionKey o' hk'] at hr
  simp only [Option.some.injEq, Prod.mk.injEq] at hr
  exact ⟨hr.1.symm, (Lambo.Canonical.joinWith_inj (by decide) ho' ho hr.2).symm⟩

/-- Two texts have one action key exactly when their canonical keys and their word orders are both
equal, whatever synonyms either key was read through. So the stores' index accepts two actions that
differ only in direction and still rejects a second copy of one. -/
theorem actionKey_iff :
  ∀ (stop : Token → Bool) (stem : Token → Token) (syn syn' : Text → Option Text) (s t : Text),
    NoSepA stop stem →
    (actionKey (canonicalKeyF stop stem syn s) (orderF stop stem s) =
        actionKey (canonicalKeyF stop stem syn' t) (orderF stop stem t) ↔
      canonicalKeyF stop stem syn s = canonicalKeyF stop stem syn' t ∧
        orderF stop stem s = orderF stop stem t) := by
  intro stop stem syn syn' s t hn
  constructor
  · exact actionKey_inj (canonicalKeyF_noTab hn.1 syn s) (canonicalKeyF_noTab hn.1 syn' t)
      (orderF_good hn s) (orderF_good hn t)
  · rintro ⟨h1, h2⟩
    rw [h1, h2]

/-- An action key is never the canonical key of any text, nor a repository-scoped path's key. So an
action shares no stored key with a label or a scoped path. -/
theorem actionKey_apart :
  ∀ (stop : Token → Bool) (stem : Token → Token) (syn : Text → Option Text) (key s rest : Text)
    (order : List Token),
    Lambo.Canonical.NoSep stop stem →
    actionKey key order ≠ canonicalKeyF stop stem syn s ∧
      actionKey key order ≠ scopedPrefix ++ rest := by
  intro stop stem syn key s rest order hn
  constructor
  · intro h
    exact canonicalKeyF_noTab hn syn s (h ▸ by simp [actionKey])
  · intro h
    simp [actionKey, actionPrefix, scopedPrefix] at h

/-- Every key a write makes is `KeyOk`: the canonical key of a text, for a concept of any kind, and
the key of a repository-scoped path, which is never an action's. -/
theorem write_keyOk :
  ∀ {ι τ : Type} (stop : Token → Bool) (stem : Token → Token) (syn : Text → Option Text)
    (s rest : Text) (c : Concept ι Text τ),
    Lambo.Canonical.NoSep stop stem →
    (c.key = canonicalKeyF stop stem syn s ∨
      (c.kind ≠ .action ∧ c.key = scopedPrefix ++ rest)) →
    KeyOk c := by
  intro ι τ stop stem syn s rest c hn h
  unfold KeyOk
  rcases h with h | ⟨hk, h⟩
  · have := canonicalKeyF_noTab hn syn s
    rw [h]
    split
    · exact this
    · exact readKey_noTab this
  · simp only [hk, ↓reduceIte, h]
    exact readKey_scoped rest

omit [DecidableEq ι] in
/-- A row whose key does not have the action form is read as it is. -/
theorem ofRow_plain {r : Concept ι Text τ} (h : readKey r.key = none) : ofRow r = r := by
  unfold ofRow
  split
  · rename_i hr
    rw [h] at hr
    cases hr
  · rfl

omit [DecidableEq ι] in
/-- A Resource whose key has the action form is read as an action under its canonical key. -/
theorem ofRow_action {r : Concept ι Text τ} {k o : Text} (hk : r.kind = .resource)
    (h : readKey r.key = some (k, o)) : ofRow r = { r with kind := .action, key := k } := by
  unfold ofRow
  rw [hk, h]

/-- A concept stored and read back is itself: a restart keeps an action an action, under its own
canonical key, and turns nothing else into one. -/
theorem ofRow_toRow :
  ∀ {ι τ : Type} (ord : τ → List Token) (c : Concept ι Text τ),
    KeyOk c → ofRow (toRow ord c) = c := by
  intro ι τ ord c h
  obtain ⟨⟨kind, key, content⟩, id⟩ := c
  unfold KeyOk at h
  by_cases hk : kind = .action
  · subst hk
    exact ofRow_action rfl (readKey_actionKey (ord content) (by simpa using h))
  · simp only [hk, ↓reduceIte] at h
    simp only [toRow, hk, ↓reduceIte]
    exact ofRow_plain h

/-- The rows written for a graph have consistent action keys, which is what `index_of_load` asks
for beside the load check. -/
theorem toRow_actionRowsOk :
  ∀ {ι τ : Type} (ord : τ → List Token) (g : List (Concept ι Text τ)),
    (∀ c ∈ g, KeyOk c) →
    ActionRowsOk ord (g.map (toRow ord)) := by
  intro ι τ ord g hg r hr k o hread
  obtain ⟨c, hc, rfl⟩ := List.mem_map.mp hr
  have h := hg c hc
  unfold KeyOk at h
  by_cases hk : c.kind = .action
  · simp only [hk, ↓reduceIte] at h
    simp only [toRow, hk, ↓reduceIte, readKey_actionKey _ h, Option.some.injEq,
      Prod.mk.injEq] at hread ⊢
    exact ⟨trivial, hread.2.symm⟩
  · simp only [hk, ↓reduceIte] at h
    simp only [toRow, hk, ↓reduceIte, h] at hread
    cases hread

/-- Rows that pass the load check, and whose action keys carry the word order of their own content,
satisfy the stores' unique index. The load check alone does not give it: it reads an action's word
order from the content and the index reads it from the key
(`load_check_misses_index` in `Examples.lean`). The first hypothesis, that no word of an order
sequence is empty or holds a separator, is true of `orderF` when no stem holds one (`NoSepA`;
`orderF_good`). -/
theorem index_of_load :
  ∀ {ι τ : Type} [DecidableEq ι] (ord : τ → List Token) (rows : List (Concept ι Text τ)),
    (∀ t, ∀ w ∈ ord t, Lambo.Canonical.Good w) →
    LoadOk ord (rows.map ofRow) →
    ActionRowsOk ord rows →
    IndexOk rows := by
  intro ι τ _ ord rows hord hload hrows r hr s hs hlr hls hkey
  have elig : ∀ x : Concept ι Text τ, x.kind.isLabel = true →
      eligible ([] : List ι) (ofRow x) = true := by
    intro x hx
    rw [eligible_iff]
    refine .inl ?_
    unfold ofRow
    split
    · simp
    · exact label_not_obs hx
  have join := hload _ (List.mem_map.mpr ⟨r, hr, rfl⟩) _ (List.mem_map.mpr ⟨s, hs, rfl⟩)
    (elig r hlr) (elig s hls)
  cases hread : readKey r.key with
  | none =>
    rw [ofRow_plain hread, ofRow_plain (hkey ▸ hread)] at join
    exact join ((same_iff ord _ _).mpr ⟨hkey, .inl ⟨hlr, hls⟩⟩)
  | some p =>
    obtain ⟨k, o⟩ := p
    obtain ⟨kr, or⟩ := hrows r hr k o hread
    obtain ⟨ks, os⟩ := hrows s hs k o (hkey ▸ hread)
    have hordrs : ord r.content = ord s.content :=
      Lambo.Canonical.joinWith_inj (by decide) (hord _) (hord _) (or.symm.trans os)
    rw [ofRow_action kr hread, ofRow_action ks (hkey ▸ hread)] at join
    have h := join ((same_iff ord _ _).mpr ⟨rfl, .inr hordrs⟩)
    obtain ⟨⟨_, _, _⟩, _⟩ := r
    obtain ⟨⟨_, _, _⟩, _⟩ := s
    simp_all

end Lambo.Statement

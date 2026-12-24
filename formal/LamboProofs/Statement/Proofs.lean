/- Proofs of `Statement/Spec.lean`. -/

import LamboProofs.Statement.Spec

namespace Lambo.Statement

open Lambo.Canonical (Text Token)

variable {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω]

/-! ## The match -/

theorem same_iff (ord : τ → ω) (a b : Item κ τ) :
    same ord a b = true ↔
      a.key = b.key ∧
        ((a.kind.isLabel = true ∧ b.kind.isLabel = true) ∨ ord a.content = ord b.content) := by
  simp [same]

theorem same_symm {ord : τ → ω} {a b : Item κ τ} (h : same ord a b = true) :
    same ord b a = true := by
  rw [same_iff] at h ⊢
  exact ⟨h.1.symm, h.2.elim (fun x => .inl ⟨x.2, x.1⟩) (fun x => .inr x.symm)⟩

theorem same_refl (ord : τ → ω) (a : Item κ τ) : same ord a a = true :=
  (same_iff ord a a).mpr ⟨rfl, .inr rfl⟩

theorem same_order : Spec.same_order := by
  intro κ τ ω _ _ ord a b h hs
  rw [same_iff] at h
  rcases h.2 with ⟨ha, hb⟩ | ho
  · rcases hs with hs | hs
    · rw [ha] at hs; cases hs
    · rw [hb] at hs; cases hs
  · exact ho

theorem label_same_iff : Spec.label_same_iff := by
  intro κ τ ω _ _ ord a b ha hb
  rw [same_iff]
  exact ⟨fun h => h.1, fun h => ⟨h, .inl ⟨ha, hb⟩⟩⟩

omit [DecidableEq κ] in
theorem eligible_iff (call : List ι) (c : Concept ι κ τ) :
    eligible call c = true ↔ c.kind ≠ .observation ∨ c.id ∈ call := by
  simp [eligible]

theorem exactHit_iff (ord : τ → ω) (call : List ι) (a : Item κ τ) (c : Concept ι κ τ) :
    exactHit ord call a c = true ↔
      eligible call c = true ∧ c.key = a.key ∧ ord c.content = ord a.content := by
  simp [exactHit, and_assoc]

theorem labelHit_iff (call : List ι) (a : Item κ τ) (c : Concept ι κ τ) :
    labelHit call a c = true ↔
      eligible call c = true ∧ c.key = a.key ∧ a.kind.isLabel = true ∧ c.kind.isLabel = true := by
  simp [labelHit, and_assoc]

/-! ## `find` -/

theorem find_same : Spec.find_same := by
  intro ι κ τ ω _ _ _ ord call g a c h
  unfold find at h
  cases h1 : g.find? (exactHit ord call a) with
  | some c1 =>
    rw [h1] at h
    cases h
    have hp := (exactHit_iff ord call a c).mp (List.find?_some h1)
    exact ⟨List.mem_of_find?_eq_some h1, hp.1,
      (same_iff ord a c.toItem).mpr ⟨hp.2.1.symm, .inr hp.2.2.symm⟩⟩
  | none =>
    rw [h1] at h
    have hp := (labelHit_iff call a c).mp (List.find?_some h)
    exact ⟨List.mem_of_find?_eq_some h, hp.1,
      (same_iff ord a c.toItem).mpr ⟨hp.2.1.symm, .inl hp.2.2⟩⟩

/-- When `find` matches nothing, no matchable concept is the same concept as the text. -/
theorem find_none {ord : τ → ω} {call : List ι} {g : List (Concept ι κ τ)} {a : Item κ τ}
    (h : find ord call g a = none) :
    ∀ d ∈ g, eligible call d = true → same ord a d.toItem = false := by
  intro d hd he
  unfold find at h
  cases h1 : g.find? (exactHit ord call a) with
  | some c1 => rw [h1] at h; cases h
  | none =>
    rw [h1] at h
    have n1 := List.find?_eq_none.mp h1 d hd
    have n2 := List.find?_eq_none.mp h d hd
    cases hs : same ord a d.toItem with
    | false => rfl
    | true =>
      exfalso
      rw [same_iff] at hs
      rcases hs.2 with hl | ho
      · exact n2 ((labelHit_iff call a d).mpr ⟨he, hs.1.symm, hl⟩)
      · exact n1 ((exactHit_iff ord call a d).mpr ⟨he, hs.1.symm, ho.symm⟩)

theorem find_iff : Spec.find_iff := by
  intro ι κ τ ω _ _ _ ord call g a c hu
  constructor
  · intro h
    unfold find at h
    cases h1 : g.find? (exactHit ord call a) with
    | some c1 =>
      rw [h1] at h
      cases h
      have hp := (exactHit_iff ord call a c).mp (List.find?_some h1)
      exact ⟨List.mem_of_find?_eq_some h1, hp.1, hp.2.1, .inl hp.2.2⟩
    | none =>
      rw [h1] at h
      have hp := (labelHit_iff call a c).mp (List.find?_some h)
      refine ⟨List.mem_of_find?_eq_some h, hp.1, hp.2.1, .inr ⟨hp.2.2.1, hp.2.2.2, ?_⟩⟩
      intro d hd he hk ho
      exact List.find?_eq_none.mp h1 d hd ((exactHit_iff ord call a d).mpr ⟨he, hk, ho⟩)
  · rintro ⟨hm, he, hk, ho | ⟨hla, hlc, hno⟩⟩
    · unfold find
      cases h1 : g.find? (exactHit ord call a) with
      | none =>
        exact absurd ((exactHit_iff ord call a c).mpr ⟨he, hk, ho⟩)
          (List.find?_eq_none.mp h1 c hm)
      | some c1 =>
        have hp := (exactHit_iff ord call a c1).mp (List.find?_some h1)
        have hcc : c = c1 := hu c hm c1 (List.mem_of_find?_eq_some h1) he hp.1
          ((same_iff ord c.toItem c1.toItem).mpr
            ⟨hk.trans hp.2.1.symm, .inr (ho.trans hp.2.2.symm)⟩)
        rw [hcc]
    · unfold find
      cases h1 : g.find? (exactHit ord call a) with
      | some c1 =>
        have hp := (exactHit_iff ord call a c1).mp (List.find?_some h1)
        exact absurd hp.2.2 (hno c1 (List.mem_of_find?_eq_some h1) hp.1 hp.2.1)
      | none =>
        show g.find? (labelHit call a) = some c
        cases h2 : g.find? (labelHit call a) with
        | none =>
          exact absurd ((labelHit_iff call a c).mpr ⟨he, hk, hla, hlc⟩)
            (List.find?_eq_none.mp h2 c hm)
        | some c2 =>
          have hp := (labelHit_iff call a c2).mp (List.find?_some h2)
          have hcc : c = c2 := hu c hm c2 (List.mem_of_find?_eq_some h2) he hp.1
            ((same_iff ord c.toItem c2.toItem).mpr
              ⟨hk.trans hp.2.1.symm, .inl ⟨hlc, hp.2.2.2⟩⟩)
          rw [hcc]

theorem label_find_by_key : Spec.label_find_by_key := by
  intro ι κ τ ω _ _ _ ord call g a hu hall ha
  cases h0 : g.find? (fun c => eligible call c && decide (c.key = a.key)) with
  | none =>
    cases hf : find ord call g a with
    | none => rfl
    | some c =>
      exfalso
      have hc := find_same ord call g a c hf
      have hk := ((same_iff ord a c.toItem).mp hc.2.2).1
      have := List.find?_eq_none.mp h0 c hc.1
      simp [hc.2.1, hk] at this
  | some c0 =>
    have hm := List.mem_of_find?_eq_some h0
    have hp := List.find?_some h0
    simp only [Bool.and_eq_true, decide_eq_true_eq] at hp
    refine (find_iff ord call g a c0 hu).mpr ⟨hm, hp.1, hp.2, ?_⟩
    by_cases ho : ord c0.content = ord a.content
    · exact .inl ho
    · refine .inr ⟨ha, hall c0 hm hp.1 hp.2, ?_⟩
      intro d hd he hk hod
      have hdc : d = c0 := hu d hd c0 hm he hp.1
        ((same_iff ord d.toItem c0.toItem).mpr
          ⟨hk.trans hp.2.symm, .inl ⟨hall d hd he hk, hall c0 hm hp.1 hp.2⟩⟩)
      exact ho (hdc ▸ hod)

/-! ## The invariant -/

theorem insert_uniq : Spec.insert_uniq := by
  intro ι κ τ ω _ _ _ ord call g c hu hgate x hx y hy hex hey hs
  have mem : ∀ z, z ∈ g ++ [c] → z ∈ g ∨ z = c := by
    intro z hz
    rcases List.mem_append.mp hz with h | h
    · exact .inl h
    · exact .inr (List.mem_singleton.mp h)
  rcases mem x hx with hxg | hxc <;> rcases mem y hy with hyg | hyc
  · exact hu x hxg y hyg hex hey hs
  · rw [hyc] at hey hs ⊢
    exact hgate hey x hxg hex (same_symm hs)
  · rw [hxc] at hex hs ⊢
    exact (hgate hex y hyg hey hs).symm
  · rw [hxc, hyc]

theorem uniq_mono : Spec.uniq_mono := by
  intro ι κ τ ω _ _ _ ord call call' g g' hu hg hc x hx y hy hex hey hs
  have up : ∀ z : Concept ι κ τ, eligible call' z = true → eligible call z = true := by
    intro z hz
    rw [eligible_iff] at hz ⊢
    exact hz.imp id (hc _)
  exact hu x (hg x hx) y (hg y hy) (up x hex) (up y hey) hs

omit [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] in
/-- A text reaches no name exactly when no name holds either of its keys. -/
theorem nameOf_none {named : κ → Option (Name ι ω)} {raw : κ} {a : Item κ τ} :
    nameOf named raw a = none ↔ named raw = none ∧ named a.key = none := by
  simp [nameOf]

omit [DecidableEq κ] in
/-- The acceptance rules of a durable name, spelled out. -/
theorem accepts_iff (ord : τ → ω) (g : List (Concept ι κ τ)) (leads : ι → Bool) (a : Item κ τ)
    (n : Name ι ω) :
    accepts ord g leads a n = true ↔
      a.kind.isLabel = true ∨ ord a.content = n.order ∨
        (∃ d ∈ g, d.id = n.target ∧ ord d.content = ord a.content) ∨ leads n.target = true := by
  simp [accepts, or_assoc]

/-- When `lookup` matches nothing, the text reaches no name and `find` matches nothing. -/
theorem lookup_unmatched {ord : τ → ω} {named : κ → Option (Name ι ω)} {row : Option (Row ι κ)}
    {s : St ι κ τ} {raw : κ} {a : Item κ τ} (h : lookup ord named row s raw a = .unmatched) :
    nameOf named raw a = none ∧ find ord s.call s.g a = none := by
  unfold lookup at h
  cases hn : nameOf named raw a with
  | some n =>
    rw [hn] at h
    dsimp only at h
    split at h <;> cases h
  | none =>
    rw [hn] at h
    cases hf : find ord s.call s.g a with
    | some c => rw [hf] at h; cases h
    | none => exact ⟨rfl, rfl⟩

theorem create_uniq : Spec.create_uniq := by
  intro ι κ τ ω _ _ _ ord named row s raw a fresh hu hfresh
  unfold matchOrCreate
  cases hl : lookup ord named row s raw a with
  | matched i => exact hu
  | refused t => exact hu
  | unmatched =>
    have hfind := (lookup_unmatched hl).2
    have down : ∀ z ∈ s.g, eligible (fresh :: s.call) z = true → eligible s.call z = true := by
      intro z hz he
      rw [eligible_iff] at he ⊢
      rcases he with he | he
      · exact .inl he
      · rcases List.mem_cons.mp he with he | he
        · exact absurd (List.mem_map.mpr ⟨z, hz, he⟩) hfresh
        · exact .inr he
    have hu' : Uniq ord (fresh :: s.call) s.g := fun x hx y hy hex hey hs =>
      hu x hx y hy (down x hx hex) (down y hy hey) hs
    refine insert_uniq ord (fresh :: s.call) s.g { toItem := a, id := fresh } hu' ?_
    intro _ d hd he hs
    have := find_none hfind d hd (down d hd he)
    rw [this] at hs
    cases hs

theorem create_names_ok : Spec.create_names_ok := by
  intro ι κ τ ω _ _ _ ord named row s raw a fresh hok
  unfold matchOrCreate
  cases hl : lookup ord named row s raw a with
  | matched i => exact hok
  | refused t => exact hok
  | unmatched =>
    intro c hc t ht
    rcases List.mem_append.mp hc with hc | hc
    · exact hok c hc t ht
    · rw [List.mem_singleton.mp hc] at ht
      rw [(nameOf_none.mp (lookup_unmatched hl).1).2] at ht
      cases ht

omit [DecidableEq ι] in
/-- A round that refuses nothing found no moving concept the same as a held one, nor two
different moving concepts that are the same. -/
theorem rekeyRound_nil {ord : τ → ω} :
    ∀ (cs : List (Concept ι κ τ)) (held : List (Item κ τ)), rekeyRound ord held cs = [] →
      (∀ c ∈ cs, ∀ h ∈ held, same ord c.toItem h = false) ∧
        (∀ c ∈ cs, ∀ d ∈ cs, same ord c.toItem d.toItem = true → c = d)
  | [], _, _ => ⟨fun _ h => by (cases h), fun _ h => by (cases h)⟩
  | c :: cs, held, h => by
    unfold rekeyRound at h
    split at h
    · cases h
    · rename_i hany
      have hc : ∀ x ∈ held, same ord c.toItem x = false := by
        intro x hx
        cases hs : same ord c.toItem x with
        | false => rfl
        | true => exact absurd (List.any_eq_true.mpr ⟨x, hx, hs⟩) hany
      obtain ⟨ih1, ih2⟩ := rekeyRound_nil cs (c.toItem :: held) h
      constructor
      · intro d hd x hx
        rcases List.mem_cons.mp hd with hd | hd
        · rw [hd]; exact hc x hx
        · exact ih1 d hd x (List.mem_cons_of_mem _ hx)
      · intro x hx y hy hs
        rcases List.mem_cons.mp hx with hx | hx <;> rcases List.mem_cons.mp hy with hy | hy
        · rw [hx, hy]
        · rw [hx] at hs
          exact absurd (same_symm hs) (by rw [ih1 y hy c.toItem (List.mem_cons_self ..)]; decide)
        · rw [hy] at hs
          exact absurd hs (by rw [ih1 x hx c.toItem (List.mem_cons_self ..)]; decide)
        · exact ih2 x hx y hy hs

theorem rekey_plan_uniq : Spec.rekey_plan_uniq := by
  intro ι κ τ ω _ _ _ ord new refused rows hstay hround x' hx' y' hy' hex hey hs
  obtain ⟨x, hx, rfl⟩ := List.mem_map.mp hx'
  obtain ⟨y, hy, rfl⟩ := List.mem_map.mp hy'
  have old : ∀ c : Concept ι κ τ, eligible ([] : List ι) (rekeyed new refused c) = true →
      eligible ([] : List ι) c = true := by
    intro c hc
    unfold rekeyed at hc
    split at hc <;> exact hc
  have fixed : ∀ c : Concept ι κ τ, moves new refused c = false → rekeyed new refused c = c := by
    intro c hc
    simp [rekeyed, hc]
  obtain ⟨hheld, hmov⟩ := rekeyRound_nil _ _ hround
  have held : ∀ c ∈ rows, eligible ([] : List ι) c = true → moves new refused c = false →
      c.toItem ∈ ((rows.filter (eligible ([] : List ι))).filter
        (fun c => !moves new refused c)).map (·.toItem) := by
    intro c hc he hm
    exact List.mem_map.mpr ⟨c, List.mem_filter.mpr ⟨List.mem_filter.mpr ⟨hc, he⟩, by simp [hm]⟩, rfl⟩
  have moved : ∀ c ∈ rows, eligible ([] : List ι) c = true → moves new refused c = true →
      rekeyed new refused c ∈ ((rows.filter (eligible ([] : List ι))).filter
        (moves new refused)).map (rekeyed new refused) := by
    intro c hc he hm
    exact List.mem_map.mpr ⟨c, List.mem_filter.mpr ⟨List.mem_filter.mpr ⟨hc, he⟩, hm⟩, rfl⟩
  cases hmx : moves new refused x <;> cases hmy : moves new refused y
  · rw [fixed x hmx] at hex hs ⊢
    rw [fixed y hmy] at hey hs ⊢
    exact hstay x (List.mem_filter.mpr ⟨hx, by simp [hmx]⟩) y
      (List.mem_filter.mpr ⟨hy, by simp [hmy]⟩) hex hey hs
  · rw [fixed x hmx] at hex hs
    have := hheld _ (moved y hy (old y hey) hmy) _ (held x hx hex hmx)
    rw [same_symm hs] at this
    cases this
  · rw [fixed y hmy] at hey hs
    have := hheld _ (moved x hx (old x hex) hmx) _ (held y hy hey hmy)
    rw [hs] at this
    cases this
  · exact hmov _ (moved x hx (old x hex) hmx) _ (moved y hy (old y hey) hmy) hs

/-! ## Match or create -/

theorem named_match : Spec.named_match := by
  intro ι κ τ ω _ _ _ ord named row s raw a fresh n h hacc
  simp [matchOrCreate, lookup, h, (accepts_iff ord s.g (rowLeads named s.g row a) a n).mpr hacc]

theorem refused_iff : Spec.refused_iff := by
  intro ι κ τ ω _ _ _ ord named row s raw a t
  unfold lookup
  cases hn : nameOf named raw a with
  | none =>
    constructor
    · intro h
      dsimp only at h
      split at h <;> cases h
    · rintro ⟨n, h, _⟩
      cases h
  | some n =>
    dsimp only
    by_cases hacc : accepts ord s.g (rowLeads named s.g row a) a n = true
    · simp only [hacc, ↓reduceIte]
      constructor
      · intro h; cases h
      · rintro ⟨m, hm, ht, hl, ho, hd, hr⟩
        cases hm
        exfalso
        subst ht
        rcases (accepts_iff ord s.g (rowLeads named s.g row a) a n).mp hacc with h | h | ⟨d, hdg, hdt, hdo⟩ | h
        · rw [hl] at h; cases h
        · exact ho h
        · exact hd d hdg hdt hdo
        · rw [hr] at h; cases h
    · have hf : accepts ord s.g (rowLeads named s.g row a) a n = false := by simpa using hacc
      simp only [hf, Bool.false_eq_true, ↓reduceIte]
      have hno := fun x => hacc ((accepts_iff ord s.g (rowLeads named s.g row a) a n).mpr x)
      constructor
      · intro h
        cases h
        refine ⟨n, rfl, rfl, ?_, fun x => hno (.inr (.inl x)),
          fun d hdg hdt hdo => hno (.inr (.inr (.inl ⟨d, hdg, hdt, hdo⟩))), ?_⟩
        · cases hl : a.kind.isLabel with
          | false => rfl
          | true => exact (hno (.inl hl)).elim
        · cases hr : rowLeads named s.g row a n.target with
          | false => rfl
          | true => exact (hno (.inr (.inr (.inr hr)))).elim
      · rintro ⟨m, hm, ht, _⟩
        cases hm
        rw [ht]

theorem refused_writes_nothing : Spec.refused_writes_nothing := by
  intro ι κ τ ω _ _ _ ord named row s raw a fresh t h
  simp [matchOrCreate, h]

theorem named_answer_stable : Spec.named_answer_stable := by
  intro ι κ τ ω _ _ _ ord named row s s' raw a n hn hg
  have hrow : rowLeads named s.g row a n.target = rowLeads named s'.g row a n.target := by
    cases row with
    | none => rfl
    | some r =>
      have hc : n.target ∈ rowCands s.g r a ↔ n.target ∈ rowCands s'.g r a := by
        simp only [rowCands, List.mem_append, List.mem_map, List.mem_filter]
        refine or_congr ⟨?_, ?_⟩ Iff.rfl
        · rintro ⟨c, ⟨hc, hk⟩, ht⟩
          exact ⟨c, ⟨(hg c ht).mp hc, hk⟩, ht⟩
        · rintro ⟨c, ⟨hc, hk⟩, ht⟩
          exact ⟨c, ⟨(hg c ht).mpr hc, hk⟩, ht⟩
      simp only [rowLeads, hc]
  have hacc : accepts ord s.g (rowLeads named s.g row a) a n =
      accepts ord s'.g (rowLeads named s'.g row a) a n := by
    rw [Bool.eq_iff_iff, accepts_iff, accepts_iff, hrow]
    refine or_congr Iff.rfl (or_congr Iff.rfl (or_congr ⟨?_, ?_⟩ Iff.rfl))
    · rintro ⟨d, hd, ht, ho⟩
      exact ⟨d, (hg d ht).mp hd, ht, ho⟩
    · rintro ⟨d, hd, ht, ho⟩
      exact ⟨d, (hg d ht).mpr hd, ht, ho⟩
  simp only [lookup, hn, hacc]

theorem sentence_fold : Spec.sentence_fold := by
  intro ι κ τ ω _ _ _ ord named row s raw a i hl h
  unfold lookup at h
  cases hn : nameOf named raw a with
  | some n =>
    rw [hn] at h
    dsimp only at h
    split at h
    · rename_i hacc
      cases h
      rcases (accepts_iff ord s.g (rowLeads named s.g row a) a n).mp hacc with h | h | h | h
      · rw [hl] at h; cases h
      · exact .inr ⟨n, rfl, rfl, .inl h⟩
      · exact .inl (by obtain ⟨d, hdg, hdt, hdo⟩ := h; exact ⟨d, hdg, hdt, hdo⟩)
      · exact .inr ⟨n, rfl, rfl, .inr h⟩
    · cases h
  | none =>
    rw [hn] at h
    cases hf : find ord s.call s.g a with
    | none => rw [hf] at h; cases h
    | some c =>
      rw [hf] at h
      cases h
      have hc := find_same ord s.call s.g a c hf
      exact .inl ⟨c, hc.1, rfl, (same_order ord a c.toItem hc.2.2 (.inl hl)).symm⟩

/-- Under `Uniq`, a matchable concept with the text's key and order is what `lookup` answers
when the text reaches no name. -/
theorem lookup_exact {ord : τ → ω} {named : κ → Option (Name ι ω)} {row : Option (Row ι κ)}
    {s : St ι κ τ} {raw : κ}
    {a : Item κ τ} {c : Concept ι κ τ} (hu : Uniq ord s.call s.g)
    (hn : nameOf named raw a = none) (hm : c ∈ s.g)
    (he : eligible s.call c = true) (hk : c.key = a.key)
    (ho : ord c.content = ord a.content) : lookup ord named row s raw a = .matched c.id := by
  have hf := (find_iff ord s.call s.g a c hu).mpr ⟨hm, he, hk, .inl ho⟩
  simp [lookup, hn, hf]

theorem restatement_matches : Spec.restatement_matches := by
  intro ι κ τ ω _ _ _ ord named row s raw a fresh c hu hn hm he hk ho
  simp [matchOrCreate, lookup_exact hu hn hm he hk ho]

theorem created_match_iff : Spec.created_match_iff := by
  intro ι κ τ ω _ _ _ ord named rowA rowB s rawA rawB a b fresh hu hfresh hnamed hl
  have hu' := create_uniq ord named rowA s rawA a fresh hu hfresh
  have hna : named a.key = none := (nameOf_none.mp (lookup_unmatched hl).1).2
  have hstate : (matchOrCreate ord named rowA s rawA a fresh).1 =
      { g := s.g ++ [{ toItem := a, id := fresh }], call := fresh :: s.call } := by
    simp [matchOrCreate, hl]
  rw [hstate] at hu' ⊢
  have hnew : ({ toItem := a, id := fresh } : Concept ι κ τ) ∈
      s.g ++ [{ toItem := a, id := fresh }] :=
    List.mem_append.mpr (.inr (List.mem_singleton.mpr rfl))
  have henew : eligible (fresh :: s.call) ({ toItem := a, id := fresh } : Concept ι κ τ) = true :=
    (eligible_iff _ _).mpr (.inr (List.mem_cons_self ..))
  constructor
  · intro h
    unfold lookup at h
    cases hn : nameOf named rawB b with
    | some n =>
      rw [hn] at h
      dsimp only at h
      split at h
      · cases h
        rcases Option.or_eq_some_iff.mp hn with hn | hn
        · exact absurd rfl (hnamed _ _ hn)
        · exact absurd rfl (hnamed _ _ hn.2)
      · cases h
    | none =>
      rw [hn] at h
      dsimp only at h
      cases hc : find ord (fresh :: s.call) (s.g ++ [{ toItem := a, id := fresh }]) b with
      | none => rw [hc] at h; cases h
      | some c =>
      rw [hc] at h
      have hid : c.id = fresh := by cases h; rfl
      obtain ⟨hm, _, hk, ho⟩ := (find_iff ord _ _ b c hu').mp hc
      have hcx : c = { toItem := a, id := fresh } := by
        rcases List.mem_append.mp hm with hm | hm
        · exact absurd (List.mem_map.mpr ⟨c, hm, hid⟩) hfresh
        · exact List.mem_singleton.mp hm
      subst hcx
      refine ⟨(nameOf_none.mp hn).1, hk, ho.imp id (fun x => ⟨x.2.1, x.1, ?_⟩)⟩
      intro d hd he hdk
      refine x.2.2 d (List.mem_append.mpr (.inl hd)) ?_ hdk
      rw [eligible_iff] at he ⊢
      exact he.imp id (List.mem_cons_of_mem _)
  · rintro ⟨hr, hk, ho⟩
    have hn : nameOf named rawB b = none := nameOf_none.mpr ⟨hr, hk ▸ hna⟩
    by_cases hab : ord a.content = ord b.content
    · exact lookup_exact (c := { toItem := a, id := fresh }) hu' hn hnew henew hk hab
    · obtain ⟨hla, hlb, hno⟩ := ho.resolve_left hab
      have hf := (find_iff ord _ _ b { toItem := a, id := fresh } hu').mpr
        ⟨hnew, henew, hk, .inr ⟨hlb, hla, by
          intro d hd he hdk
          rcases List.mem_append.mp hd with hd | hd
          · refine hno d hd ?_ hdk
            rw [eligible_iff] at he ⊢
            rcases he with he | he
            · exact .inl he
            · rcases List.mem_cons.mp he with he | he
              · exact absurd (List.mem_map.mpr ⟨d, hd, he⟩) hfresh
              · exact .inr he
          · rw [List.mem_singleton.mp hd]
            exact hab⟩⟩
      simp [lookup, hn, hf]

/-! ## How many matches -/

theorem sentence_match_unique : Spec.sentence_match_unique := by
  intro ι κ τ ω _ _ _ ord call g a c d hu ha hc hd hec hed hsc hsd
  have oc := same_order ord a c.toItem hsc (.inl ha)
  have od := same_order ord a d.toItem hsd (.inl ha)
  have kc := ((same_iff ord a c.toItem).mp hsc).1
  have kd := ((same_iff ord a d.toItem).mp hsd).1
  exact hu c hc d hd hec hed
    ((same_iff ord c.toItem d.toItem).mpr ⟨kc.symm.trans kd, .inr (oc.symm.trans od)⟩)

theorem two_matches : Spec.two_matches := by
  intro ι κ τ ω _ _ _ ord call g a c d hu hc hd hec hed hsc hsd hne
  have hc' := (same_iff ord a c.toItem).mp hsc
  have hd' := (same_iff ord a d.toItem).mp hsd
  have hkey : c.key = d.key := hc'.1.symm.trans hd'.1
  have join : (c.kind.isLabel = true ∧ d.kind.isLabel = true) ∨ ord c.content = ord d.content →
      False := fun h => hne (hu c hc d hd hec hed ((same_iff ord c.toItem d.toItem).mpr ⟨hkey, h⟩))
  by_cases oc : ord c.content = ord a.content <;> by_cases od : ord d.content = ord a.content
  · exact (join (.inr (oc.trans od.symm))).elim
  · rcases hd'.2 with hl | ho
    · refine ⟨hl.1, .inr ⟨hl.2, od, oc, ?_⟩⟩
      cases hcl : c.kind.isLabel with
      | false => rfl
      | true => exact (join (.inl ⟨hcl, hl.2⟩)).elim
    · exact absurd ho.symm od
  · rcases hc'.2 with hl | ho
    · refine ⟨hl.1, .inl ⟨hl.2, oc, od, ?_⟩⟩
      cases hdl : d.kind.isLabel with
      | false => rfl
      | true => exact (join (.inl ⟨hl.2, hdl⟩)).elim
    · exact absurd ho.symm oc
  · rcases hc'.2 with hlc | ho
    · rcases hd'.2 with hld | ho
      · exact (join (.inl ⟨hlc.2, hld.2⟩)).elim
      · exact absurd ho.symm od
    · exact absurd ho.symm oc

/-! ## Observations, references, the cross-layer dedupe -/

theorem repeatsObservation_iff : Spec.repeatsObservation_iff := by
  intro ι κ τ ω _ _ _ ord named g raw a
  cases hn : nameOf named raw a with
  | some t =>
    simp only [repeatsObservation, hn, Bool.and_eq_true, decide_eq_true_eq, List.any_eq_true]
    constructor
    · rintro ⟨ha, c, hc, hco, d, hd, hdt, hk⟩
      exact ⟨ha, c, hc, hco, .inr ⟨t, d, hd, rfl, hdt, hk⟩⟩
    · rintro ⟨ha, c, hc, hco, ⟨h, _⟩ | ⟨n, d, hd, hnt, hdt, hk⟩⟩
      · cases h
      · cases hnt
        exact ⟨ha, c, hc, hco, d, hd, hdt, hk⟩
  | none =>
    simp only [repeatsObservation, hn, Bool.and_eq_true, decide_eq_true_eq, List.any_eq_true]
    constructor
    · rintro ⟨ha, c, hc, hco, hs⟩
      have hk := ((same_iff ord a c.toItem).mp hs).1
      have ho := same_order ord a c.toItem hs (.inl (by rw [ha]; rfl))
      exact ⟨ha, c, hc, hco, .inl ⟨trivial, hk.symm, ho.symm⟩⟩
    · rintro ⟨ha, c, hc, hco, ⟨_, hk, ho⟩ | ⟨_, _, _, h, _⟩⟩
      · exact ⟨ha, c, hc, hco, (same_iff ord a c.toItem).mpr ⟨hk.symm, .inr ho.symm⟩⟩
      · cases h

/-- What it is to be a candidate of a content reference. -/
theorem mem_refCands {ord : τ → ω} {g : List (Concept ι κ τ)} {key : κ} {text : τ}
    {c : Concept ι κ τ} :
    c ∈ refCands ord g key text ↔ c ∈ g ∧ eligible ([] : List ι) c = true ∧
      same ord { kind := .entity, key := key, content := text } c.toItem = true := by
  simp [refCands]

theorem ref_two_candidates : Spec.ref_two_candidates := by
  intro ι κ τ ω _ _ _ ord g key text c d hu hc hd hne
  have mc := mem_refCands.mp hc
  have md := mem_refCands.mp hd
  exact (two_matches ord [] g { kind := .entity, key := key, content := text } c d hu
    mc.1 md.1 mc.2.1 md.2.1 mc.2.2 md.2.2 hne).2

/-- A label is not an Observation. -/
theorem label_not_obs {k : Kind} (h : k.isLabel = true) : k ≠ .observation := by
  rintro rfl
  cases h

theorem resolveRef_iff : Spec.resolveRef_iff := by
  intro ι κ τ ω _ _ _ ord g key text i hu hnd
  have el : ∀ d : Concept ι κ τ, eligible ([] : List ι) d = true ↔ d.kind ≠ .observation := by
    intro d
    simp [eligible_iff]
  constructor
  · intro h
    unfold resolveRef at h
    cases hc : refCands ord g key text with
    | nil => rw [hc] at h; cases h
    | cons c cs =>
      cases cs with
      | cons d ds => rw [hc] at h; cases h
      | nil =>
        rw [hc] at h
        cases h
        have only : ∀ d, d ∈ g → d.kind ≠ .observation → d.key = key →
            (d.kind.isLabel = true ∨ ord d.content = ord text) → d = c := by
          intro d hd hobs hk hs
          have : d ∈ refCands ord g key text := mem_refCands.mpr
            ⟨hd, (el d).mpr hobs, (same_iff ord _ _).mpr
              ⟨hk.symm, hs.imp (fun x => ⟨rfl, x⟩) (fun x => x.symm)⟩⟩
          rw [hc] at this
          exact List.mem_singleton.mp this
        have hm := mem_refCands.mp (hc ▸ List.mem_singleton.mpr rfl : c ∈ refCands ord g key text)
        have hs := (same_iff ord _ c.toItem).mp hm.2.2
        refine ⟨c, hm.1, rfl, (el c).mp hm.2.1, hs.1.symm, ?_⟩
        rcases hs.2 with hl | ho
        · exact .inr ⟨hl.2, fun d hd hobs hk ho => only d hd hobs hk (.inr ho)⟩
        · exact .inl ⟨ho.symm, fun d hd hk hl => only d hd (label_not_obs hl) hk (.inl hl)⟩
  · rintro ⟨c, hcg, rfl, hobs, hk, hor⟩
    have hcm : c ∈ refCands ord g key text := mem_refCands.mpr
      ⟨hcg, (el c).mpr hobs, (same_iff ord _ _).mpr
        ⟨hk.symm, hor.elim (fun x => .inr x.1.symm) (fun x => .inl ⟨rfl, x.1⟩)⟩⟩
    have only : ∀ d ∈ refCands ord g key text, d = c := by
      intro d hd
      by_cases hdc : d = c
      · exact hdc
      · have md := mem_refCands.mp hd
        have hdk := ((same_iff ord _ d.toItem).mp md.2.2).1.symm
        rcases ref_two_candidates ord g key text c d hu hcm hd (Ne.symm hdc) with h | h
        · rcases hor with ho | hl
          · exact absurd ho.1 h.2.1
          · exact hl.2 d md.1 ((el d).mp md.2.1) hdk h.2.2.1
        · rcases hor with ho | hl
          · exact ho.2 d md.1 hdk h.1
          · rw [hl.1] at h
            cases h.2.2.2
    have hnd' : (refCands ord g key text).Nodup :=
      (List.Pairwise.of_map (R := (· ≠ ·)) (S := (· ≠ ·)) (fun c : Concept ι κ τ => c.id)
        (fun _ _ h e => h (congrArg _ e)) hnd).sublist
        List.filter_sublist
    have hone : refCands ord g key text = [c] := by
      cases hl : refCands ord g key text with
      | nil => rw [hl] at hcm; cases hcm
      | cons d ds =>
        rw [hl] at only hnd'
        have hd := only d (List.mem_cons_self ..)
        cases ds with
        | nil => rw [hd]
        | cons e es =>
          have he := only e (List.mem_cons_of_mem _ (List.mem_cons_self ..))
          have := (List.nodup_cons.mp hnd').1
          rw [hd, he] at this
          exact absurd (List.mem_cons_self ..) this
    simp [resolveRef, hone]

/-- One placement keeps every group a set of pairwise same concepts. -/
theorem place_same {ord : τ → ω} (c : Item κ τ) :
    ∀ gs : List (List (Item κ τ)),
      (∀ grp ∈ gs, ∀ a ∈ grp, ∀ b ∈ grp, same ord a b = true) →
      ∀ grp ∈ place ord gs c, ∀ a ∈ grp, ∀ b ∈ grp, same ord a b = true
  | [], _ => by
    intro grp hg a ha b hb
    have hgc : grp = [c] := by simpa [place] using hg
    subst hgc
    have hac : a = c := by simpa using ha
    have hbc : b = c := by simpa using hb
    rw [hac, hbc]
    exact same_refl ord c
  | g0 :: rest, h => by
    intro grp hg a ha b hb
    unfold place at hg
    split at hg
    · rename_i hall
      rcases List.mem_cons.mp hg with hg | hg
      · subst hg
        have hall' := List.all_eq_true.mp hall
        rcases List.mem_append.mp ha with ha | ha <;> rcases List.mem_append.mp hb with hb | hb
        · exact h g0 (List.mem_cons.mpr (.inl rfl)) a ha b hb
        · have hbc : b = c := by simpa using hb
          rw [hbc]
          exact same_symm (hall' a ha)
        · have hac : a = c := by simpa using ha
          rw [hac]
          exact hall' b hb
        · have hac : a = c := by simpa using ha
          have hbc : b = c := by simpa using hb
          rw [hac, hbc]
          exact same_refl ord c
      · exact h grp (List.mem_cons.mpr (.inr hg)) a ha b hb
    · rcases List.mem_cons.mp hg with hg | hg
      · subst hg
        exact h _ (List.mem_cons.mpr (.inl rfl)) a ha b hb
      · exact place_same c rest (fun g' hg' => h g' (List.mem_cons.mpr (.inr hg'))) grp hg a ha b hb

/-- A walk from groups of pairwise same concepts ends in such groups. -/
theorem foldl_place_same {ord : τ → ω} :
    ∀ (hits : List (Item κ τ)) (gs : List (List (Item κ τ))),
      (∀ grp ∈ gs, ∀ a ∈ grp, ∀ b ∈ grp, same ord a b = true) →
      ∀ grp ∈ hits.foldl (place ord) gs, ∀ a ∈ grp, ∀ b ∈ grp, same ord a b = true
  | [], _, h => h
  | c :: cs, gs, h => foldl_place_same cs (place ord gs c) (place_same c gs h)

theorem dedupe_same : Spec.dedupe_same := by
  intro κ τ ω _ _ ord hits
  exact foldl_place_same hits [] (fun grp hg => by cases hg)

/-- A hit some group takes adds no group. -/
theorem place_length {ord : τ → ω} (c : Item κ τ) :
    ∀ gs : List (List (Item κ τ)), (∃ grp ∈ gs, ∀ m ∈ grp, same ord c m = true) →
      (place ord gs c).length = gs.length
  | [], h => by
    obtain ⟨_, hg, _⟩ := h
    cases hg
  | g0 :: rest, h => by
    unfold place
    split
    · rfl
    · rename_i hall
      obtain ⟨grp, hg, hm⟩ := h
      rcases List.mem_cons.mp hg with hg | hg
      · subst hg
        exact absurd (List.all_eq_true.mpr hm) hall
      · simp [place_length c rest ⟨grp, hg, hm⟩]

theorem dedupe_joins : Spec.dedupe_joins := by
  intro κ τ ω _ _ ord hits c h
  unfold dedupe at h ⊢
  rw [List.foldl_append]
  exact place_length c _ h

/-! ## The order sequence -/

/-- Without an `A` after the first word, the words kept for order are the non-stopwords. -/
theorem keepOrder_eq_filter (stop : Token → Bool) :
    ∀ l : List Token, (∀ t ∈ l.tail, t ≠ ['A']) →
      keepOrder stop l = (l.map lower).filter (fun t => !stop t)
  | [], _ => rfl
  | w :: ws, h => by
    have hws : ws.filter (fun t => !stop (lower t) || t == ['A']) =
        ws.filter (fun t => !stop (lower t)) := by
      apply List.filter_congr
      intro t ht
      have : (t == ['A']) = false := by simpa using h t ht
      rw [this, Bool.or_false]
    simp only [keepOrder, hws, ← List.filter_append, List.filter_map]
    rfl

theorem orderF_eq_tokensF : Spec.orderF_eq_tokensF := by
  intro stop stem s h
  unfold orderF
  rw [keepOrder_eq_filter stop (written s) h]
  rfl

end Lambo.Statement

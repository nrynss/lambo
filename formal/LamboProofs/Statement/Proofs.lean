/- Proofs of `Statement/Spec.lean`. -/

import LamboProofs.Statement.Spec

namespace Lambo.Statement

open Lambo.Canonical (Text Token joinSp isSep Good NoSep canonicalKeyF stemOrKeep dropEmpty)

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

/-! ## Planned: a write matches one concept or is refused (#402, #403) -/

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

theorem match_never_moves : Spec.match_never_moves := by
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

theorem ambiguous_iff : Spec.ambiguous_iff := by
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

theorem sentence_own_order : Spec.sentence_own_order := by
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

theorem nameOrder_iff : Spec.nameOrder_iff := by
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

theorem refusal_writes_nothing : Spec.refusal_writes_nothing := by
  intro ι κ τ ω _ _ _ ord named s raw a fresh h
  rcases h with ⟨t, h⟩ | ⟨ids, h⟩ <;> simp [writeText, h]

theorem planned_only_refuses : Spec.planned_only_refuses := by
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

/-! ## Planned: the stored key of an action (#385) -/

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

theorem actionKey_iff : Spec.actionKey_iff := by
  intro stop stem syn syn' s t hn
  constructor
  · exact actionKey_inj (canonicalKeyF_noTab hn.1 syn s) (canonicalKeyF_noTab hn.1 syn' t)
      (orderF_good hn s) (orderF_good hn t)
  · rintro ⟨h1, h2⟩
    rw [h1, h2]

theorem actionKey_apart : Spec.actionKey_apart := by
  intro stop stem syn key s rest order hn
  constructor
  · intro h
    exact canonicalKeyF_noTab hn syn s (h ▸ by simp [actionKey])
  · intro h
    simp [actionKey, actionPrefix, scopedPrefix] at h

theorem write_keyOk : Spec.write_keyOk := by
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

theorem ofRow_toRow : Spec.ofRow_toRow := by
  intro ι τ ord c h
  obtain ⟨⟨kind, key, content⟩, id⟩ := c
  unfold KeyOk at h
  by_cases hk : kind = .action
  · subst hk
    exact ofRow_action rfl (readKey_actionKey (ord content) (by simpa using h))
  · simp only [hk, ↓reduceIte] at h
    simp only [toRow, hk, ↓reduceIte]
    exact ofRow_plain h

theorem toRow_actionRowsOk : Spec.toRow_actionRowsOk := by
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

theorem index_of_load : Spec.index_of_load := by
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

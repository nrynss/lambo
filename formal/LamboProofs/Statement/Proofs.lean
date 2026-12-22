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
    · refine .inr ⟨ha, hall c0 hm hp.1, ?_⟩
      intro d hd he hk hod
      have hdc : d = c0 := hu d hd c0 hm he hp.1
        ((same_iff ord d.toItem c0.toItem).mpr
          ⟨hk.trans hp.2.symm, .inl ⟨hall d hd he, hall c0 hm hp.1⟩⟩)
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

theorem create_uniq : Spec.create_uniq := by
  intro ι κ τ ω _ _ _ ord named s a fresh hu hfresh
  unfold matchOrCreate
  cases hl : lookup ord named s a with
  | some i => exact hu
  | none =>
    have hfind : find ord s.call s.g a = none := by
      unfold lookup at hl
      cases hn : named a.key with
      | some t => rw [hn] at hl; cases hl
      | none =>
        rw [hn] at hl
        cases hf : find ord s.call s.g a with
        | none => rfl
        | some c => rw [hf] at hl; cases hl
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

theorem rekey_uniq : Spec.rekey_uniq := by
  intro ι κ τ ω _ _ _ ord pre post c k hu hfree x hx y hy hex hey hs
  have old : ∀ z, z ∈ pre ++ post → z ∈ pre ++ c :: post := by
    intro z hz
    rcases List.mem_append.mp hz with hz | hz
    · exact List.mem_append.mpr (.inl hz)
    · exact List.mem_append.mpr (.inr (List.mem_cons.mpr (.inr hz)))
  have split : ∀ z, z ∈ pre ++ { c with key := k } :: post →
      z = { c with key := k } ∨ z ∈ pre ++ post := by
    intro z hz
    rcases List.mem_append.mp hz with hz | hz
    · exact .inr (List.mem_append.mpr (.inl hz))
    · rcases List.mem_cons.mp hz with hz | hz
      · exact .inl hz
      · exact .inr (List.mem_append.mpr (.inr hz))
  have clash : ∀ z, z ∈ pre ++ post → eligible ([] : List ι) z = true →
      eligible ([] : List ι) ({ c with key := k } : Concept ι κ τ) = true →
      same ord ({ c with key := k } : Concept ι κ τ).toItem z.toItem = true → False := by
    intro z hz hez hec hsame
    rcases hfree with hobs | hfree
    · rw [eligible_iff] at hec
      rcases hec with hec | hec
      · exact hec hobs
      · cases hec
    · have := hfree z hz hez
      rw [this] at hsame
      cases hsame
  rcases split x hx with hx | hx <;> rcases split y hy with hy | hy
  · rw [hx, hy]
  · subst hx
    exact (clash y hy hey hex hs).elim
  · subst hy
    exact (clash x hx hex hey (same_symm hs)).elim
  · exact hu x (old x hx) y (old y hy) hex hey hs

/-! ## Match or create -/

theorem named_match : Spec.named_match := by
  intro ι κ τ ω _ _ _ ord named s a fresh t h
  simp [matchOrCreate, lookup, h]

/-- Under `Uniq`, a matchable concept with the text's key and order is what `lookup` answers
when no name holds the key. -/
theorem lookup_exact {ord : τ → ω} {named : κ → Option ι} {s : St ι κ τ} {a : Item κ τ}
    {c : Concept ι κ τ} (hu : Uniq ord s.call s.g) (hn : named a.key = none) (hm : c ∈ s.g)
    (he : eligible s.call c = true) (hk : c.key = a.key)
    (ho : ord c.content = ord a.content) : lookup ord named s a = some c.id := by
  have hf := (find_iff ord s.call s.g a c hu).mpr ⟨hm, he, hk, .inl ho⟩
  simp [lookup, hn, hf]

theorem restatement_matches : Spec.restatement_matches := by
  intro ι κ τ ω _ _ _ ord named s a fresh c hu hn hm he hk ho
  simp [matchOrCreate, lookup_exact hu hn hm he hk ho]

theorem created_then_matched : Spec.created_then_matched := by
  intro ι κ τ ω _ _ _ ord named s a b fresh hu hfresh hl hk ho
  have hu' := create_uniq ord named s a fresh hu hfresh
  have hn : named b.key = none := by
    rw [hk]
    unfold lookup at hl
    cases hna : named a.key with
    | none => rfl
    | some t => rw [hna] at hl; cases hl
  have hstate : (matchOrCreate ord named s a fresh).1 =
      { g := s.g ++ [{ toItem := a, id := fresh }], call := fresh :: s.call } := by
    simp [matchOrCreate, hl]
  rw [hstate] at hu' ⊢
  exact lookup_exact (c := { toItem := a, id := fresh }) hu' hn
    (List.mem_append.mpr (.inr (List.mem_singleton.mpr rfl)))
    ((eligible_iff _ _).mpr (.inr (List.mem_cons.mpr (.inl rfl)))) hk.symm ho.symm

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
  intro ι κ τ ω _ _ _ ord g a
  simp only [repeatsObservation, Bool.and_eq_true, decide_eq_true_eq, List.any_eq_true]
  constructor
  · rintro ⟨ha, c, hc, hco, hs⟩
    have hk := ((same_iff ord a c.toItem).mp hs).1
    have ho := same_order ord a c.toItem hs (.inl (by rw [ha]; rfl))
    exact ⟨ha, c, hc, hco, hk.symm, ho.symm⟩
  · rintro ⟨ha, c, hc, hco, hk, ho⟩
    exact ⟨ha, c, hc, hco, (same_iff ord a c.toItem).mpr ⟨hk.symm, .inr ho.symm⟩⟩

/-- What it is to be a candidate of a content reference. -/
theorem mem_refCands {ord : τ → ω} {g : List (Concept ι κ τ)} {key : κ} {text : τ}
    {c : Concept ι κ τ} (h : c ∈ refCands ord g key text) :
    c ∈ g ∧ eligible ([] : List ι) c = true ∧
      same ord { kind := .entity, key := key, content := text } c.toItem = true := by
  have h' := List.mem_filter.mp h
  rw [Bool.and_eq_true] at h'
  exact ⟨h'.1, h'.2.1, h'.2.2⟩

theorem resolveRef_sound : Spec.resolveRef_sound := by
  intro ι κ τ ω _ _ _ ord g key text i h
  unfold resolveRef at h
  cases hc : refCands ord g key text with
  | nil => rw [hc] at h; cases h
  | cons c cs =>
    cases cs with
    | cons d ds => rw [hc] at h; cases h
    | nil =>
      rw [hc] at h
      cases h
      have hm := mem_refCands (hc ▸ List.mem_singleton.mpr rfl : c ∈ refCands ord g key text)
      have hs := (same_iff ord _ c.toItem).mp hm.2.2
      have hobs : c.kind ≠ .observation := by
        rcases (eligible_iff _ c).mp hm.2.1 with h | h
        · exact h
        · cases h
      exact ⟨c, hm.1, rfl, hobs, hs.1.symm, hs.2.imp (fun x => x.2) (fun x => x.symm)⟩

theorem ref_two_candidates : Spec.ref_two_candidates := by
  intro ι κ τ ω _ _ _ ord g key text c d hu hc hd hne
  have mc := mem_refCands hc
  have md := mem_refCands hd
  exact (two_matches ord [] g { kind := .entity, key := key, content := text } c d hu
    mc.1 md.1 mc.2.1 md.2.1 mc.2.2 md.2.2 hne).2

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

/-! ## The order sequence -/

/-- Without an `a` after the first word, the words kept for order are the non-stopwords. -/
theorem keepOrder_eq_filter (stop : Token → Bool) :
    ∀ l : List Token, (∀ t ∈ l.tail, t ≠ ['a']) → keepOrder stop l = l.filter (fun t => !stop t)
  | [], _ => rfl
  | w :: ws, h => by
    have hws : ws.filter (fun t => !stop t || t == ['a']) = ws.filter (fun t => !stop t) := by
      apply List.filter_congr
      intro t ht
      have : (t == ['a']) = false := by simpa using h t ht
      rw [this, Bool.or_false]
    cases hw : stop w <;> simp [keepOrder, hw, hws]

theorem orderF_eq_tokensF : Spec.orderF_eq_tokensF := by
  intro stop stem s h
  unfold orderF
  rw [keepOrder_eq_filter stop (lowered s) h]
  rfl

end Lambo.Statement

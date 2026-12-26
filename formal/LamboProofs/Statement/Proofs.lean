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

/-! ## The match of one text -/

theorem mem_cands {ord : τ → ω} {call : List ι} {g : List (Concept ι κ τ)} {a : Item κ τ}
    {c : Concept ι κ τ} :
    c ∈ cands ord call g a ↔ c ∈ g ∧ eligible call c = true ∧ same ord a c.toItem = true := by
  simp [cands]

/-- With no candidate, no matchable concept is the same concept as the text. -/
theorem cands_nil {ord : τ → ω} {call : List ι} {g : List (Concept ι κ τ)} {a : Item κ τ}
    (h : cands ord call g a = []) :
    ∀ d ∈ g, eligible call d = true → same ord a d.toItem = false := by
  intro d hd he
  cases hs : same ord a d.toItem with
  | false => rfl
  | true =>
    have := mem_cands.mpr ⟨hd, he, hs⟩
    rw [h] at this
    cases this

/-- Distinct ids leave no candidate listed twice. -/
theorem cands_nodup {g : List (Concept ι κ τ)} (ord : τ → ω) (call : List ι) (a : Item κ τ)
    (h : (g.map (·.id)).Nodup) : (cands ord call g a).Nodup :=
  (List.Pairwise.of_map (R := (· ≠ ·)) (S := (· ≠ ·)) (fun c : Concept ι κ τ => c.id)
    (fun _ _ h e => h (congrArg _ e)) h).sublist List.filter_sublist

theorem matchText_unmatched {ord : τ → ω} {call : List ι} {g : List (Concept ι κ τ)}
    {a : Item κ τ} : matchText ord call g a = .unmatched ↔ cands ord call g a = [] := by
  unfold matchText
  cases h : cands ord call g a with
  | nil => simp
  | cons c cs => cases cs <;> simp

theorem matchText_matched {ord : τ → ω} {call : List ι} {g : List (Concept ι κ τ)}
    {a : Item κ τ} {i : ι} :
    matchText ord call g a = .matched i ↔ ∃ c, cands ord call g a = [c] ∧ c.id = i := by
  unfold matchText
  cases h : cands ord call g a with
  | nil => simp
  | cons c cs => cases cs <;> simp

theorem matchText_ambiguous {ord : τ → ω} {call : List ι} {g : List (Concept ι κ τ)}
    {a : Item κ τ} {ids : List ι} :
    matchText ord call g a = .ambiguous ids ↔
      ∃ c d cs, cands ord call g a = c :: d :: cs ∧ ids = (c :: d :: cs).map (·.id) := by
  unfold matchText
  cases h : cands ord call g a with
  | nil => simp
  | cons c cs =>
    cases cs with
    | nil => simp
    | cons d ds =>
      constructor
      · intro h
        cases h
        exact ⟨c, d, ds, rfl, rfl⟩
      · rintro ⟨_, _, _, h, hi⟩
        cases h
        rw [hi]

/-- A candidate is what the text is matched to, or is listed in the refusal. -/
theorem matchText_of_mem {ord : τ → ω} {call : List ι} {g : List (Concept ι κ τ)}
    {a : Item κ τ} {c : Concept ι κ τ} (h : c ∈ cands ord call g a) :
    matchText ord call g a = .matched c.id ∨
      ∃ ids, matchText ord call g a = .ambiguous ids ∧ c.id ∈ ids := by
  cases hl : cands ord call g a with
  | nil => rw [hl] at h; cases h
  | cons d ds =>
    cases ds with
    | nil =>
      rw [hl] at h
      exact .inl (matchText_matched.mpr ⟨d, hl, by rw [List.mem_singleton.mp h]⟩)
    | cons e es =>
      refine .inr ⟨_, matchText_ambiguous.mpr ⟨d, e, es, hl, rfl⟩, ?_⟩
      rw [← hl]
      exact List.mem_map.mpr ⟨c, h, rfl⟩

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

omit [DecidableEq ι] [DecidableEq κ] in
/-- A text reaches no name exactly when no name holds either of its keys. -/
theorem nameOf_none {named : κ → Option (Name ι)} {raw : κ} {a : Item κ τ} :
    nameOf named raw a = none ↔ named raw = none ∧ named a.key = none := by
  simp [nameOf]

omit [DecidableEq κ] in
/-- The acceptance rule of a durable name, spelled out. -/
theorem accepts_iff (ord : τ → ω) (g : List (Concept ι κ τ)) (a : Item κ τ) (n : Name ι) :
    accepts ord g a n = true ↔
      a.kind.isLabel = true ∨ ∃ d ∈ g, d.id = n.target ∧ ord d.content = ord a.content := by
  simp [accepts]

/-- A text that reaches no name is answered by the match alone. -/
theorem lookup_noName {ord : τ → ω} {named : κ → Option (Name ι)} {s : St ι κ τ} {raw : κ} {a : Item κ τ} (hn : nameOf named raw a = none) :
    lookup ord named s raw a = matchText ord s.call s.g a := by
  simp [lookup, hn]

/-- When `lookup` matches nothing, the text reaches no name and has no candidate. -/
theorem lookup_unmatched {ord : τ → ω} {named : κ → Option (Name ι)} {s : St ι κ τ} {raw : κ} {a : Item κ τ} (h : lookup ord named s raw a = .unmatched) :
    nameOf named raw a = none ∧ cands ord s.call s.g a = [] := by
  cases hn : nameOf named raw a with
  | some n =>
    unfold lookup at h
    rw [hn] at h
    dsimp only at h
    split at h <;> cases h
  | none =>
    rw [lookup_noName hn] at h
    exact ⟨rfl, matchText_unmatched.mp h⟩

/-- `lookup` is ambiguous exactly when the text reaches no name and has two candidates or more,
and lists them all. -/
theorem lookup_ambiguous {ord : τ → ω} {named : κ → Option (Name ι)} {s : St ι κ τ} {raw : κ} {a : Item κ τ} {ids : List ι} :
    lookup ord named s raw a = .ambiguous ids ↔
      nameOf named raw a = none ∧ ∃ c d cs, cands ord s.call s.g a = c :: d :: cs ∧
        ids = (c :: d :: cs).map (·.id) := by
  cases hn : nameOf named raw a with
  | some n =>
    constructor
    · intro h
      unfold lookup at h
      rw [hn] at h
      dsimp only at h
      split at h <;> cases h
    · rintro ⟨h, _⟩
      cases h
  | none =>
    rw [lookup_noName hn, matchText_ambiguous]
    simp

theorem create_uniq : Spec.create_uniq := by
  intro ι κ τ ω _ _ _ ord named s raw a fresh hu hfresh
  unfold matchOrCreate
  cases hl : lookup ord named s raw a with
  | matched i => exact hu
  | refused t => exact hu
  | ambiguous ids => exact hu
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
    have := cands_nil hfind d hd (down d hd he)
    rw [this] at hs
    cases hs

theorem create_names_ok : Spec.create_names_ok := by
  intro ι κ τ ω _ _ _ ord named s raw a fresh hok
  unfold matchOrCreate
  cases hl : lookup ord named s raw a with
  | matched i => exact hok
  | refused t => exact hok
  | ambiguous ids => exact hok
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

/-! ## Match or create -/

theorem named_match : Spec.named_match := by
  intro ι κ τ ω _ _ _ ord named s raw a fresh n h hacc
  simp [matchOrCreate, lookup, h, (accepts_iff ord s.g a n).mpr hacc]

theorem refused_iff : Spec.refused_iff := by
  intro ι κ τ ω _ _ _ ord named s raw a t
  unfold lookup
  cases hn : nameOf named raw a with
  | none =>
    dsimp only
    constructor
    · intro h
      unfold matchText at h
      split at h <;> cases h
    · rintro ⟨n, h, _⟩; cases h
  | some n =>
    dsimp only
    by_cases hacc : accepts ord s.g a n = true
    · simp only [hacc, ↓reduceIte]
      constructor
      · intro h; cases h
      · rintro ⟨m, hm, ht, hl, hd⟩
        cases hm
        rcases (accepts_iff ord s.g a n).mp hacc with h | ⟨d, hdg, hdt, hdo⟩
        · rw [hl] at h; cases h
        · exact absurd hdo (hd d hdg (hdt.trans ht))
    · have hno := fun x => hacc ((accepts_iff ord s.g a n).mpr x)
      simp only [hacc, Bool.false_eq_true, ↓reduceIte]
      constructor
      · intro h
        cases h
        exact ⟨n, rfl, rfl, by simpa using fun h => hno (.inl h),
          fun d hdg hdt hdo => hno (.inr ⟨d, hdg, hdt, hdo⟩)⟩
      · rintro ⟨m, hm, ht, _⟩
        cases hm
        rw [ht]

theorem refused_writes_nothing : Spec.refused_writes_nothing := by
  intro ι κ τ ω _ _ _ ord named s raw a fresh h
  rcases h with ⟨t, h⟩ | ⟨ids, h⟩ <;> simp [matchOrCreate, h]

theorem named_answer_stable : Spec.named_answer_stable := by
  intro ι κ τ ω _ _ _ ord named s s' raw a n hn hg
  have hacc : accepts ord s.g a n = accepts ord s'.g a n := by
    rw [Bool.eq_iff_iff, accepts_iff, accepts_iff]
    refine or_congr Iff.rfl ⟨?_, ?_⟩
    · rintro ⟨d, hd, ht, ho⟩
      exact ⟨d, (hg d ht).mp hd, ht, ho⟩
    · rintro ⟨d, hd, ht, ho⟩
      exact ⟨d, (hg d ht).mpr hd, ht, ho⟩
  simp only [lookup, hn, hacc]

theorem sentence_match_order : Spec.sentence_match_order := by
  intro ι κ τ ω _ _ _ ord named s raw a i hl h
  cases hn : nameOf named raw a with
  | some n =>
    unfold lookup at h
    rw [hn] at h
    dsimp only at h
    split at h
    · rename_i hacc
      cases h
      rcases (accepts_iff ord s.g a n).mp hacc with h | h
      · rw [hl] at h; cases h
      · exact h
    · cases h
  | none =>
    rw [lookup_noName hn] at h
    obtain ⟨c, hc, hi⟩ := matchText_matched.mp h
    have hm := mem_cands.mp (hc ▸ List.mem_singleton.mpr rfl : c ∈ cands ord s.call s.g a)
    exact ⟨c, hm.1, hi, (same_order ord a c.toItem hm.2.2 (.inl hl)).symm⟩

theorem matched_iff : Spec.matched_iff := by
  intro ι κ τ ω _ _ _ ord named s raw a i hnd hn
  rw [lookup_noName hn, matchText_matched]
  constructor
  · rintro ⟨c, hc, hi⟩
    have hm := mem_cands.mp (hc ▸ List.mem_singleton.mpr rfl : c ∈ cands ord s.call s.g a)
    refine ⟨c, hm.1, hi, hm.2.1, hm.2.2, ?_⟩
    intro d hd he hs
    have := mem_cands.mpr ⟨hd, he, hs⟩
    rw [hc] at this
    exact List.mem_singleton.mp this
  · rintro ⟨c, hc, hi, he, hs, hall⟩
    refine ⟨c, ?_, hi⟩
    have hnd' := cands_nodup ord s.call a hnd
    have hmem : c ∈ cands ord s.call s.g a := mem_cands.mpr ⟨hc, he, hs⟩
    have hall' : ∀ d ∈ cands ord s.call s.g a, d = c := fun d hd =>
      hall d (mem_cands.mp hd).1 (mem_cands.mp hd).2.1 (mem_cands.mp hd).2.2
    cases hl : cands ord s.call s.g a with
    | nil => rw [hl] at hmem; cases hmem
    | cons x xs =>
      rw [hl] at hnd' hall'
      cases xs with
      | nil => rw [hall' x (by simp)]
      | cons y ys =>
        exfalso
        have hx := hall' x (by simp)
        have hy := hall' y (by simp)
        exact (List.nodup_cons.mp hnd').1 (by rw [hx, hy]; simp)

theorem label_match_by_key : Spec.label_match_by_key := by
  intro ι κ τ ω _ _ _ ord named s raw a c hu hnd hn hall ha hc he hk
  refine (matched_iff ord named s raw a c.id hnd hn).mpr
    ⟨c, hc, rfl, he, (same_iff ord a c.toItem).mpr ⟨hk.symm, .inl ⟨ha, hall c hc he hk⟩⟩, ?_⟩
  intro d hd hed hsd
  have hdk := ((same_iff ord a d.toItem).mp hsd).1.symm
  exact hu d hd c hc hed he ((same_iff ord d.toItem c.toItem).mpr
    ⟨hdk.trans hk.symm, .inl ⟨hall d hd hed hdk, hall c hc he hk⟩⟩)

theorem restatement_matches : Spec.restatement_matches := by
  intro ι κ τ ω _ _ _ ord named s raw a fresh c hu hnd hn hm he hk ho hlab
  have hl : lookup ord named s raw a = .matched c.id := by
    refine (matched_iff ord named s raw a c.id hnd hn).mpr
      ⟨c, hm, rfl, he, (same_iff ord a c.toItem).mpr ⟨hk.symm, .inr ho.symm⟩, ?_⟩
    intro d hd hed hsd
    have hsd' := (same_iff ord a d.toItem).mp hsd
    have hod : ord d.content = ord a.content := by
      rcases hsd'.2 with hl | hod
      · exact hlab hl.1 d hd hed hsd'.1.symm hl.2
      · exact hod.symm
    exact hu d hd c hm hed he ((same_iff ord d.toItem c.toItem).mpr
      ⟨hsd'.1.symm.trans hk.symm, .inr (hod.trans ho.symm)⟩)
  simp [matchOrCreate, hl]

theorem created_match_iff : Spec.created_match_iff := by
  intro ι κ τ ω _ _ _ ord named s rawA rawB a b fresh hnd hfresh hnamed hl
  have hna : named a.key = none := (nameOf_none.mp (lookup_unmatched hl).1).2
  have hstate : (matchOrCreate ord named s rawA a fresh).1 =
      { g := s.g ++ [{ toItem := a, id := fresh }], call := fresh :: s.call } := by
    simp [matchOrCreate, hl]
  rw [hstate]
  have hnd' : ((s.g ++ [({ toItem := a, id := fresh } : Concept ι κ τ)]).map (·.id)).Nodup := by
    rw [List.map_append, List.nodup_append]
    refine ⟨hnd, by simp, ?_⟩
    intro x hx y hy
    rw [List.map_singleton, List.mem_singleton] at hy
    rintro rfl
    have hxf : x = fresh := hy
    exact hfresh (hxf ▸ hx)
  have hnew : ({ toItem := a, id := fresh } : Concept ι κ τ) ∈
      s.g ++ [{ toItem := a, id := fresh }] :=
    List.mem_append.mpr (.inr (List.mem_singleton.mpr rfl))
  have henew : eligible (fresh :: s.call) ({ toItem := a, id := fresh } : Concept ι κ τ) = true :=
    (eligible_iff _ _).mpr (.inr (List.mem_cons_self ..))
  have down : ∀ z ∈ s.g, eligible (fresh :: s.call) z = true → eligible s.call z = true := by
    intro z hz he
    rw [eligible_iff] at he ⊢
    rcases he with he | he
    · exact .inl he
    · rcases List.mem_cons.mp he with he | he
      · exact absurd (List.mem_map.mpr ⟨z, hz, he⟩) hfresh
      · exact .inr he
  constructor
  · intro h
    cases hn : nameOf named rawB b with
    | some n =>
      unfold lookup at h
      rw [hn] at h
      dsimp only at h
      split at h
      · cases h
        rcases Option.or_eq_some_iff.mp hn with hn | hn
        · exact absurd rfl (hnamed _ _ hn)
        · exact absurd rfl (hnamed _ _ hn.2)
      · cases h
    | none =>
      obtain ⟨c, hm, hid, _, hsame, hall⟩ :=
        (matched_iff ord named _ rawB b fresh hnd' hn).mp h
      have hcx : c = { toItem := a, id := fresh } := by
        rcases List.mem_append.mp hm with hm | hm
        · exact absurd (List.mem_map.mpr ⟨c, hm, hid⟩) hfresh
        · exact List.mem_singleton.mp hm
      subst hcx
      refine ⟨(nameOf_none.mp hn).1, hsame, ?_⟩
      intro d hd he
      cases hs : same ord b d.toItem with
      | false => rfl
      | true =>
        exfalso
        have hdx := hall d (List.mem_append.mpr (.inl hd))
          ((eligible_iff _ _).mpr (((eligible_iff _ _).mp he).imp id (List.mem_cons_of_mem _))) hs
        exact hfresh (List.mem_map.mpr ⟨d, hd, by rw [hdx]⟩)
  · rintro ⟨hr, hsame, hno⟩
    have hk := ((same_iff ord b a).mp hsame).1
    have hn : nameOf named rawB b = none := nameOf_none.mpr ⟨hr, hk ▸ hna⟩
    refine (matched_iff ord named _ rawB b fresh hnd' hn).mpr
      ⟨_, hnew, rfl, henew, hsame, ?_⟩
    intro d hd he hs
    rcases List.mem_append.mp hd with hd | hd
    · rw [hno d hd (down d hd he)] at hs
      cases hs
    · exact List.mem_singleton.mp hd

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

theorem label_ambiguous_iff : Spec.label_ambiguous_iff := by
  intro ι κ τ ω _ _ _ ord named s raw a hu hnd
  have hnd' := cands_nodup ord s.call a hnd
  refine ⟨⟨?_, ?_⟩, ?_⟩
  · rintro ⟨ids, h⟩
    obtain ⟨hn, c, d, cs, hl, _⟩ := lookup_ambiguous.mp h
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
      | cons y ys => exact ⟨_, lookup_ambiguous.mpr ⟨hn, x, y, ys, hl, rfl⟩⟩
  · intro ids h c d hcl
    obtain ⟨_, x, y, zs, hl, hi⟩ := lookup_ambiguous.mp h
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

theorem match_stays : Spec.match_stays := by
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
    unfold lookup at h ⊢
    rw [hn] at h
    rw [hn']
    dsimp only at h ⊢
    split at h
    · rename_i hacc
      cases h
      have : accepts ord s'.g a n = true := by
        rw [accepts_iff] at hacc ⊢
        exact hacc.imp id (fun ⟨d, hd, ht⟩ => ⟨d, hg d hd, ht⟩)
      simp [this]
    · cases h
  | none =>
    rw [lookup_noName hn] at h
    obtain ⟨c, hc, hi⟩ := matchText_matched.mp h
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
      have : accepts ord s'.g a n = true := by
        rw [accepts_iff]
        rcases hsame.2 with hl | ho
        · exact .inl hl.1
        · exact .inr ⟨c, hg c hcm.1, ht, ho.symm⟩
      simp [lookup, hn', this, ← ht, hi]
    | none =>
      rw [lookup_noName hn', ← hi]
      exact matchText_of_mem (mem_cands.mpr ⟨hg c hcm.1, he, hcm.2.2⟩)

/-! ## Demote -/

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

theorem demote_refused_unchanged : Spec.demote_refused_unchanged := by
  intro ι κ τ ω _ _ ord named g ss h
  unfold demote at h ⊢
  cases hp : demotePlan ord named g ss with
  | none => rfl
  | some qs => simp [hp] at h

theorem demote_refused_iff : Spec.demote_refused_iff := by
  intro ι κ τ ω _ _ ord named g ss hobs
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

theorem demote_ids : Spec.demote_ids := by
  intro ι κ τ ω _ _ ord named g g' ss ids hobs h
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
/-- The plan of a chunk no name touches: every sentence is new. -/
theorem demotePlan_unnamed {ord : τ → ω} {named : κ → Option (Name ι)}
    {g : List (Concept ι κ τ)} :
    ∀ ss : List (Item κ τ × ι), (∀ p ∈ ss, named p.1.key = none) →
      demotePlan ord named g ss = some (ss.map (fun p => .new p.1 p.2))
  | [], _ => rfl
  | p :: rest, h => by
    simp [demotePlan, demoteOne, h p (List.mem_cons_self ..),
      demotePlan_unnamed rest (fun q hq => h q (List.mem_cons_of_mem _ hq))]

theorem demote_unnamed_stored : Spec.demote_unnamed_stored := by
  intro ι κ τ ω _ _ ord named g ss h
  have stored : ∀ ss : List (Item κ τ × ι),
      (ss.map (fun p => (.new p.1 p.2 : Piece ι κ τ))).filterMap Piece.stored =
        ss.map (fun p => ({ toItem := p.1, id := p.2 } : Concept ι κ τ)) := by
    intro ss
    induction ss with
    | nil => rfl
    | cons p rest ih => simp [Piece.stored, ih]
  simp only [demote, demotePlan_unnamed ss h, stored, List.map_map]
  rfl

theorem demote_names_ok : Spec.demote_names_ok := by
  intro ι κ τ ω _ _ ord named g ss h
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

theorem demote_load_ok : Spec.demote_load_ok := by
  intro ι κ τ ω _ _ _ ord named g ss hobs h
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

/-! ## The stored key of an action (#385) -/

section ActionKey

open Lambo.Canonical (joinSp isSep Good NoSep canonicalKeyF stemOrKeep dropEmpty)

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

end ActionKey

section OuterMarks

open Lambo.Canonical (isWs isSep trim trimEnd tokensF keyF idShaped NoSep ws_sep tokens_trim)

/-! ## The outside marks (#374): trimming whitespace -/

theorem written_append_sep {c : Char} (hc : isSep c = true) (X Y : Text) :
    written (X ++ c :: Y) = written X ++ written Y := by
  simp [written, Lambo.Canonical.camel_append_sep hc, Lambo.Canonical.words_append_sep hc]

theorem written_all_sep : ∀ s : Text, (∀ c ∈ s, isSep c = true) → written s = []
  | [], _ => rfl
  | c :: cs, h => by
    have := written_append_sep (h c (by simp)) [] cs
    simp only [List.nil_append] at this
    rw [this, written_all_sep cs (fun d hd => h d (by simp [hd]))]
    rfl

theorem written_dropWhile : ∀ s : Text, written (s.dropWhile isWs) = written s
  | [] => rfl
  | c :: cs => by
    by_cases h : isWs c = true
    · have := written_append_sep (ws_sep h) [] cs
      simp only [List.nil_append] at this
      simp only [List.dropWhile, h]
      rw [this, written_dropWhile cs]
      rfl
    · simp [List.dropWhile, h]

theorem written_trim (s : Text) : written (trim s) = written s := by
  obtain ⟨B, hB, hws⟩ := Lambo.Canonical.trimEnd_split (s.dropWhile isWs)
  have : written (trimEnd (s.dropWhile isWs)) = written (trimEnd (s.dropWhile isWs) ++ B) := by
    cases B with
    | nil => simp
    | cons b bs =>
      rw [written_append_sep (ws_sep (hws b (by simp))),
        written_all_sep bs (fun d hd => ws_sep (hws d (by simp [hd])))]
      simp
  rw [trim, this, ← hB, written_dropWhile]

theorem orderF_trim (stop : Token → Bool) (stem : Token → Token) (s : Text) :
    orderF stop stem (trim s) = orderF stop stem s := by
  simp [orderF, written_trim]

theorem tokensF_trim (stop : Token → Bool) (stem : Token → Token) (s : Text) :
    tokensF stop stem (trim s) = tokensF stop stem s := by
  simp [tokensF, tokens_trim]

theorem dropWhile_idem : ∀ s : Text, (s.dropWhile isWs).dropWhile isWs = s.dropWhile isWs
  | [] => rfl
  | c :: cs => by
    by_cases h : isWs c = true
    · simp only [List.dropWhile, h]
      exact dropWhile_idem cs
    · simp [List.dropWhile, h]

theorem trimEnd_idem : ∀ s : Text, trimEnd (trimEnd s) = trimEnd s
  | [] => rfl
  | c :: cs => by
    by_cases h : (isWs c && (trimEnd cs).isEmpty) = true
    · simp [trimEnd, h]
    · have h' : (isWs c && (trimEnd (trimEnd cs)).isEmpty) = (isWs c && (trimEnd cs).isEmpty) := by
        rw [trimEnd_idem cs]
      simp only [trimEnd, h, Bool.false_eq_true, ite_false, h']
      rw [trimEnd_idem cs]

theorem trimEnd_cons {c : Char} (h : isWs c = false) (cs : Text) :
    trimEnd (c :: cs) = c :: trimEnd cs := by
  simp [trimEnd, h]

theorem trim_trim (s : Text) : trim (trim s) = trim s := by
  unfold trim
  have : (trimEnd (s.dropWhile isWs)).dropWhile isWs = trimEnd (s.dropWhile isWs) := by
    cases hx : s.dropWhile isWs with
    | nil => rfl
    | cons a xs =>
      have ha : isWs a = false := by
        have := List.head_dropWhile_not isWs (l := s) (by rw [hx]; simp)
        simpa [hx] using this
      rw [trimEnd_cons ha]
      simp [List.dropWhile, ha]
  rw [this, trimEnd_idem]

theorem trim_dropWhile (s : Text) : trim (s.dropWhile isWs) = trim s := by
  simp [trim, dropWhile_idem]

theorem trimEnd_length_le : ∀ s : Text, (trimEnd s).length ≤ s.length
  | [] => Nat.le_refl _
  | c :: cs => by
    have := trimEnd_length_le cs
    unfold trimEnd
    split <;> simp <;> omega

theorem dropWhile_length_le : ∀ s : Text, (s.dropWhile isWs).length ≤ s.length
  | [] => Nat.le_refl _
  | c :: cs => by
    have := dropWhile_length_le cs
    simp only [List.dropWhile]
    split <;> simp <;> omega

theorem trim_length_le (s : Text) : (trim s).length ≤ s.length :=
  Nat.le_trans (trimEnd_length_le _) (dropWhile_length_le s)

/-- A text that ends in a character that is not whitespace is trimmed at its start alone. -/
theorem trim_append_mark {c : Char} (hc : isWs c = false) :
    ∀ s : Text, trim (s ++ [c]) = s.dropWhile isWs ++ [c] := by
  have hend : ∀ x : Text, trimEnd (x ++ [c]) = x ++ [c] := by
    intro x
    induction x with
    | nil => simp [trimEnd, hc]
    | cons a xs ih => simp [trimEnd, ih]
  have hdrop : ∀ s : Text, (s ++ [c]).dropWhile isWs = s.dropWhile isWs ++ [c] := by
    intro s
    induction s with
    | nil => simp [List.dropWhile, hc]
    | cons a xs ih =>
      by_cases h : isWs a = true
      · simp only [List.cons_append, List.dropWhile, h]
        exact ih
      · simp [List.dropWhile, h]
  intro s
  rw [trim, hdrop, hend]

theorem dropWhile_append_mark {c : Char} (hc : isWs c = false) :
    ∀ s : Text, (s ++ [c]).dropWhile isWs = s.dropWhile isWs ++ [c]
  | [] => by simp [List.dropWhile, hc]
  | a :: xs => by
    by_cases h : isWs a = true
    · simp only [List.cons_append, List.dropWhile, h]
      exact dropWhile_append_mark hc xs
    · simp [List.dropWhile, h]

/-! ## One round -/

variable {ok : Text → Text → Bool}

theorem dropFinal_lt {t cand : Text} (h : dropFinal t = some cand) : cand.length < t.length := by
  unfold dropFinal at h
  split at h
  · split at h
    · cases h
      rename_i hl _
      have : t ≠ [] := by rintro rfl; simp at hl
      simp only [List.length_dropLast]
      have := List.length_pos_iff.mpr this
      omega
    · cases h
  · cases h

theorem unwrap_lt {t cand : Text} (h : unwrap t = some cand) : cand.length < t.length := by
  cases t with
  | nil => cases h
  | cons o rest =>
    simp only [unwrap] at h
    split at h
    · cases h
    · split at h
      · cases h
        simp only [List.length_dropLast, List.length_cons]
        omega
      · cases h

theorem trimStep_some {t cand : Text} (h : trimStep ok t = some cand) :
    cand.length < t.length ∧ ok cand t = true := by
  simp only [trimStep, Option.filter_eq_some_iff] at h
  refine ⟨?_, h.2⟩
  cases hd : dropFinal t with
  | some d =>
    have h1 := h.1
    simp only [hd, Option.some_or, Option.some.injEq] at h1
    exact h1 ▸ dropFinal_lt hd
  | none =>
    have h1 := h.1
    simp only [hd, Option.none_or] at h1
    exact unwrap_lt h1

/-- The candidate of a text that ends in a final mark which may go. -/
theorem dropFinal_append {x : Text} {c p : Char} (hc : finalMark c = true)
    (hp : x.getLast? = some p) (hd : (c == '.' && dotStays p) = false) :
    dropFinal (x ++ [c]) = some x := by
  simp [dropFinal, hp, hc, hd]

/-! ## The rounds -/

theorem outerGo_trimmed : ∀ (n : Nat) (s : Text), s.length ≤ n →
    trim (outerGo ok n s) = outerGo ok n s ∧ trimStep ok (outerGo ok n s) = none
  | 0, s, h => by
    have : s = [] := List.length_eq_zero_iff.mp (Nat.le_zero.mp h)
    subst this
    exact ⟨rfl, rfl⟩
  | n + 1, s, h => by
    unfold outerGo
    split
    · rename_i cand hc
      have := (trimStep_some hc).1
      have := trim_length_le s
      exact outerGo_trimmed n cand (by omega)
    · rename_i hc
      exact ⟨trim_trim s, hc⟩

theorem outerGo_fixed {t : Text} (ht : trim t = t) (hs : trimStep ok t = none) :
    ∀ n, outerGo ok n t = t
  | 0 => ht
  | n + 1 => by simp [outerGo, ht, hs]

/-- More rounds than the text is long change nothing. -/
theorem outerGo_fuel : ∀ (n m : Nat) (s : Text), s.length ≤ n → s.length ≤ m →
    outerGo ok n s = outerGo ok m s
  | 0, m, s, h, _ => by
    have : s = [] := List.length_eq_zero_iff.mp (Nat.le_zero.mp h)
    subst this
    exact (outerGo_fixed rfl rfl m).symm
  | n + 1, 0, s, _, h => by
    have : s = [] := List.length_eq_zero_iff.mp (Nat.le_zero.mp h)
    subst this
    exact outerGo_fixed rfl rfl (n + 1)
  | n + 1, m + 1, s, hn, hm => by
    unfold outerGo
    split
    · rename_i cand hc
      have := (trimStep_some hc).1
      have := trim_length_le s
      exact outerGo_fuel n m cand (by omega) (by omega)
    · rfl

/-! ## The results -/

variable {stop : Token → Bool} {stem : Token → Token}

theorem outerGo_words
    (hok : ∀ c t, ok c t = true → (orderF stop stem c).length = (orderF stop stem t).length) :
    ∀ (n : Nat) (s : Text),
      (orderF stop stem (outerGo ok n s)).length = (orderF stop stem s).length
  | 0, s => by simp [outerGo, orderF_trim]
  | n + 1, s => by
    unfold outerGo
    split
    · rename_i cand hc
      rw [outerGo_words hok n cand, hok cand _ (trimStep_some hc).2, orderF_trim]
    · rw [orderF_trim]

theorem outerGo_key (hok : ∀ c t, ok c t = true → tokensF stop stem c ≠ []) :
    ∀ (n : Nat) (s : Text), tokensF stop stem s ≠ [] → tokensF stop stem (outerGo ok n s) ≠ []
  | 0, s, h => by simpa [outerGo, tokensF_trim] using h
  | n + 1, s, h => by
    unfold outerGo
    split
    · rename_i cand hc
      exact outerGo_key hok n cand (hok cand _ (trimStep_some hc).2)
    · simpa [tokensF_trim] using h

/-- The rounds change nothing but the whitespace around the text, or end in the candidate of a
last round. -/
theorem outerGo_last : ∀ (n : Nat) (s : Text),
    outerGo ok n s = trim s ∨ ∃ c t, trimStep ok t = some c ∧ outerGo ok n s = trim c
  | 0, _ => .inl rfl
  | n + 1, s => by
    unfold outerGo
    split
    · rename_i cand hc
      rcases outerGo_last n cand with h | h
      · exact .inr ⟨cand, _, hc, h⟩
      · exact .inr h
    · exact .inl rfl

theorem outerWith_idem (s : Text) : outerWith ok (outerWith ok s) = outerWith ok s := by
  obtain ⟨h1, h2⟩ := outerGo_trimmed (ok := ok) s.length s (Nat.le_refl _)
  exact outerGo_fixed h1 h2 _

theorem finalMark_not_ws {c : Char} (hc : finalMark c = true) : isWs c = false := by
  simp only [finalMark, Bool.or_eq_true, beq_iff_eq] at hc
  rcases hc with (rfl | rfl) | rfl <;> decide

theorem outerWith_final_mark {s : Text} {c p : Char} (hc : finalMark c = true)
    (hp : (s.dropWhile isWs).getLast? = some p) (hd : (c == '.' && dotStays p) = false)
    (hok : ok (s.dropWhile isWs) (s.dropWhile isWs ++ [c]) = true) :
    outerWith ok (s ++ [c]) = outerWith ok s := by
  have hstep : trimStep ok (trim (s ++ [c])) = some (s.dropWhile isWs) := by
    rw [trim_append_mark (finalMark_not_ws hc)]
    simp [trimStep, dropFinal_append hc hp hd, hok]
  have h1 : outerWith ok (s ++ [c]) = outerGo ok s.length (s.dropWhile isWs) := by
    simp [outerWith, outerGo, hstep]
  have hl := dropWhile_length_le s
  have h2 : outerGo ok (s.length + 1) (s.dropWhile isWs) = outerGo ok (s.length + 1) s := by
    simp [outerGo, trim_dropWhile]
  rw [h1, outerGo_fuel s.length (s.length + 1) _ hl (by omega), h2]
  exact outerGo_fuel _ _ s (by omega) (Nat.le_refl _)

theorem outer_words : Spec.outer_words := by
  intro path stop stem s
  exact outerGo_words (fun c t h => by simpa [wordsKept] using (Bool.and_eq_true_iff.mp h).1) _ s

theorem outer_key : Spec.outer_key := by
  intro stop stem path hn s h
  have h0 : tokensF stop stem s ≠ [] := by
    intro h0
    exact h (by rw [Lambo.Canonical.keyF_eq, h0]; rfl)
  have h1 : tokensF stop stem (outer path stop stem s) ≠ [] :=
    outerGo_key (fun c t h => by
      simpa [keyKept] using
        (Bool.and_eq_true_iff.mp (Bool.and_eq_true_iff.mp h).2).1) _ s h0
  rw [keyO, Lambo.Canonical.keyF_eq]
  refine Lambo.Canonical.joinSp_ne_nil _ (fun t ht => ?_) ?_
  · exact Lambo.Canonical.tokensF_good hn t ((Lambo.Canonical.sort_perm _).mem_iff.mp ht)
  · intro h2
    have := (Lambo.Canonical.sort_perm (tokensF stop stem (outer path stop stem s))).length_eq
    rw [h2] at this
    exact h1 (List.length_eq_zero_iff.mp this.symm)

theorem outer_path : Spec.outer_path := by
  intro path stop stem s h
  rcases outerGo_last (ok := fun cand t =>
      wordsKept stop stem cand t && (keyKept stop stem cand && !pathLeft path cand t))
      s.length s with h1 | ⟨c, t, hs, h1⟩
  · exact .inl h1
  · have h2 : outer path stop stem s = trim c := h1
    have hok := (Bool.and_eq_true_iff.mp (Bool.and_eq_true_iff.mp (trimStep_some hs).2).2).2
    rw [h2] at h ⊢
    cases hd : dropFinal t with
    | none => simp [pathLeft, hd, h] at hok
    | some d =>
      simp only [trimStep, hd, Option.some_or, Option.filter_eq_some_iff, Option.some.injEq] at hs
      refine .inr ⟨by simpa [pathLeft, hd] using hok, t, ?_⟩
      simp [hd, hs.1]

theorem outer_bare_path : Spec.outer_bare_path := by
  intro isPath stop stem s h hws
  rcases outer_path (pathTests isPath) stop stem s h with h1 | ⟨h1, -⟩
  · exact h1
  · simp only [pathTests] at h hws h1
    simp [h, hws] at h1

theorem outer_idem : Spec.outer_idem := by
  intro path stop stem s
  exact outerWith_idem s

theorem outer_final_mark : Spec.outer_final_mark := by
  intro path stop stem s c p hc hp hd hw hk hb
  refine outerWith_final_mark hc hp hd ?_
  have h1 : orderF stop stem (s.dropWhile isWs) = orderF stop stem s := by
    simp [orderF, written_dropWhile]
  have h2 : orderF stop stem (s.dropWhile isWs ++ [c]) = orderF stop stem (s ++ [c]) := by
    rw [← dropWhile_append_mark (finalMark_not_ws hc)]
    simp [orderF, written_dropWhile]
  have h3 : tokensF stop stem (s.dropWhile isWs) = tokensF stop stem s := by
    simp [tokensF, Lambo.Canonical.tokens_dropWhile]
  have h4 : pathLeft path (s.dropWhile isWs) (s.dropWhile isWs ++ [c]) = false := by
    simpa [pathLeft, dropFinal_append hc hp hd, trim_dropWhile] using hb
  simp [wordsKept, keyKept, h1, h2, h3, h4, hw, hk]

theorem keyO_eq_iff_perm : Spec.keyO_eq_iff_perm := by
  intro stop stem path hn a b
  exact Lambo.Canonical.keyF_eq_iff_perm hn _ _

theorem nameKeyO_none_iff : Spec.nameKeyO_none_iff := by
  intro stop stem path sizeOk isUuid hn s k h
  unfold Lambo.Canonical.nameKeyF at h
  split at h
  · cases h
  · rename_i hsz
    simp only at h
    split at h
    · cases h
    · rename_i hk
      simp only [Bool.or_eq_true, List.isEmpty_iff, not_or, Bool.not_eq_true] at hk
      have := outer_key path hn s hk.1
      simp [nameKeyO, hsz, hk.2, this]

end OuterMarks

section Rekey

variable {σ : Type}

/-! ## The re-key -/

omit [DecidableEq ι] in
/-- A row a round does not refuse is the same concept as nothing it held, and two such rows are
never the same concept. -/
theorem rekeyRound_kept {ord : τ → ω} :
    ∀ (cs : List (Concept ι κ τ)) (held : List (Item κ τ)),
      (∀ c ∈ cs, c.id ∉ rekeyRound ord held cs → ∀ h ∈ held, same ord c.toItem h = false) ∧
        (∀ c ∈ cs, ∀ d ∈ cs, c.id ∉ rekeyRound ord held cs → d.id ∉ rekeyRound ord held cs →
          same ord c.toItem d.toItem = true → c = d)
  | [], _ => ⟨fun _ h => by (cases h), fun _ h => by (cases h)⟩
  | c0 :: cs, held => by
    unfold rekeyRound
    split
    · obtain ⟨ih1, ih2⟩ := rekeyRound_kept cs held
      have tail : ∀ c ∈ c0 :: cs, c.id ∉ c0.id :: rekeyRound ord held cs →
          c ∈ cs ∧ c.id ∉ rekeyRound ord held cs := by
        intro c hc hn
        simp only [List.mem_cons, not_or] at hn
        rcases List.mem_cons.mp hc with rfl | hc
        · exact absurd rfl hn.1
        · exact ⟨hc, hn.2⟩
      constructor
      · intro c hc hn
        exact ih1 c (tail c hc hn).1 (tail c hc hn).2
      · intro c hc d hd hnc hnd
        exact ih2 c (tail c hc hnc).1 d (tail d hd hnd).1 (tail c hc hnc).2 (tail d hd hnd).2
    · rename_i hany
      have h0 : ∀ x ∈ held, same ord c0.toItem x = false := by
        intro x hx
        cases hs : same ord c0.toItem x with
        | false => rfl
        | true => exact absurd (List.any_eq_true.mpr ⟨x, hx, hs⟩) hany
      obtain ⟨ih1, ih2⟩ := rekeyRound_kept cs (c0.toItem :: held)
      constructor
      · intro c hc hn x hx
        rcases List.mem_cons.mp hc with rfl | hc
        · exact h0 x hx
        · exact ih1 c hc hn x (List.mem_cons_of_mem _ hx)
      · intro c hc d hd hnc hnd hs
        rcases List.mem_cons.mp hc with rfl | hc' <;> rcases List.mem_cons.mp hd with rfl | hd'
        · rfl
        · have := ih1 d hd' hnd c.toItem (List.mem_cons_self ..)
          rw [same_symm hs] at this
          cases this
        · have := ih1 c hc' hnc d.toItem (List.mem_cons_self ..)
          rw [hs] at this
          cases this
        · exact ih2 c hc' d hd' hnc hnd hs

omit [DecidableEq ι] in
theorem rekeyRound_append (ord : τ → ω) :
    ∀ (pre post : List (Concept ι κ τ)) (held : List (Item κ τ)),
      rekeyRound ord held (pre ++ post) =
        rekeyRound ord held pre ++ rekeyRound ord (heldAfter ord held pre) post
  | [], _, _ => rfl
  | c :: pre, post, held => by
    simp only [List.cons_append, rekeyRound, heldAfter]
    split
    · simp [rekeyRound_append ord pre post held]
    · exact rekeyRound_append ord pre post (c.toItem :: held)

omit [DecidableEq ι] in
theorem rekeyRound_ids (ord : τ → ω) :
    ∀ (cs : List (Concept ι κ τ)) (held : List (Item κ τ)),
      ∀ i ∈ rekeyRound ord held cs, ∃ c ∈ cs, c.id = i
  | [], _, _, h => by cases h
  | c :: cs, held, i, h => by
    unfold rekeyRound at h
    split at h
    · rcases List.mem_cons.mp h with rfl | h
      · exact ⟨c, List.mem_cons_self .., rfl⟩
      · obtain ⟨d, hd, e⟩ := rekeyRound_ids ord cs held i h
        exact ⟨d, List.mem_cons_of_mem _ hd, e⟩
    · obtain ⟨d, hd, e⟩ := rekeyRound_ids ord cs _ i h
      exact ⟨d, List.mem_cons_of_mem _ hd, e⟩

theorem rekey_turn : Spec.rekey_turn := by
  intro ι κ τ ω _ _ ord held pre post c hid
  have hout : ∀ (cs : List (Concept ι κ τ)) (h : List (Item κ τ)), (∀ d ∈ cs, d ∈ pre ++ post) →
      c.id ∉ rekeyRound ord h cs := by
    intro cs h hcs hin
    obtain ⟨d, hd, e⟩ := rekeyRound_ids ord cs h _ hin
    exact hid d (hcs d hd) e
  rw [rekeyRound_append, List.mem_append, ← List.any_eq_true]
  have h1 := hout pre held (fun d hd => List.mem_append_left _ hd)
  constructor
  · rintro (h | h)
    · exact absurd h h1
    · unfold rekeyRound at h
      split at h
      · assumption
      · exact absurd h (hout post _ (fun d hd => List.mem_append_right _ hd))
  · intro h
    right
    unfold rekeyRound
    rw [ite_eq_left h]
    exact List.mem_cons_self ..

theorem rekey_plan_load : Spec.rekey_plan_load := by
  intro ι κ τ ω _ _ _ ord ph new refused rows rows' hround hid hinj hnew hplan
  unfold planRows at hplan
  split at hplan
  · cases hplan
  rename_i hfree
  cases hplan
  have hph : ∀ c ∈ rows, ∀ d ∈ rows, c.id ∈ setAside ord new refused rows →
      (planned ph new refused (setAside ord new refused rows) d).key = ph c.id → d = c := by
    intro c hc d hd _ hk
    unfold planned at hk
    split at hk
    · exact hid d hd c hc (hinj _ _ hk)
    · unfold rekeyed at hk
      split at hk
      · rename_i hm
        unfold moves at hm
        cases hn : new d.id with
        | none => simp [hn] at hm
        | some k =>
          simp only [hn, Option.getD_some] at hk
          exact absurd hk (hnew _ _ hn _)
      · refine hid d hd c hc (Decidable.byContradiction fun hne => hfree ?_)
        exact List.any_eq_true.mpr ⟨c, hc, List.any_eq_true.mpr ⟨d, hd, by simp [hne, hk]⟩⟩
  intro x' hx' y' hy' hex hey hs
  obtain ⟨x, hx, rfl⟩ := List.mem_map.mp hx'
  obtain ⟨y, hy, rfl⟩ := List.mem_map.mp hy'
  have hkey := (same_iff ord _ _).mp hs |>.1
  by_cases hax : x.id ∈ setAside ord new refused rows
  · have hk : (planned ph new refused (setAside ord new refused rows) x).key = ph x.id := by
      simp [planned, hax]
    rw [hph x hx y hy hax (by rw [← hkey, hk])]
  by_cases hay : y.id ∈ setAside ord new refused rows
  · have hk : (planned ph new refused (setAside ord new refused rows) y).key = ph y.id := by
      simp [planned, hay]
    rw [hph y hy x hx hay (by rw [hkey, hk])]
  have px : planned ph new refused (setAside ord new refused rows) x = rekeyed new refused x := by
    simp [planned, hax]
  have py : planned ph new refused (setAside ord new refused rows) y = rekeyed new refused y := by
    simp [planned, hay]
  rw [px] at hex hs ⊢
  rw [py] at hey hs ⊢
  have old : ∀ c : Concept ι κ τ, eligible ([] : List ι) (rekeyed new refused c) = true →
      eligible ([] : List ι) c = true := by
    intro c hc
    unfold rekeyed at hc
    split at hc <;> exact hc
  have fixed : ∀ c : Concept ι κ τ, moves new refused c = false → rekeyed new refused c = c := by
    intro c hc
    simp [rekeyed, hc]
  obtain ⟨hheld, hmov⟩ := rekeyRound_nil _ _ hround
  have stay : ∀ c ∈ rows, eligible ([] : List ι) c = true → moves new refused c = false →
      c ∈ stayers new refused rows := by
    intro c hc he hm
    exact List.mem_filter.mpr ⟨List.mem_filter.mpr ⟨hc, he⟩, by simp [hm]⟩
  have moved : ∀ c ∈ rows, eligible ([] : List ι) c = true → moves new refused c = true →
      rekeyed new refused c ∈ ((rows.filter (eligible ([] : List ι))).filter
        (moves new refused)).map (rekeyed new refused) := by
    intro c hc he hm
    exact List.mem_map.mpr ⟨c, List.mem_filter.mpr ⟨List.mem_filter.mpr ⟨hc, he⟩, hm⟩, rfl⟩
  cases hmx : moves new refused x <;> cases hmy : moves new refused y
  · rw [fixed x hmx] at hex hs ⊢
    rw [fixed y hmy] at hey hs ⊢
    exact (rekeyRound_kept (stayers new refused rows) []).2 x (stay x hx hex hmx) y
      (stay y hy hey hmy) hax hay hs
  · rw [fixed x hmx] at hex hs
    have := hheld _ (moved y hy (old y hey) hmy) _
      (List.mem_map.mpr ⟨x, stay x hx hex hmx, rfl⟩)
    rw [same_symm hs] at this
    cases this
  · rw [fixed y hmy] at hey hs
    have := hheld _ (moved x hx (old x hex) hmx) _
      (List.mem_map.mpr ⟨y, stay y hy hey hmy, rfl⟩)
    rw [hs] at this
    cases this
  · exact hmov _ (moved x hx (old x hex) hmx) _ (moved y hy (old y hey) hmy) hs

omit [DecidableEq ι] [DecidableEq ω] in
theorem mem_foldNames : ∀ {l : List (NameRow ι κ σ)} {r : NameRow ι κ σ},
    r ∈ foldNames l → r ∈ l
  | [], _, h => h
  | a :: l, r, h => by
    rcases List.mem_cons.mp h with rfl | h
    · exact List.mem_cons_self ..
    · exact List.mem_cons_of_mem _ (mem_foldNames (List.mem_filter.mp h).1)

omit [DecidableEq ι] [DecidableEq ω] in
theorem foldNames_keys : ∀ (l : List (NameRow ι κ σ)),
    (∀ r ∈ foldNames l, ∀ r' ∈ foldNames l, r.key = r'.key → r = r') ∧
      ∀ r ∈ l, ∃ r' ∈ foldNames l, r'.key = r.key
  | [] => ⟨fun _ h => by (cases h), fun _ h => by (cases h)⟩
  | a :: l => by
    obtain ⟨ih1, ih2⟩ := foldNames_keys l
    constructor
    · intro r hr r' hr' hk
      rcases List.mem_cons.mp hr with rfl | hr <;> rcases List.mem_cons.mp hr' with rfl | hr'
      · rfl
      · exact absurd hk.symm (by simpa using (List.mem_filter.mp hr').2)
      · exact absurd hk (by simpa using (List.mem_filter.mp hr).2)
      · exact ih1 r (List.mem_filter.mp hr).1 r' (List.mem_filter.mp hr').1 hk
    · intro r hr
      rcases List.mem_cons.mp hr with rfl | hr
      · exact ⟨r, List.mem_cons_self .., rfl⟩
      · obtain ⟨r', hr', hk⟩ := ih2 r hr
        by_cases h : r'.key = a.key
        · exact ⟨a, List.mem_cons_self .., by rw [← h, hk]⟩
        · exact ⟨r', List.mem_cons_of_mem _ (List.mem_filter.mpr ⟨hr', by simpa using h⟩), hk⟩

theorem rekey_names_load : Spec.rekey_names_load := by
  intro ι κ τ σ _ _ nk g names h
  have free : ∀ r ∈ names, ∃ k, nk r.spelling = some k ∧
      (∀ r' ∈ names, nk r'.spelling = some k → r'.target = r.target) ∧
      ∀ c ∈ g, c.key = k → c.id = r.target := by
    intro r hr
    have hb := h r hr
    unfold nameBlocked at hb
    cases hk : nk r.spelling with
    | none => simp [hk] at hb
    | some k =>
      simp only [hk, Bool.or_eq_false_iff, List.any_eq_false, Bool.and_eq_true,
        decide_eq_true_eq, not_and, Decidable.not_not] at hb
      exact ⟨k, rfl, hb.1, hb.2⟩
  have src : ∀ r' ∈ planNames nk names, ∃ r ∈ names, nk r.spelling = some r'.key ∧
      r'.target = r.target ∧ r'.spelling = r.spelling := by
    intro r' hr'
    obtain ⟨r, hr, rfl⟩ := List.mem_map.mp (mem_foldNames hr')
    obtain ⟨k, hk, -⟩ := free r hr
    exact ⟨r, hr, by simp [hk], rfl, rfl⟩
  refine ⟨⟨?_, (foldNames_keys _).1, ?_⟩, ?_⟩
  · intro r' hr'
    obtain ⟨r, -, hk, -, hsp⟩ := src r' hr'
    rw [hsp, hk]
  · intro r' hr' c hc hck
    obtain ⟨r, hr, hk, ht, -⟩ := src r' hr'
    obtain ⟨k, hk', -, hg⟩ := free r hr
    rw [ht]
    exact hg c hc (by rw [hck]; exact Option.some.inj (hk.symm.trans hk'))
  · intro r hr
    obtain ⟨k, hk, hn, -⟩ := free r hr
    obtain ⟨r', hr', hkey⟩ := (foldNames_keys _).2 _
      (List.mem_map.mpr ⟨r, hr, rfl⟩ : ({ r with key := (nk r.spelling).getD r.key } :
        NameRow ι κ σ) ∈ names.map (fun r => { r with key := (nk r.spelling).getD r.key }))
    obtain ⟨r0, hr0, hk0, ht0, -⟩ := src r' hr'
    have hkk : r'.key = k := by simpa [hk] using hkey
    exact ⟨r', hr', by rw [hk, hkk], by rw [ht0]; exact hn r0 hr0 (by rw [hk0, hkk])⟩

theorem blocked_never_loads : Spec.blocked_never_loads := by
  intro ι κ τ σ _ _ nk g names names' r hr hb hkeep
  rintro ⟨h1, h2, h3⟩
  obtain ⟨r', hr', hsp, ht⟩ := hkeep r hr
  have hk' := h1 r' hr'
  rw [hsp] at hk'
  simp only [nameBlocked, hk', Bool.or_eq_true, List.any_eq_true, Bool.and_eq_true,
    decide_eq_true_eq] at hb
  rcases hb with ⟨x, hx, hxk, hxt⟩ | ⟨c, hc, hck, hct⟩
  · obtain ⟨x', hx', hxs, hxt'⟩ := hkeep x hx
    have := h1 x' hx'
    rw [hxs, hxk] at this
    have := h2 r' hr' x' hx' (Option.some.inj this)
    exact hxt (by rw [← hxt', ← this, ht])
  · exact hct ((h3 r' hr' c hc hck).trans ht)

theorem rekey_action_rows : Spec.rekey_action_rows := by
  intro ι τ ordOld ordNew plan rows hk
  constructor
  · intro h r hr
    cases hst : stale ordOld ordNew r with
    | false => rfl
    | true =>
      have hmem : r ∈ rows.map (storedAfter ordOld ordNew plan) :=
        List.mem_map.mpr ⟨r, hr, by simp [storedAfter, hst]⟩
      unfold stale at hst
      split at hst
      · cases hst
      · rename_i k o hread
        obtain ⟨h1, h2⟩ := h r hmem k o hread
        simp [h1, h2] at hst
  · intro h r' hr' k o hread
    obtain ⟨r, hr, rfl⟩ := List.mem_map.mp hr'
    simp only [storedAfter, h r hr, Bool.false_eq_true, ↓reduceIte] at hread ⊢
    exact toRow_actionRowsOk ordNew [plan (ofRow r)]
      (fun c hc => by rw [List.mem_singleton.mp hc]; exact hk r hr (h r hr)) _
      (List.mem_singleton.mpr rfl) k o hread

theorem rekey_reads_back : Spec.rekey_reads_back := by
  intro ι τ ordOld ordNew plan rows hk hst
  rw [List.map_map, List.map_map]
  apply List.map_congr_left
  intro r hr
  simp only [Function.comp, storedAfter, hst r hr, Bool.false_eq_true, ↓reduceIte]
  exact ofRow_toRow ordNew _ (hk r hr)

end Rekey

end Lambo.Statement

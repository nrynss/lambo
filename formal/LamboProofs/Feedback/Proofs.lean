/- Proofs of `Feedback/Spec.lean`. -/

import LamboProofs.Feedback.Spec

namespace Lambo.Feedback

/-! ## One judgement -/

/-- A judgement leaves the state as it was, or accepted: then it found an
unanswered entry of the caller's agent id and session for that handle, inside
the lifetime, and the recorded id is what the pick names among the shown ones. -/
theorem judge_spec (m : Nat → Nat → Bool) (life : Nat) (st : State) (fb : Fb)
    (agent session now : Nat) :
    (judge m life st fb agent session now).2 = st ∨
      ∃ e hit, e ∈ st.live ∧ e.handle = fb.handle ∧ e.agent = agent ∧ e.session = session ∧
        e.answer = none ∧ now - e.issued < life ∧
        Named m e.shown fb.pick hit ∧
        (judge m life st fb agent session now).2 = accept st e fb hit := by
  unfold judge
  split
  · exact Or.inl rfl
  · rename_i e hfind
    have hmem := List.mem_of_find?_eq_some hfind
    have hh : e.handle = fb.handle := by simpa using List.find?_some hfind
    split
    · exact Or.inl rfl
    · rename_i hown
      have ha : e.agent = agent := Decidable.byContradiction fun h => hown (Or.inl h)
      have hs : e.session = session := Decidable.byContradiction fun h => hown (Or.inr h)
      split
      · exact Or.inl rfl
      · rename_i hans
        split
        · exact Or.inl rfl
        · rename_i hlife
          split
          · rename_i hp
            exact Or.inr ⟨e, none, hmem, hh, ha, hs, hans, by omega, by rw [hp]; rfl, rfl⟩
          · rename_i p hp
            split
            · exact Or.inl rfl
            · rename_i i hi
              exact Or.inr ⟨e, some i, hmem, hh, ha, hs, hans, by omega,
                by rw [hp]; exact ⟨i, rfl, hi⟩, rfl⟩
            · exact Or.inl rfl

theorem refusal_keeps_state : Spec.refusal_keeps_state := by
  intro m life st fb agent session now h
  generalize hj : judge m life st fb agent session now = out at h ⊢
  unfold judge at hj
  repeat' split at hj
  all_goals
    subst hj
    first | rfl | exact absurd rfl h

theorem accepted_iff_recorded : Spec.accepted_iff_recorded := by
  intro m life st fb agent session now
  constructor
  · intro h
    rcases judge_spec m life st fb agent session now with
      hs | ⟨e, hit, -, hh, ha, hse, -, -, -, hacc⟩
    · exfalso
      have hl := congrArg (fun s => s.log.length) hs
      revert h hl
      unfold judge
      repeat' split
      all_goals simp [accept]
    · exact ⟨hit, by rw [hacc]; simp [accept, hh, ha, hse]⟩
  · rintro ⟨hit, h⟩
    apply Decidable.byContradiction
    intro hne
    rw [refusal_keeps_state m life st fb agent session now hne] at h
    have := congrArg List.length h
    simp at this

/-! ## An accepted feedback and its record -/

/-- The entry was issued in `ops` and has been live since: no restart and no
eviction of its handle after it. -/
def Issued (ops : List Op) (e : Entry) : Prop :=
  ∃ pre mid, ops = pre ++ Op.issue e.handle e.agent e.session e.issued e.shown :: mid ∧
    ∀ op ∈ mid, op ≠ .restart ∧ op ≠ .evict e.handle

/-- What `accepted_names_one_shown` says of one record. -/
def Shown (m : Nat → Nat → Bool) (life : Nat) (ops : List Op) (r : Record) : Prop :=
  ∃ pre mid post t shown fb now,
    ops = pre ++ Op.issue r.handle r.agent r.session t shown ::
      (mid ++ Op.judge fb r.agent r.session now :: post) ∧
    fb.handle = r.handle ∧ fb.effect = r.effect ∧ now - t < life ∧
    (∀ op ∈ mid, op ≠ .restart ∧ op ≠ .evict r.handle) ∧
    Named m shown fb.pick r.hit

theorem Issued.snoc {ops : List Op} {e : Entry} (h : Issued ops e) (op : Op)
    (hop : op ≠ .restart ∧ op ≠ .evict e.handle) : Issued (ops ++ [op]) e := by
  obtain ⟨pre, mid, rfl, hmid⟩ := h
  refine ⟨pre, mid ++ [op], by simp, ?_⟩
  intro o ho
  rcases List.mem_append.1 ho with ho | ho
  · exact hmid o ho
  · rw [List.mem_singleton.1 ho]; exact hop

theorem Shown.snoc {m : Nat → Nat → Bool} {life : Nat} {ops : List Op} {r : Record}
    (h : Shown m life ops r) (op : Op) : Shown m life (ops ++ [op]) r := by
  obtain ⟨pre, mid, post, t, shown, fb, now, rfl, h1, h2, h3, h4, h5⟩ := h
  exact ⟨pre, mid, post ++ [op], t, shown, fb, now, by simp, h1, h2, h3, h4, h5⟩

/-- One step keeps: every live entry was issued and has been live since, and
every record is as `accepted_names_one_shown` says. -/
theorem step_shown (m : Nat → Nat → Bool) (life : Nat) (done : List Op) (st : State) (op : Op)
    (hl : ∀ e ∈ st.live, Issued done e) (hr : ∀ r ∈ st.log, Shown m life done r) :
    (∀ e ∈ (step m life st op).live, Issued (done ++ [op]) e) ∧
      ∀ r ∈ (step m life st op).log, Shown m life (done ++ [op]) r := by
  cases op with
  | issue h a s t shown =>
    simp only [step, issue]
    split
    · exact ⟨fun e he => (hl e he).snoc _ ⟨by simp, by simp⟩, fun r hx => (hr r hx).snoc _⟩
    · refine ⟨fun e he => ?_, fun r hx => (hr r hx).snoc _⟩
      rcases List.mem_append.1 he with he | he
      · exact (hl e he).snoc _ ⟨by simp, by simp⟩
      · rw [List.mem_singleton.1 he]
        exact ⟨done, [], rfl, by simp⟩
  | judge fb a s t =>
    simp only [step]
    rcases judge_spec m life st fb a s t with
      hsame | ⟨e, hit, hmem, hh, ha, hs, -, hlife, hhit, hacc⟩
    · rw [hsame]
      exact ⟨fun e he => (hl e he).snoc _ ⟨by simp, by simp⟩, fun r hx => (hr r hx).snoc _⟩
    · rw [hacc]
      refine ⟨fun e' he' => ?_, fun r hx => ?_⟩
      · obtain ⟨x, hx, rfl⟩ := List.mem_map.1 he'
        have hix : Issued (done ++ [Op.judge fb a s t]) x := (hl x hx).snoc _ ⟨by simp, by simp⟩
        split
        · exact hix
        · exact hix
      · rcases List.mem_append.1 hx with hx | hx
        · exact (hr r hx).snoc _
        · rw [List.mem_singleton.1 hx]
          obtain ⟨pre, mid, rfl, hmid⟩ := hl e hmem
          exact ⟨pre, mid, [], e.issued, e.shown, fb, t, by simp [ha, hs], hh.symm, rfl, hlife,
            hmid, hhit⟩
  | evict h =>
    simp only [step]
    refine ⟨fun e he => ?_, fun r hx => (hr r hx).snoc _⟩
    obtain ⟨he1, he2⟩ := List.mem_filter.1 he
    refine (hl e he1).snoc _ ⟨by simp, ?_⟩
    intro heq
    injection heq with heq
    simp [heq] at he2
  | restart =>
    simp only [step]
    exact ⟨fun e he => by simp at he, fun r hx => (hr r hx).snoc _⟩

theorem run_shown (m : Nat → Nat → Bool) (life : Nat) :
    ∀ (ops done : List Op) (st : State), (∀ e ∈ st.live, Issued done e) →
      (∀ r ∈ st.log, Shown m life done r) →
      ∀ r ∈ (ops.foldl (step m life) st).log, Shown m life (done ++ ops) r
  | [], done, st, _, hr => by simpa using hr
  | op :: rest, done, st, hl, hr => by
    have h := step_shown m life done st op hl hr
    have := run_shown m life rest (done ++ [op]) (step m life st op) h.1 h.2
    simpa using this

theorem accepted_names_one_shown : Spec.accepted_names_one_shown := by
  intro m life ops r hr
  have := run_shown m life ops [] {} (by simp) (by simp) r hr
  simpa [Shown] using this

/-! ## One accepted feedback per handle -/

/-- What a run keeps when no handle that left the table is drawn again: live
and recorded handles were drawn, a recorded handle that is live is answered, and no handle is
recorded twice. -/
structure Once (done : List Op) (st : State) : Prop where
  live : ∀ e ∈ st.live, e.handle ∈ draws done
  log : ∀ r ∈ st.log, r.handle ∈ draws done
  answered : ∀ r ∈ st.log, ∀ e ∈ st.live, e.handle = r.handle → e.answer ≠ none
  nodup : (st.log.map (·.handle)).Nodup

theorem draws_snoc_issue (done : List Op) (h a s t : Nat) (shown : List Nat) :
    draws (done ++ [Op.issue h a s t shown]) = draws done ++ [h] := by
  simp [draws, List.filterMap_append]

theorem draws_snoc_other (done : List Op) (op : Op)
    (h : ∀ h a s t shown, op ≠ .issue h a s t shown) :
    draws (done ++ [op]) = draws done := by
  cases op with
  | issue h' a s t shown => exact absurd rfl (h h' a s t shown)
  | _ => simp [draws, List.filterMap_append]

theorem step_once (m : Nat → Nat → Bool) (life : Nat) (done : List Op) (st : State) (op : Op)
    (inv : Once done st)
    (hfresh : ∀ h a s t shown, op = .issue h a s t shown → h ∈ draws done →
      st.live.any (fun e => e.handle == h) = true) :
    Once (done ++ [op]) (step m life st op) := by
  cases op with
  | issue h a s t shown =>
    have hnew := hfresh h a s t shown rfl
    simp only [step, issue]
    split
    · exact ⟨fun e he => by rw [draws_snoc_issue]; exact List.mem_append_left _ (inv.live e he),
        fun r hx => by rw [draws_snoc_issue]; exact List.mem_append_left _ (inv.log r hx),
        inv.answered, inv.nodup⟩
    · rename_i hlive
      refine ⟨fun e he => ?_, fun r hx => ?_, fun r hx e he heq => ?_, inv.nodup⟩
      · rw [draws_snoc_issue]
        rcases List.mem_append.1 he with he | he
        · exact List.mem_append_left _ (inv.live e he)
        · rw [List.mem_singleton.1 he]; simp
      · rw [draws_snoc_issue]; exact List.mem_append_left _ (inv.log r hx)
      · rcases List.mem_append.1 he with he | he
        · exact inv.answered r hx e he heq
        · rw [List.mem_singleton.1 he] at heq
          have hrh : h = r.handle := heq
          exact absurd (hnew (hrh ▸ inv.log r hx)) hlive
  | judge fb a s t =>
    have hd : draws (done ++ [Op.judge fb a s t]) = draws done :=
      draws_snoc_other done _ (by intros; simp)
    simp only [step]
    rcases judge_spec m life st fb a s t with hsame | ⟨e, hit, hmem, hh, -, -, hans, -, -, hacc⟩
    · rw [hsame]
      exact ⟨fun e he => hd ▸ inv.live e he, fun r hx => hd ▸ inv.log r hx, inv.answered,
        inv.nodup⟩
    · rw [hacc]
      have hnot : e.handle ∉ st.log.map (·.handle) := by
        intro hin
        obtain ⟨r, hx, hrh⟩ := List.mem_map.1 hin
        exact inv.answered r hx e hmem hrh.symm hans
      refine ⟨fun e' he' => ?_, fun r hx => ?_, fun r hx e' he' heq => ?_, ?_⟩
      · obtain ⟨x, hx, rfl⟩ := List.mem_map.1 he'
        rw [hd]
        split
        · exact inv.live x hx
        · exact inv.live x hx
      · rw [hd]
        rcases List.mem_append.1 hx with hx | hx
        · exact inv.log r hx
        · rw [List.mem_singleton.1 hx]; exact inv.live e hmem
      · obtain ⟨x, hxm, rfl⟩ := List.mem_map.1 he'
        by_cases hxh : x.handle = fb.handle
        · simp [hxh]
        · simp only [hxh, ↓reduceIte] at heq ⊢
          rcases List.mem_append.1 hx with hx | hx
          · exact inv.answered r hx x hxm heq
          · rw [List.mem_singleton.1 hx] at heq
            exact absurd (heq.trans hh) hxh
      · show ((st.log ++ [(⟨e.handle, e.agent, e.session, hit, fb.effect⟩ : Record)]).map
          (·.handle)).Nodup
        rw [List.map_append, List.nodup_append]
        refine ⟨inv.nodup, by simp, ?_⟩
        intro x hx y hy
        simp only [List.map_cons, List.map_nil, List.mem_singleton] at hy
        rw [hy]
        exact fun heq => hnot (heq ▸ hx)
  | evict h =>
    have hd : draws (done ++ [Op.evict h]) = draws done :=
      draws_snoc_other done _ (by intros; simp)
    simp only [step]
    exact ⟨fun e he => hd ▸ inv.live e (List.mem_filter.1 he).1, fun r hx => hd ▸ inv.log r hx,
      fun r hx e he => inv.answered r hx e (List.mem_filter.1 he).1, inv.nodup⟩
  | restart =>
    have hd : draws (done ++ [Op.restart]) = draws done :=
      draws_snoc_other done _ (by intros; simp)
    simp only [step]
    exact ⟨fun e he => by simp at he, fun r hx => hd ▸ inv.log r hx,
      fun r _ e he => by simp at he, inv.nodup⟩

theorem run_once (m : Nat → Nat → Bool) (life : Nat) :
    ∀ ops done : List Op, Once done (run m life done) → NotRedrawn m life (done ++ ops) →
      Once (done ++ ops) (run m life (done ++ ops))
  | [], done, inv, _ => by simpa using inv
  | op :: rest, done, inv, hn => by
    have hstep : Once (done ++ [op]) (run m life (done ++ [op])) := by
      have := step_once m life done _ op inv
        (fun h a s t shown hop => hn done h a s t shown rest (by rw [hop]))
      simpa [run, List.foldl_append] using this
    have := run_once m life rest (done ++ [op]) hstep (by simpa using hn)
    simpa using this

theorem one_accepted_per_handle : Spec.one_accepted_per_handle := by
  intro m life ops h
  exact (run_once m life ops [] ⟨by simp [run], by simp [run], by simp [run],
    by simp [run, List.Nodup]⟩ (by simpa using h)).nodup

end Lambo.Feedback

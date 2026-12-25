import LamboProofs.Conflict.Contradiction

/-
# Writes stamped ahead of the clock (#305): the planned rule

Not in the Rust yet. `Detect.lean` and `Contradiction.lean` describe what
`conflict_at_with` and `contradiction_at_with` do today; this file states the
two changes #305 is to make to them, built on their definitions.

A write time after `now` comes from a clock that ran ahead and was corrected,
or from a lease that moved from a host whose clock ran ahead. Two things go
wrong today, and each gets one rule.

* **The conflict window.** An edge written inside the window and re-sent under
  a clock that ran ahead has its latest write after `now`, so today it is
  outside the window and the write that did happen is not seen. Planned: the
  write that counts is the latest one that has happened by `now`
  (`lastWriteBy`, `Edge::last_write_by`). The window test, the newest write and
  the instant its named writer is resolved at read it (`conflictAtBy`); the
  agent set is today's.
* **The baseline of a contradiction.** A concept whose origin is stamped after
  the contradiction's own write can never be contradicted today: the
  contradiction's date is capped at its write, which is before the baseline.
  Planned: such an origin counts as just before the contradiction, unless the
  contradiction's writer backdated it (`baselineFor`, `contradictionAtB`).

Results: the window gains exactly the edges written in it and re-sent ahead of
`now` (`qualifiesBy_iff`), an edge first written after `now` stays outside
(`future_excludedBy`), a conflict fires iff two agents wrote and one write that
has happened is in the window (`conflictAtBy_isSome_iff`), none is lost
(`conflictAtBy_of_fixed`), and with no re-send ahead of `now` the answer is
today's (`conflictAtBy_eq_of_honest`). A contradiction qualifies under the
planned comparison exactly as the rule's two lines say (`admissibleB_iff`),
whatever qualified still does (`fires_of_old`, `contradictionAtB_of_old`),
what is new has a baseline ahead of its own write and no earlier date
(`new_only_if_ahead`), and a hit is sound (`contradictionAtB_sound`).

Left out: `high_risk_at` and `session_last_activity`, which are to read
`lastWriteBy` too and have no model. Evidence stamped ahead of a contradiction
still outweighs it: evidence may really be newer, and the edges cannot say.
-/

namespace Lambo.Conflict

variable {A : Type} [DecidableEq A]

/-! ## The conflict window -/

/-- `Edge::last_write_by(now)`: the edge's latest write that has happened by
`now`. A re-send stamped after `now` is not one. -/
def lastWriteBy (now : Int) (e : Edge A) : Int :=
  if e.lastReinforced ≤ now then lastWrite e else e.createdAt

/-- The edge as the window reads it at `now`: without a re-send that has not
happened yet. Its `lastWrite` is `lastWriteBy now e` (`lastWrite_seenBy`). -/
def seenBy (now : Int) (e : Edge A) : Edge A :=
  if e.lastReinforced ≤ now then e else { e with lastReinforced := e.createdAt }

/-- The planned `qualifying` test of `conflict_at_with`. -/
def qualifiesBy (lo : Int) (w : Option Nat) (now : Int) (e : Edge A) : Bool :=
  qualifies lo w now (seenBy now e)

omit [DecidableEq A] in
/-- The window, the newest write and its writer read `lastWriteBy`: it is the
latest write of the edge as `now` sees it. -/
theorem lastWrite_seenBy (now : Int) (e : Edge A) :
    lastWrite (seenBy now e) = lastWriteBy now e := by
  unfold seenBy lastWriteBy
  split
  · rfl
  · simp [lastWrite]

omit [DecidableEq A] in
theorem seenBy_of_le {now : Int} {e : Edge A} (h : e.lastReinforced ≤ now) :
    seenBy now e = e := by
  simp [seenBy, h]

omit [DecidableEq A] in
/-- **What the planned window adds.** An edge is in the planned window iff it
is in today's, or it was written inside the window and re-sent under a clock
ahead of `now`. So a re-send from a fast clock no longer hides the write. -/
theorem qualifiesBy_iff (lo : Int) (w : Option Nat) (now : Int) (e : Edge A) :
    qualifiesBy lo w now e = true ↔
      qualifies lo w now e = true ∨
        (now < e.lastReinforced ∧ e.ty.qualifying = true ∧
          windowStart lo w now ≤ e.createdAt ∧ e.createdAt ≤ now) := by
  have key : ∀ e' : Edge A, qualifies lo w now e' = true ↔
      e'.ty.qualifying = true ∧ lastWrite e' ≤ now ∧
        windowStart lo w now ≤ lastWrite e' := by
    intro e'
    simp [qualifies, and_assoc]
  have hty : (seenBy now e).ty = e.ty := by
    unfold seenBy
    split <;> rfl
  unfold qualifiesBy
  rw [key, key, lastWrite_seenBy, hty]
  generalize windowStart lo w now = s
  unfold lastWriteBy lastWrite
  by_cases hq : e.ty.qualifying = true
  · simp only [hq, true_and]
    split <;> omega
  · simp [hq]

omit [DecidableEq A] in
/-- An edge first written after `now` is outside the planned window, whenever
it was re-sent: it has not happened yet, and gets its window when the clock
reaches it. -/
theorem future_excludedBy (lo : Int) (w : Option Nat) (now : Int) (e : Edge A)
    (he : now < e.createdAt) : qualifiesBy lo w now e = false := by
  cases h : qualifiesBy lo w now e
  · rfl
  · rw [qualifiesBy_iff] at h
    rcases h with h | ⟨-, -, -, h⟩
    · rw [future_excluded lo w now e (by unfold lastWrite; omega)] at h
      exact absurd h (by decide)
    · omega

section Sorted

variable [Ord A]

/-- The planned `conflict_at_with`: today's agent set (`agentsOfFixed`), and
the newest write, its time and its named writer over the edges as `now` sees
them. -/
def conflictAtBy (lo : Int) (w : Option Nat) (now : Int) (tl : List (Interaction A))
    (es : List (Edge A)) : Option (Hit A) :=
  let agents := agentsOfFixed tl es
  if agents.length < 2 then none
  else
    match newestOf lo w now tl (es.map (seenBy now)) with
    | none => none
    | some (t, wr) => some ⟨sortAgents agents, wr, (now - t).toNat⟩

/-- **The planned conflict rule.** A conflict fires iff two distinct agents
are credited with the node's edges, as today, and one `Causal`/`Dependency`
write that has happened by `now` is inside the window. -/
theorem conflictAtBy_isSome_iff (lo : Int) (w : Option Nat) (now : Int)
    (tl : List (Interaction A)) (es : List (Edge A)) :
    (conflictAtBy lo w now tl es).isSome ↔
      2 ≤ (agentsOfFixed tl es).length ∧ ∃ e ∈ es, qualifiesBy lo w now e = true := by
  unfold conflictAtBy
  simp only
  split
  · rename_i hl
    simp only [Option.isSome_none, Bool.false_eq_true, false_iff, not_and]
    omega
  · rename_i hl
    split
    · rename_i hn
      rw [newestOf_none_iff] at hn
      simp only [Option.isSome_none, Bool.false_eq_true, false_iff, not_and]
      intro _ ⟨e, he, hq⟩
      have := hn (seenBy now e) (List.mem_map_of_mem he)
      unfold qualifiesBy at hq
      rw [this] at hq
      exact absurd hq (by decide)
    · rename_i t wr hn
      obtain ⟨e', he', hq, _⟩ := (newestOf_some lo w now tl _ t wr hn).1
      obtain ⟨e, he, rfl⟩ := List.mem_map.1 he'
      simp only [Option.isSome_some, true_iff]
      exact ⟨by omega, e, he, hq⟩

/-- The planned rule loses no conflict today's rule finds. -/
theorem conflictAtBy_of_fixed {lo : Int} {w : Option Nat} {now : Int}
    {tl : List (Interaction A)} {es : List (Edge A)}
    (h : (conflictAtFixed lo w now tl es).isSome) : (conflictAtBy lo w now tl es).isSome := by
  obtain ⟨hit, hh⟩ := Option.isSome_iff_exists.1 h
  obtain ⟨hlen, -, t, hn, -⟩ := conflictAtFixed_eq_some hh
  obtain ⟨e, he, hq, -⟩ := (newestOf_some lo w now tl es t hit.writer hn).1
  rw [conflictAtBy_isSome_iff]
  exact ⟨hlen, e, he, (qualifiesBy_iff lo w now e).2 (Or.inl hq)⟩

/-- With no re-send stamped after `now`, the planned rule gives today's
answer: verdict, agents, writer and age. So a write ahead of the clock gets
its whole window once the clock reaches it. -/
theorem conflictAtBy_eq_of_honest (lo : Int) (w : Option Nat) (now : Int)
    (tl : List (Interaction A)) (es : List (Edge A)) (h : ∀ e ∈ es, e.lastReinforced ≤ now) :
    conflictAtBy lo w now tl es = conflictAtFixed lo w now tl es := by
  have hm : es.map (seenBy now) = es :=
    (List.map_congr_left fun e he => seenBy_of_le (h e he)).trans (List.map_id es)
  unfold conflictAtBy
  rw [hm]
  rfl

/-- A dependency written 10 s ago and re-sent under a clock 400 s ahead: today
its latest write is after `now`, it is outside the window and nothing fires;
planned, the write 10 s ago counts and names the agent that made it. -/
example :
    let tl : List (Interaction Nat) := [⟨1, 1, 3500⟩, ⟨2, 2, 3590⟩]
    let es : List (Edge Nat) :=
      [derives 1 1 3500, ⟨2, .dependency, .concept 2, 3590, 4000, none⟩]
    conflictAtFixed lo₀ recencyWindow 3600 tl es = none ∧
      conflictAtBy lo₀ recencyWindow 3600 tl es = some ⟨[1, 2], 2, 10⟩ := by decide

/-- "An edge whose latest write is after `now` never qualifies" is today's
`future_excluded`, and false for the planned window: created 3590, re-sent
4000, read at 3600. -/
example :
    let e : Edge Nat := ⟨2, .dependency, .concept 2, 3590, 4000, none⟩
    (3600 : Int) < lastWrite e ∧ qualifies lo₀ recencyWindow 3600 e = false ∧
      qualifiesBy lo₀ recencyWindow 3600 e = true := by decide

end Sorted

/-! ## The baseline of a contradiction -/

/-- The baseline a `Contradicts` edge must beat. An origin dated after the
edge's own write counts as just before that write, unless the edge is
backdated: a concept exists before it is contradicted, so that order of
stamps means the clocks disagree. -/
def baselineFor (baseline : Int) (e : Edge A) : Int :=
  if e.createdAt < baseline ∧ declaredAt e = e.createdAt then e.createdAt - 1 else baseline

/-- Whether `d` is a qualifying contradiction at `now` under the planned
comparison: today's test against `d`'s own baseline. -/
def admissibleB (lo now : Int) (minAge : Option Nat) (baseline : Int)
    (tl : List (Interaction A)) (evs : List (Evidence A)) (d : Decl A) : Bool :=
  admissible lo now minAge (baselineFor baseline d.edge) tl evs d

/-- The planned `contradiction_at_with`: only the comparison changes. -/
def contradictionAtB (lo now : Int) (minAge : Option Nat) (baseline : Int)
    (tl : List (Interaction A)) (evs : List (Evidence A)) (decls : List (Decl A)) :
    Option (CHit A) :=
  (decls.foldl (selStep (admissibleB lo now minAge baseline tl evs)) none).map
    fun d => ⟨d.byId, (firstWriters tl d.edge).2, declaredAt d.edge⟩

omit [DecidableEq A] in
theorem baselineFor_le (baseline : Int) (e : Edge A) : baselineFor baseline e ≤ baseline := by
  unfold baselineFor
  split <;> omega

omit [DecidableEq A] in
theorem foldl_max_lt_iff (l : List (Evidence A)) (b x : Int) :
    l.foldl (fun m ev => max m (declaredAt ev.edge)) b < x ↔
      b < x ∧ ∀ ev ∈ l, declaredAt ev.edge < x := by
  induction l generalizing b with
  | nil => simp
  | cons y l ih =>
    have hmax : max b (declaredAt y.edge) < x ↔ b < x ∧ declaredAt y.edge < x := by omega
    simp only [List.foldl_cons, ih, List.mem_cons, forall_eq_or_imp, hmax, and_assoc]

/-- **The planned comparison.** A contradiction qualifies iff its source is a
concept of the session, it is written by `now`, it is dated strictly after
every eligible counting piece of evidence, and either it is dated after the
baseline or the baseline is ahead of its own write and it is not backdated. -/
theorem admissibleB_iff (lo now : Int) (minAge : Option Nat) (baseline : Int)
    (tl : List (Interaction A)) (evs : List (Evidence A)) (d : Decl A) :
    admissibleB lo now minAge baseline tl evs d = true ↔
      d.byIsConcept = true ∧ d.sameSession = true ∧ d.edge.createdAt ≤ now ∧
        (∀ ev ∈ evs, eligible lo now minAge ev = true → counts tl d ev = true →
          declaredAt ev.edge < declaredAt d.edge) ∧
        (baseline < declaredAt d.edge ∨
          (d.edge.createdAt < baseline ∧ declaredAt d.edge = d.edge.createdAt)) := by
  have hc := declaredAt_le_createdAt d.edge
  have hev : (∀ ev ∈ (evs.filter (eligible lo now minAge)).filter (counts tl d),
        declaredAt ev.edge < declaredAt d.edge) ↔
      ∀ ev ∈ evs, eligible lo now minAge ev = true → counts tl d ev = true →
        declaredAt ev.edge < declaredAt d.edge := by
    simp only [List.mem_filter, and_imp]
  simp only [admissibleB, admissible, latest, writtenBy, Bool.and_eq_true, decide_eq_true_eq,
    foldl_max_lt_iff, hev, baselineFor]
  split <;> constructor
  · rintro ⟨⟨⟨h1, h2⟩, h3⟩, -, h5⟩
    exact ⟨h1, h2, h3, h5, by omega⟩
  · rintro ⟨h1, h2, h3, h5, -⟩
    exact ⟨⟨⟨h1, h2⟩, h3⟩, by omega, h5⟩
  · rintro ⟨⟨⟨h1, h2⟩, h3⟩, h4, h5⟩
    exact ⟨h1, h2, h3, h5, Or.inl h4⟩
  · rintro ⟨h1, h2, h3, h5, h4⟩
    exact ⟨⟨⟨h1, h2⟩, h3⟩, by omega, h5⟩

/-- No warning is lost: a contradiction that qualifies today qualifies under
the planned comparison. -/
theorem fires_of_old {lo now : Int} {minAge : Option Nat} {baseline : Int}
    {tl : List (Interaction A)} {evs : List (Evidence A)} {d : Decl A}
    (h : admissible lo now minAge baseline tl evs d = true) :
    admissibleB lo now minAge baseline tl evs d = true := by
  have : latest lo now minAge (baselineFor baseline d.edge) tl evs d ≤
      latest lo now minAge baseline tl evs d :=
    foldl_max_mono _ (baselineFor_le baseline d.edge)
  simp only [admissibleB, admissible, Bool.and_eq_true, decide_eq_true_eq] at h ⊢
  exact ⟨h.1, by omega⟩

/-- Nothing new fires unless the clocks disagree: a contradiction that
qualifies only under the planned comparison was written before the baseline's
date and is not backdated. -/
theorem new_only_if_ahead {lo now : Int} {minAge : Option Nat} {baseline : Int}
    {tl : List (Interaction A)} {evs : List (Evidence A)} {d : Decl A}
    (hn : admissibleB lo now minAge baseline tl evs d = true)
    (ho : admissible lo now minAge baseline tl evs d = false) :
    d.edge.createdAt < baseline ∧ declaredAt d.edge = d.edge.createdAt := by
  by_cases hc : d.edge.createdAt < baseline ∧ declaredAt d.edge = d.edge.createdAt
  · exact hc
  · simp only [admissibleB, baselineFor, hc, ↓reduceIte] at hn
    rw [hn] at ho
    exact absurd ho (by decide)

/-- A node with a contradiction hit today has one under the planned rule. -/
theorem contradictionAtB_of_old {lo now : Int} {minAge : Option Nat} {baseline : Int}
    {tl : List (Interaction A)} {evs : List (Evidence A)} {decls : List (Decl A)}
    (h : (contradictionAt lo now minAge baseline tl evs decls).isSome) :
    (contradictionAtB lo now minAge baseline tl evs decls).isSome := by
  unfold contradictionAt at h
  unfold contradictionAtB
  rw [Option.isSome_map] at h ⊢
  obtain ⟨d, hd⟩ := Option.isSome_iff_exists.1 h
  rcases sel_fold_src _ decls none d hd with h' | ⟨hm, ha⟩
  · simp at h'
  · rw [Option.isSome_iff_ne_none]
    intro hnone
    have := ((sel_fold_none _ decls none).1 hnone).2 d hm
    rw [fires_of_old ha] at this
    exact absurd this (by decide)

/-- **A planned hit is sound.** It comes from a declaration of the list whose
source is a concept of the session, written by `now`, dated strictly after
every eligible counting piece of evidence and never after `now`; and it is
dated after the baseline, or the baseline is ahead of its own write and it is
dated at that write. -/
theorem contradictionAtB_sound {lo now : Int} {minAge : Option Nat} {baseline : Int}
    {tl : List (Interaction A)} {evs : List (Evidence A)} {decls : List (Decl A)} {h : CHit A}
    (hc : contradictionAtB lo now minAge baseline tl evs decls = some h) :
    ∃ d ∈ decls, d.byIsConcept = true ∧ d.sameSession = true ∧ d.edge.createdAt ≤ now ∧
      h.byId = d.byId ∧ h.writer = (firstWriters tl d.edge).2 ∧ h.date = declaredAt d.edge ∧
      h.date ≤ now ∧
      (baseline < h.date ∨ (d.edge.createdAt < baseline ∧ h.date = d.edge.createdAt)) ∧
      ∀ ev ∈ evs, eligible lo now minAge ev = true → counts tl d ev = true →
        declaredAt ev.edge < h.date := by
  unfold contradictionAtB at hc
  rw [Option.map_eq_some_iff] at hc
  obtain ⟨d, hd, rfl⟩ := hc
  rcases sel_fold_src _ decls none d hd with h' | ⟨hm, ha⟩
  · simp at h'
  · obtain ⟨h1, h2, h3, h4, h5⟩ := (admissibleB_iff lo now minAge baseline tl evs d).1 ha
    have hcr := declaredAt_le_createdAt d.edge
    exact ⟨d, hm, h1, h2, h3, rfl, rfl, rfl, by simp; omega, h5, h4⟩

/-- X's origin is stamped at t5000 by a clock that ran ahead; Y contradicts X
at t200. Today the contradiction never fires, at any `now`; planned, it does. -/
example : contradictionAt lo₀ 1000 (some 60) 5000 baseTl [] [baseDecl] = none ∧
    contradictionAt lo₀ 9000 (some 60) 5000 baseTl [] [baseDecl] = none ∧
    contradictionAtB lo₀ 1000 (some 60) 5000 baseTl [] [baseDecl] = some ⟨3, 3, 200⟩ := by
  decide

/-- The same contradiction backdated to t150 by its writer still loses to the
baseline ahead of it: its writer said it is about an earlier time. -/
example : contradictionAtB lo₀ 1000 (some 60) 5000 baseTl [] [contra 11 3 2 3 200 (some 150)] =
    none := by decide

/-- With the clocks in step the planned rule is today's: the base case, and
later evidence still outweighs. -/
example :
    contradictionAtB lo₀ 1000 (some 60) 0 baseTl baseEv [baseDecl] = some ⟨3, 3, 200⟩ ∧
    contradictionAtB lo₀ 1000 (some 60) 0 (baseTl ++ [⟨4, 4, 300⟩])
      (baseEv ++ [cite 12 4 4 300]) [baseDecl] = none := by decide

/-- Why a future date is capped at its own write and not at `now`: a
contradiction written at t200 and dated t5000, read at t1000, would count as
t1000 and beat evidence written at t300, until its date passed. Capped at its
write it is t200 and loses. -/
example :
    let d : Edge Nat := (contra 11 3 2 3 200 (some 5000)).edge
    let ev : Edge Nat := (cite 12 4 4 300).edge
    declaredAt ev < min (aboutTime d) 1000 ∧ declaredAt d < declaredAt ev := by decide

end Lambo.Conflict

import LamboProofs.Conflict.Contradiction

/-
# Writes stamped ahead of the clock (#305): the planned rule

Not in the Rust yet. `Detect.lean` and `Contradiction.lean` describe what
`conflict_at_with` and `contradiction_at_with` do today; this file states the
two changes #305 is to make to them, built on their definitions.

A write time after `now` comes from a clock that ran ahead and was corrected,
or from a lease that moved from a host whose clock ran ahead. Two things go
wrong today, and each gets one rule.

* **The conflict window.** An edge carries two stamps, its first write and its
  latest re-send. Today the later one decides, so when either is ahead of
  `now` the write that did happen is not seen. Planned: the write that counts
  is the larger of the two stamps that are not after `now`, or none when both
  are (`lastWriteBy`, `Edge::last_write_by`). The window test, the newest
  write and the instant its named writer is resolved at read it, and the agent
  set takes the writers at both stamps (`agentsOfBy`, `conflictAtBy`).
* **The baseline of a contradiction.** A concept whose origin is stamped after
  the contradiction's own write can never be contradicted today: the
  contradiction's date is capped at its write, which is before the baseline.
  Planned: such an origin counts as just before the contradiction, unless the
  contradiction's writer backdated it (`baselineFor`, `contradictionAtB`).

Results: the window gains exactly the edges with one stamp in it and the other
ahead of `now` (`qualifiesBy_iff`), an edge with both stamps ahead stays
outside (`future_excludedBy`), a conflict fires iff two agents wrote and one
write that has happened is in the window (`conflictAtBy_isSome_iff`), the named
writer made the write that counts and is one of the agents
(`conflictAtBy_writer`), no conflict is lost (`conflictAtBy_of_fixed`), and
with the stamps in order the answer is today's (`conflictAtBy_eq_of_honest`).
A contradiction qualifies as the rule's two lines say (`admissibleB_iff`),
whatever qualified still does (`fires_of_old`, `contradictionAtB_of_old`),
what is new has a baseline ahead of its own write and no earlier date
(`new_only_if_ahead`), and a hit is sound (`contradictionAtB_sound`).

Left out: `high_risk_at` and `session_last_activity`, which are to read
`lastWriteBy` too and have no model; the baseline of a demotion in
`src/canon/supersession.rs`, which this change does not reach and which errs
on the safe side (nothing is demoted); how a store rounds a stamp. Evidence
stamped ahead of a contradiction still outweighs it: evidence may really be
newer, and the edges cannot say.
-/

namespace Lambo.Conflict

open Lambo.Lib (two_le_length_iff)

variable {A : Type} [DecidableEq A]

/-! ## The conflict window -/

/-- `Edge::last_write_by(now)`: the edge's latest write that has happened by
`now`, the larger of its two stamps that are not after `now`; `none` when both
are after it. -/
def lastWriteBy (now : Int) (e : Edge A) : Option Int :=
  match decide (e.createdAt ≤ now), decide (e.lastReinforced ≤ now) with
  | true, true => some (lastWrite e)
  | true, false => some e.createdAt
  | false, true => some e.lastReinforced
  | false, false => none

/-- The planned `qualifying` test of `conflict_at_with`. -/
def qualifiesBy (lo : Int) (w : Option Nat) (now : Int) (e : Edge A) : Bool :=
  e.ty.qualifying && (lastWriteBy now e).any (fun t => decide (windowStart lo w now ≤ t))

/-- The edge with a stamp ahead of `now` moved to the other one, so that
today's definitions read the write that counts (`qualifies_seenBy`,
`lastWrite_seenBy`). -/
def seenBy (now : Int) (e : Edge A) : Edge A :=
  if e.lastReinforced ≤ now then
    if e.createdAt ≤ now then e else { e with createdAt := e.lastReinforced }
  else { e with lastReinforced := e.createdAt }

omit [DecidableEq A] in
theorem qualifies_seenBy (lo : Int) (w : Option Nat) (now : Int) (e : Edge A) :
    qualifies lo w now (seenBy now e) = qualifiesBy lo w now e := by
  unfold qualifies qualifiesBy seenBy lastWriteBy
  by_cases hr : e.lastReinforced ≤ now <;> by_cases hc : e.createdAt ≤ now <;>
    simp [hr, hc, lastWrite, Int.max_le]

omit [DecidableEq A] in
theorem lastWrite_seenBy {lo : Int} {w : Option Nat} {now : Int} {e : Edge A}
    (h : qualifiesBy lo w now e = true) :
    lastWriteBy now e = some (lastWrite (seenBy now e)) := by
  unfold qualifiesBy lastWriteBy at h
  unfold seenBy lastWriteBy
  by_cases hr : e.lastReinforced ≤ now <;> by_cases hc : e.createdAt ≤ now <;>
    simp [hr, hc, lastWrite] at h ⊢

omit [DecidableEq A] in
/-- **What the planned window adds.** An edge is in the planned window iff it
is in today's, or its later stamp is ahead of `now` and the other is inside
the window. So a stamp from a fast clock, on the first write or on a re-send,
no longer hides the other write. -/
theorem qualifiesBy_iff (lo : Int) (w : Option Nat) (now : Int) (e : Edge A) :
    qualifiesBy lo w now e = true ↔
      qualifies lo w now e = true ∨
        (e.ty.qualifying = true ∧ now < lastWrite e ∧
          ((windowStart lo w now ≤ e.createdAt ∧ e.createdAt ≤ now) ∨
            (windowStart lo w now ≤ e.lastReinforced ∧ e.lastReinforced ≤ now))) := by
  unfold qualifiesBy qualifies lastWriteBy
  generalize windowStart lo w now = s
  by_cases hq : e.ty.qualifying = true <;> by_cases hr : e.lastReinforced ≤ now <;>
    by_cases hc : e.createdAt ≤ now <;>
    simp only [hq, hr, hc, decide_true, decide_false, Option.any_some, Option.any_none,
      Bool.true_and, Bool.false_and, Bool.and_eq_true, decide_eq_true_eq, true_and, false_and,
      and_true, and_false, or_false, false_or, Bool.false_eq_true, false_iff] <;>
    unfold lastWrite <;> omega

omit [DecidableEq A] in
/-- An edge whose two stamps are both after `now` is outside the planned
window: nothing of it has happened yet, and it gets its window when the clock
reaches a stamp. -/
theorem future_excludedBy (lo : Int) (w : Option Nat) (now : Int) (e : Edge A)
    (hc : now < e.createdAt) (hr : now < e.lastReinforced) : qualifiesBy lo w now e = false := by
  have h1 : ¬ e.createdAt ≤ now := by omega
  have h2 : ¬ e.lastReinforced ≤ now := by omega
  simp [qualifiesBy, lastWriteBy, h1, h2]

/-- The edge with its earlier stamp first, so that today's agent set, which
reads the first write and the later stamp, reads both. -/
def inOrder (e : Edge A) : Edge A :=
  if e.createdAt ≤ e.lastReinforced then e
  else { e with createdAt := e.lastReinforced, lastReinforced := e.createdAt }

/-- The planned agent set: every edge's writers at its first write and at its
latest re-send (`mem_agentsOfBy`). Today a re-send stamped before the first
write credits nobody. -/
def agentsOfBy (tl : List (Interaction A)) (es : List (Edge A)) : List A :=
  agentsOfFixed tl (es.map inOrder)

theorem mem_agentsOfBy (tl : List (Interaction A)) (es : List (Edge A)) (x : A) :
    x ∈ agentsOfBy tl es ↔ ∃ e ∈ es, e.ty.excluded = false ∧
      (x ∈ (attributeAt tl e.source e.createdAt).1 ∨
        x ∈ (attributeAt tl e.source e.lastReinforced).1) := by
  have key : ∀ e : Edge A, ((inOrder e).ty.excluded = false ∧ x ∈ candidatesOf tl (inOrder e)) ↔
      (e.ty.excluded = false ∧ (x ∈ (attributeAt tl e.source e.createdAt).1 ∨
        x ∈ (attributeAt tl e.source e.lastReinforced).1)) := by
    intro e
    rw [mem_candidatesOf]
    unfold inOrder creatorsOf writersOf lastWrite
    split
    · rename_i h
      rw [Int.max_eq_left h]
    · rename_i h
      simp only
      rw [Int.max_eq_left (by omega)]
      exact and_congr_right fun _ => or_comm
  unfold agentsOfBy
  rw [mem_agentsOfFixed]
  constructor
  · rintro ⟨e', he', h⟩
    obtain ⟨e, he, rfl⟩ := List.mem_map.1 he'
    exact ⟨e, he, (key e).1 h⟩
  · rintro ⟨e, he, h⟩
    exact ⟨inOrder e, List.mem_map_of_mem he, (key e).2 h⟩

section Sorted

variable [Ord A]

/-- The planned `conflict_at_with`: the agents at both stamps, and the newest
write that has happened, its time and its named writer. -/
def conflictAtBy (lo : Int) (w : Option Nat) (now : Int) (tl : List (Interaction A))
    (es : List (Edge A)) : Option (Hit A) :=
  let agents := agentsOfBy tl es
  if agents.length < 2 then none
  else
    match newestOf lo w now tl (es.map (seenBy now)) with
    | none => none
    | some (t, wr) => some ⟨sortAgents agents, wr, (now - t).toNat⟩

/-- **The planned conflict rule.** A conflict fires iff two distinct agents
are credited with the node's edges, at either stamp of an edge and at any age,
and one `Causal`/`Dependency` write that has happened by `now` is inside the
window. -/
theorem conflictAtBy_isSome_iff (lo : Int) (w : Option Nat) (now : Int)
    (tl : List (Interaction A)) (es : List (Edge A)) :
    (conflictAtBy lo w now tl es).isSome ↔
      2 ≤ (agentsOfBy tl es).length ∧ ∃ e ∈ es, qualifiesBy lo w now e = true := by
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
      rw [qualifies_seenBy, hq] at this
      exact absurd this (by decide)
    · rename_i t wr hn
      obtain ⟨e', he', hq, _⟩ := (newestOf_some lo w now tl _ t wr hn).1
      obtain ⟨e, he, rfl⟩ := List.mem_map.1 he'
      rw [qualifies_seenBy] at hq
      simp only [Option.isSome_some, true_iff]
      exact ⟨by omega, e, he, hq⟩

/-- **The named writer made the write that counts, and is one of the agents.**
A hit's writer and age are those of one edge in the window at its
`last_write_by`, and the writer is in the hit's agents. -/
theorem conflictAtBy_writer {lo : Int} {w : Option Nat} {now : Int}
    {tl : List (Interaction A)} {es : List (Edge A)} {h : Hit A}
    (hc : conflictAtBy lo w now tl es = some h) :
    h.writer ∈ h.agents ∧ ∃ e ∈ es, ∃ t, qualifiesBy lo w now e = true ∧
      lastWriteBy now e = some t ∧ h.writer = (attributeAt tl e.source t).2 ∧
      h.secondsAgo = (now - t).toNat := by
  unfold conflictAtBy at hc
  simp only at hc
  split at hc
  · cases hc
  · split at hc
    · cases hc
    · rename_i t wr hn
      cases hc
      obtain ⟨e', he', hq, ht, hw⟩ := (newestOf_some lo w now tl _ t wr hn).1
      obtain ⟨e, he, rfl⟩ := List.mem_map.1 he'
      rw [qualifies_seenBy] at hq
      have hl := lastWrite_seenBy hq
      have hs : (seenBy now e).source = e.source := by
        unfold seenBy
        split
        · split <;> rfl
        · rfl
      have hwr : wr = (attributeAt tl e.source t).2 := by rw [← hw, writersOf, hs, ht]
      rw [ht] at hl
      refine ⟨?_, e, he, t, hq, hl, hwr, rfl⟩
      have hx : e.ty.excluded = false := by
        cases hx : e.ty.excluded
        · rfl
        · rw [qualifiesBy, Bool.and_eq_true] at hq
          rw [EdgeType.excluded_false_of_qualifying hq.1] at hx
          cases hx
      have hor : t = e.createdAt ∨ t = e.lastReinforced := by
        unfold lastWriteBy at hl
        split at hl
        · cases hl; unfold lastWrite; omega
        · cases hl; exact Or.inl rfl
        · cases hl; exact Or.inr rfl
        · cases hl
      show wr ∈ sortAgents (agentsOfBy tl es)
      rw [(sortAgents_perm _).mem_iff, mem_agentsOfBy, hwr]
      refine ⟨e, he, hx, ?_⟩
      rcases hor with rfl | rfl
      · exact Or.inl (attributeAt_named_mem _ _ _)
      · exact Or.inr (attributeAt_named_mem _ _ _)

/-- The planned rule loses no conflict today's rule finds. -/
theorem conflictAtBy_of_fixed {lo : Int} {w : Option Nat} {now : Int}
    {tl : List (Interaction A)} {es : List (Edge A)}
    (h : (conflictAtFixed lo w now tl es).isSome) : (conflictAtBy lo w now tl es).isSome := by
  obtain ⟨⟨a, b, hab, ⟨e, he, hx, ha⟩, ⟨f, hf, hy, hb⟩⟩, g, hg, hq⟩ :=
    (conflictAtFixed_isSome_iff lo w now tl es).1 h
  have sub : ∀ (d : Edge A) (x : A), x ∈ candidatesOf tl d →
      x ∈ (attributeAt tl d.source d.createdAt).1 ∨
        x ∈ (attributeAt tl d.source d.lastReinforced).1 := by
    intro d x hx
    rcases (mem_candidatesOf _ _ _).1 hx with hx | hx
    · exact Or.inl hx
    · unfold writersOf lastWrite at hx
      rcases Int.le_total d.createdAt d.lastReinforced with hle | hle
      · rw [Int.max_eq_left hle] at hx; exact Or.inr hx
      · rw [Int.max_eq_right hle] at hx; exact Or.inl hx
  rw [conflictAtBy_isSome_iff]
  refine ⟨?_, g, hg, (qualifiesBy_iff lo w now g).2 (Or.inl hq)⟩
  refine (two_le_length_iff (agentsOfFixed_nodup tl _)).2 ⟨a, ?_, b, ?_, hab⟩
  · exact (mem_agentsOfBy tl es a).2 ⟨e, he, hx, sub e a ha⟩
  · exact (mem_agentsOfBy tl es b).2 ⟨f, hf, hy, sub f b hb⟩

/-- With no re-send stamped before its first write or after `now`, the
planned rule gives today's answer: verdict, agents, writer and age. So a write
ahead of the clock gets its whole window once the clock reaches it. -/
theorem conflictAtBy_eq_of_honest (lo : Int) (w : Option Nat) (now : Int)
    (tl : List (Interaction A)) (es : List (Edge A))
    (h : ∀ e ∈ es, e.createdAt ≤ e.lastReinforced ∧ e.lastReinforced ≤ now) :
    conflictAtBy lo w now tl es = conflictAtFixed lo w now tl es := by
  have hm : es.map (seenBy now) = es :=
    (List.map_congr_left fun e he => by
      have := h e he
      simp [seenBy, this.2, Int.le_trans this.1 this.2]).trans (List.map_id es)
  have ho : es.map inOrder = es :=
    (List.map_congr_left fun e he => by simp [inOrder, (h e he).1]).trans (List.map_id es)
  unfold conflictAtBy agentsOfBy
  rw [hm, ho]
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

/-- The same with the fast clock on the first write: agent 1 wrote the
dependency at 4000, agent 2 re-sent it 5 s ago under an honest clock, and the
re-send is the stamp the edge keeps. The write that counts is the re-send, and
its writer is in the agent set, which today reads the instant 4000 alone. A
rule that only drops a re-send ahead of `now` still reads 4000 here and finds
nothing. -/
example :
    let tl : List (Interaction Nat) := [⟨1, 1, 3500⟩, ⟨2, 1, 4000⟩, ⟨3, 2, 3595⟩]
    let e : Edge Nat := ⟨2, .dependency, .concept 1, 4000, 3595, none⟩
    lastWriteBy 3600 e = some 3595 ∧ agentsOfFixed tl [derives 1 1 3500, e] = [1] ∧
      conflictAtFixed lo₀ recencyWindow 3600 tl [derives 1 1 3500, e] = none ∧
      conflictAtBy lo₀ recencyWindow 3600 tl [derives 1 1 3500, e] = some ⟨[1, 2], 2, 5⟩ := by
  decide

/-- "An edge whose latest write is after `now` never qualifies" is today's
`future_excluded`, and false for the planned window, whichever stamp is the
one ahead. -/
example :
    let e : Edge Nat := ⟨2, .dependency, .concept 2, 3590, 4000, none⟩
    let e' : Edge Nat := ⟨2, .dependency, .concept 2, 4000, 3590, none⟩
    (3600 : Int) < lastWrite e ∧ (3600 : Int) < lastWrite e' ∧
      qualifies lo₀ recencyWindow 3600 e = false ∧ qualifies lo₀ recencyWindow 3600 e' = false ∧
      qualifiesBy lo₀ recencyWindow 3600 e = true ∧
      qualifiesBy lo₀ recencyWindow 3600 e' = true := by decide

/-- `conflictAtBy_eq_of_honest` needs the stamps in order: agent 2's re-send
is stamped before agent 1's first write, both by `now`. Today it credits
nobody; planned, it joins the set and the conflict fires. -/
example :
    let tl : List (Interaction Nat) := [⟨1, 1, 3598⟩, ⟨2, 2, 3590⟩]
    let es : List (Edge Nat) := [⟨1, .dependency, .concept 1, 3598, 3590, none⟩]
    conflictAtFixed lo₀ recencyWindow 3600 tl es = none ∧
      conflictAtBy lo₀ recencyWindow 3600 tl es = some ⟨[1, 2], 1, 2⟩ := by decide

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

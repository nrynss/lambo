import LamboProofs.TopK
import LamboProofs.Fit
import LamboProofs.Dispatch

/-
# Where an unfound pillar is shown (#280): the planned rule

Not in the Rust yet. `Order.lean` and `TopK.lean` describe how recall chooses
its hits: Canonical members first, then the score, forced members never cut.
That stays. This file states the step #280 is to add after the choice, on the
final list of shown hits: a load-bearing hit that no query leg found is shown
after the hits a leg did find. The set of hits is the same, and so are the
warnings each structured hit carries. There is no relevance gate.

`presentOrder found movable` is `present_order`: with `last` the last found
hit, the hits up to `last` that are not movable, then those that are, then
the hits after `last`, each part in its order. `movable` is the rule that
says which hits may move (`Facts`): load-bearing, not found, with a vector of
its own, contradicting no shown hit, not the newer side of a suspected pair
with a shown hit, and with nothing the query found that directly depends on
it. The last clause keeps a pillar the query's own match rests on where it is;
"depends on" is `Edge::dependence`, the edges the ⚑ line counts, so the child
of a `Hierarchical` edge depends on its parent. A member skipped as redundant
with a shown hit (`skip_redundant`) counts in both places when the query found
it: the kept copy then counts as found, and what the skipped one depends on
stays (`foundHits`).
`shownOrder` is the step with its switch: it runs only when the legs are
known, the vector leg scored a candidate and the answer is not a traversal.

Results, for any `found` and `movable`: the step is a permutation
(`presentOrder_perm`); no movable hit stands ahead of a found one, when a
found hit is not movable (`presentOrder_found_first`); the hits that are not
movable keep their order, and so do the movable ones
(`presentOrder_kept_order`); nothing changes when nothing is found or nothing
is movable (`presentOrder_id`); a hit that is not movable never moves down
(`presentOrder_never_down`). For the rule: no unfound pillar it may move
stands ahead of a found hit (`shownOrder_found_first`), and a pillar that
something the query found depends on never moves down
(`depended_pillar_never_down`).

Left out: `layered::merge`, which is to rank by the position before the step
and apply the step itself, and which has no graph, so the facts behind
`movable` have to travel with each hit; how `found` is read for a merged
group; the text of the MCP answer. A moved pillar can leave the context (the
examples at the end), and the ⚑, conflict and reservation lines of that text
name no concept. So one more line is to name each moved pillar outside the
context by its id and repeat its other warnings.
-/

namespace Lambo.TopK

variable {ι : Type}

/-! ## The order -/

/-- The shown hits up to and including the last found one; empty when none is
found. -/
def upTo (found : ι → Bool) : List ι → List ι
  | [] => []
  | x :: xs => if found x || xs.any found then x :: upTo found xs else []

/-- The shown hits after the last found one; all of them when none is found. -/
def afterLast (found : ι → Bool) : List ι → List ι
  | [] => []
  | x :: xs => if found x || xs.any found then afterLast found xs else x :: xs

/-- `present_order(found, movable)` over the final list of shown hits. -/
def presentOrder (found movable : ι → Bool) (l : List ι) : List ι :=
  (upTo found l).filter (fun x => !movable x) ++ (upTo found l).filter movable ++
    afterLast found l

theorem upTo_append_afterLast (found : ι → Bool) :
    ∀ l : List ι, upTo found l ++ afterLast found l = l
  | [] => rfl
  | x :: xs => by
    unfold upTo afterLast
    split
    · simp [upTo_append_afterLast found xs]
    · rfl

theorem afterLast_not_found (found : ι → Bool) :
    ∀ (l : List ι), ∀ x ∈ afterLast found l, found x = false
  | [], _, h => by simp [afterLast] at h
  | y :: ys, x, h => by
    unfold afterLast at h
    split at h
    · exact afterLast_not_found found ys x h
    · rename_i hc
      simp only [Bool.or_eq_true, List.any_eq_true, not_or, not_exists, not_and,
        Bool.not_eq_true] at hc
      rcases List.mem_cons.1 h with rfl | hx
      · exact hc.1
      · exact hc.2 x hx

/-- With a found hit in `s`, everything before `s` is up to the last found
hit. -/
theorem split_of_found (found : ι → Bool) {s : List ι} (hs : s.any found = true) :
    ∀ p : List ι, upTo found (p ++ s) = p ++ upTo found s ∧
      afterLast found (p ++ s) = afterLast found s
  | [] => ⟨rfl, rfl⟩
  | x :: xs => by
    have ih := split_of_found found hs xs
    have hany : (xs ++ s).any found = true := by simp [List.any_append, hs]
    simp only [List.cons_append, upTo, afterLast, hany, Bool.or_true, ↓reduceIte, ih.1, ih.2,
      and_self]

/-- With no found hit in `s`, all of `s` is after the last found hit. -/
theorem split_of_not_found (found : ι → Bool) {s : List ι} (hs : s.any found = false) :
    ∀ p : List ι, upTo found (p ++ s) = upTo found p ∧
      afterLast found (p ++ s) = afterLast found p ++ s
  | [] => by
    cases s with
    | nil => exact ⟨rfl, rfl⟩
    | cons y ys =>
      have : (found y || ys.any found) = false := by simpa using hs
      simp [upTo, afterLast, this]
  | x :: xs => by
    have ih := split_of_not_found found hs xs
    have hany : (xs ++ s).any found = xs.any found := by simp [List.any_append, hs]
    simp only [List.cons_append, upTo, afterLast, hany, ih.1, ih.2]
    split <;> simp

/-- **The step loses and adds no hit.** The shown hits are the same hits in
another order, so every warning a structured hit carries is kept. -/
theorem presentOrder_perm (found movable : ι → Bool) (l : List ι) :
    (presentOrder found movable l).Perm l := by
  have h := List.filter_append_perm (fun x => !movable x) (upTo found l)
  have e : (upTo found l).filter (fun x => !!movable x) = (upTo found l).filter movable := by
    congr 1
    funext x
    simp
  rw [e] at h
  have := h.append_right (afterLast found l)
  rwa [upTo_append_afterLast] at this

theorem pairwise_of_left {R : ι → ι → Prop} :
    ∀ {l : List ι}, (∀ a ∈ l, ∀ b, R a b) → l.Pairwise R
  | [], _ => List.Pairwise.nil
  | x :: _, h => List.Pairwise.cons (fun b _ => h x (List.mem_cons_self) b)
      (pairwise_of_left fun a ha b => h a (List.mem_cons_of_mem _ ha) b)

theorem pairwise_of_right {R : ι → ι → Prop} :
    ∀ {l : List ι}, (∀ b ∈ l, ∀ a, R a b) → l.Pairwise R
  | [], _ => List.Pairwise.nil
  | x :: _, h => List.Pairwise.cons (fun b hb => h b (List.mem_cons_of_mem _ hb) x)
      (pairwise_of_right fun b hb a => h b (List.mem_cons_of_mem _ hb) a)

/-- **No movable hit stands ahead of a found one**, when a found hit is not
movable: of two shown hits, the one behind a movable hit was not found. -/
theorem presentOrder_found_first (found movable : ι → Bool)
    (hfm : ∀ x, found x = true → movable x = false) (l : List ι) :
    (presentOrder found movable l).Pairwise (fun a b => movable a = true → found b = false) := by
  unfold presentOrder
  rw [List.pairwise_append, List.pairwise_append]
  refine ⟨⟨?_, ?_, ?_⟩, ?_, ?_⟩
  · exact pairwise_of_left fun a ha b hm => by
      have := (List.mem_filter.1 ha).2
      simp [hm] at this
  · exact pairwise_of_right fun b hb a _ => by
      have := (List.mem_filter.1 hb).2
      cases hf : found b
      · rfl
      · rw [hfm b hf] at this
        cases this
  · intro a ha b _ hm
    have := (List.mem_filter.1 ha).2
    simp [hm] at this
  · exact pairwise_of_right fun b hb a _ => afterLast_not_found found l b hb
  · intro a _ b hb _
    exact afterLast_not_found found l b hb

/-- **Each kind keeps its order.** The hits that are not movable are in the
order they had, and so are the movable ones: among found hits the order is
still Canonical-first. -/
theorem presentOrder_kept_order (found movable : ι → Bool) (l : List ι) :
    (presentOrder found movable l).filter (fun x => !movable x) =
        l.filter (fun x => !movable x) ∧
      (presentOrder found movable l).filter movable = l.filter movable := by
  have hl := upTo_append_afterLast found l
  have h1 : ((upTo found l).filter movable).filter (fun x => !movable x) = [] := by
    rw [List.filter_eq_nil_iff]
    intro a ha
    simp [(List.mem_filter.1 ha).2]
  have h2 : ((upTo found l).filter (fun x => !movable x)).filter movable = [] := by
    rw [List.filter_eq_nil_iff]
    intro a ha
    have := (List.mem_filter.1 ha).2
    simpa using this
  constructor
  · conv => rhs; rw [← hl]
    simp only [presentOrder, List.filter_append, h1, List.filter_filter, Bool.and_self,
      List.append_nil]
  · conv => rhs; rw [← hl]
    simp only [presentOrder, List.filter_append, h2, List.filter_filter, Bool.and_self,
      List.nil_append]

/-- **No other recall changes.** With no found hit, or no movable one, the
order is today's. -/
theorem presentOrder_id (found movable : ι → Bool) (l : List ι)
    (h : (∀ x ∈ l, found x = false) ∨ (∀ x ∈ l, movable x = false)) :
    presentOrder found movable l = l := by
  rcases h with h | h
  · have hany : l.any found = false := by
      rw [List.any_eq_false]
      intro x hx
      simp [h x hx]
    have := split_of_not_found found hany []
    simp only [List.nil_append, upTo, afterLast] at this
    simp [presentOrder, this.1, this.2]
  · have hsub : ∀ x ∈ upTo found l, movable x = false := fun x hx =>
      h x (by rw [← upTo_append_afterLast found l]; exact List.mem_append_left _ hx)
    have h1 : (upTo found l).filter (fun x => !movable x) = upTo found l := by
      rw [List.filter_eq_self]
      intro a ha
      simp [hsub a ha]
    have h2 : (upTo found l).filter movable = [] := by
      rw [List.filter_eq_nil_iff]
      intro a ha
      simp [hsub a ha]
    rw [presentOrder, h1, h2, List.append_nil, upTo_append_afterLast]

/-- **A hit that is not movable never moves down.** The hits shown ahead of
it are hits that were ahead of it, in their order, or the same hits. -/
theorem presentOrder_never_down (found movable : ι → Bool) (pre' post' : List ι) (h : ι)
    (hm : movable h = false) :
    ∃ pre post, presentOrder found movable (pre' ++ h :: post') = pre ++ h :: post ∧
      (pre.Sublist pre' ∨ pre.Perm pre') := by
  cases hs : (h :: post').any found with
  | true =>
    obtain ⟨h1, h2⟩ := split_of_found found hs pre'
    have hu : upTo found (h :: post') = h :: upTo found post' := by
      have : (found h || post'.any found) = true := by simpa using hs
      simp [upTo, this]
    refine ⟨pre'.filter (fun x => !movable x),
      (upTo found post').filter (fun x => !movable x) ++
        (pre' ++ h :: upTo found post').filter movable ++ afterLast found (h :: post'),
      ?_, Or.inl List.filter_sublist⟩
    simp [presentOrder, h1, h2, hu, List.filter_append, hm]
  | false =>
    obtain ⟨h1, h2⟩ := split_of_not_found found hs pre'
    refine ⟨presentOrder found movable pre', post', ?_, Or.inr (presentOrder_perm _ _ _)⟩
    simp [presentOrder, h1, h2]

/-! ## Which hits may move -/

/-- What the step reads about the shown hits, which are node ids. -/
structure Facts where
  /-- The keyword leg found it (`legs[h].keyword`). -/
  keyword : Nat → Bool
  /-- The vector leg found it (`legs[h].vector`). -/
  vector : Nat → Bool
  /-- It is the query's exact name (`graph.name_target(&query.query)`). -/
  exactName : Nat → Bool
  /-- The members skipped as redundant with it (`skipped_redundant`); none
  with `skip_redundant` off. -/
  skippedFor : Nat → List Nat
  /-- It carries the load-bearing line. -/
  loadBearing : Nat → Bool
  /-- It has a vector of its own. -/
  hasVector : Nat → Bool
  /-- `contradicts a b`: `a` contradicts `b`. -/
  contradicts : Nat → Nat → Bool
  /-- `newerOf a b`: `a` is the `possibly_superseded_by` of `b`. -/
  newerOf : Nat → Nat → Bool
  /-- The graph's edges. -/
  edges : List Dispatch.Edge

/-- The query found this member itself: a query leg did, or it is the query's
exact name. -/
def Facts.foundItself (f : Facts) (h : Nat) : Bool := f.keyword h || f.vector h || f.exactName h

/-- `found(h)`: the query found `h`, or a member skipped as redundant with
it. -/
def Facts.found (f : Facts) (h : Nat) : Bool :=
  f.foundItself h || (f.skippedFor h).any f.foundItself

/-- `g` directly depends on `h`: some edge has `h` as its pillar and `g` as
its dependent (`Edge::dependence`). -/
def Facts.dependsOn (f : Facts) (g h : Nat) : Bool :=
  f.edges.any (fun e => e.dependence == some (h, g))

/-- What the query found that can hold a pillar: the shown hits that count as
found, and the members skipped as redundant with a shown hit that the query
found themselves. -/
def Facts.foundHits (f : Facts) (shown : List Nat) : List Nat :=
  shown.filter f.found ++ (shown.flatMap f.skippedFor).filter f.foundItself

/-- `movable(h)` among the shown hits: a load-bearing hit no leg found, with
a vector, that contradicts no shown hit, is not the newer side of a suspected
pair with a shown hit, and that nothing in `foundHits` directly depends on. -/
def Facts.movable (f : Facts) (shown : List Nat) (h : Nat) : Bool :=
  f.loadBearing h && !f.found h && f.hasVector h &&
    !shown.any (fun g => f.contradicts h g) && !shown.any (fun g => f.newerOf h g) &&
    !(f.foundHits shown).any (fun g => f.dependsOn g h)

/-- The step as recall is to apply it, once, on the final list. `runs`: the
legs are known, some candidate has a vector score, and the answer is not a
traversal. Otherwise nothing moves. -/
def shownOrder (f : Facts) (runs : Bool) (l : List Nat) : List Nat :=
  if runs then presentOrder f.found (f.movable l) l else l

/-- **No unfound pillar the step may move is shown ahead of a found hit.** -/
theorem shownOrder_found_first (f : Facts) (l : List Nat) :
    (shownOrder f true l).Pairwise (fun a b => f.movable l a = true → f.found b = false) :=
  presentOrder_found_first f.found (f.movable l)
    (fun x hx => by simp [Facts.movable, hx]) l

/-- **A pillar that something the query found depends on never moves down.**
If `g`, a shown found hit or a found copy skipped for a shown hit, directly
depends on `h`, the hits shown ahead of `h` are hits that were ahead of it, in
their order, or the same hits: its block keeps its place in the token
budget. -/
theorem depended_pillar_never_down (f : Facts) (runs : Bool) (pre' post' : List Nat) (h g : Nat)
    (hg : g ∈ f.foundHits (pre' ++ h :: post')) (hd : f.dependsOn g h = true) :
    ∃ pre post, shownOrder f runs (pre' ++ h :: post') = pre ++ h :: post ∧
      (pre.Sublist pre' ∨ pre.Perm pre') := by
  unfold shownOrder
  cases runs with
  | false => exact ⟨pre', post', rfl, Or.inl (List.Sublist.refl _)⟩
  | true =>
    refine presentOrder_never_down _ _ pre' post' h ?_
    have : (f.foundHits (pre' ++ h :: post')).any (fun g => f.dependsOn g h) = true :=
      List.any_eq_true.2 ⟨g, hg, hd⟩
    simp [Facts.movable, this]

/-! ## Cases

Hits are numbers. `0` is a pillar with a vector that no leg found; `1`, `2`
and `3` are hits the vector leg found; `4` is another hit no leg found. -/

/-- No leg found `0` and `4`; `0` is load-bearing; nothing contradicts,
supersedes or depends, and nothing was skipped. -/
def exFacts : Facts where
  keyword := fun _ => false
  vector := fun i => i == 1 || i == 2 || i == 3
  exactName := fun _ => false
  skippedFor := fun _ => []
  loadBearing := fun i => i == 0
  hasVector := fun _ => true
  contradicts := fun _ _ => false
  newerOf := fun _ _ => false
  edges := []

/-- The issue: the unfound pillar is shown after the hits the query found,
and ahead of what stood after the last of them. Without the evidence (no
vector leg, a traversal) nothing moves. -/
example : shownOrder exFacts true [0, 1, 2, 4] = [1, 2, 0, 4] ∧
    shownOrder exFacts false [0, 1, 2, 4] = [0, 1, 2, 4] := by decide

/-- A pillar the query found, one named exactly, one without a vector, one
that contradicts a shown hit and one that is the newer side of a shown pair
each stay first. -/
example :
    shownOrder { exFacts with keyword := fun i => i == 0 } true [0, 1, 2] = [0, 1, 2] ∧
    shownOrder { exFacts with exactName := fun i => i == 0 } true [0, 1, 2] = [0, 1, 2] ∧
    shownOrder { exFacts with hasVector := fun i => i != 0 } true [0, 1, 2] = [0, 1, 2] ∧
    shownOrder { exFacts with contradicts := fun a b => a == 0 && b == 2 } true [0, 1, 2] =
      [0, 1, 2] ∧
    shownOrder { exFacts with newerOf := fun a b => a == 0 && b == 1 } true [0, 1, 2] =
      [0, 1, 2] := by decide

/-- The query is about `1`, which depends on the pillar `0`: the pillar
stays where it is. A dependent that is neither shown nor skipped for a shown
hit, or that no leg found, does not hold it. -/
example :
    shownOrder { exFacts with edges := [⟨1, 0, .dependency, 5⟩] } true [0, 1, 2] = [0, 1, 2] ∧
    shownOrder { exFacts with edges := [⟨3, 0, .dependency, 5⟩] } true [0, 1, 2] = [1, 2, 0] ∧
    shownOrder { exFacts with edges := [⟨4, 0, .dependency, 5⟩] } true [0, 1, 2, 4] =
      [1, 2, 0, 4] := by decide

/-- The edge's type says which end depends. A `Hierarchical` edge runs from
the parent to the child, and the child rests on the parent: the pillar `0`
with the found child `1` stays, though no edge runs from `1` to `0`. The
other way round, `0` is the child or the one that depends, and nothing holds
it; nor does an edge of a type that declares no dependence. -/
example :
    shownOrder { exFacts with edges := [⟨0, 1, .hierarchical, 5⟩] } true [0, 1, 2] = [0, 1, 2] ∧
    shownOrder { exFacts with edges := [⟨1, 0, .hierarchical, 5⟩] } true [0, 1, 2] = [1, 2, 0] ∧
    shownOrder { exFacts with edges := [⟨0, 1, .dependency, 5⟩] } true [0, 1, 2] = [1, 2, 0] ∧
    shownOrder { exFacts with edges := [⟨1, 0, .semantic, 5⟩] } true [0, 1, 2] = [1, 2, 0] := by
  decide

/-- With `skip_redundant` on, `3` was found and skipped as a copy of the
pillar `0`, which no leg found. The pillar is all the answer shows of `3`, so
it counts as found and stays first; read by its own legs alone it would move
behind `1` and `2`. A skipped copy no leg found changes nothing. -/
example :
    let f := { exFacts with skippedFor := fun i => if i = 0 then [3] else [] }
    let g := { exFacts with skippedFor := fun i => if i = 0 then [4] else [] }
    f.foundItself 0 = false ∧ shownOrder f true [0, 1, 2] = [0, 1, 2] ∧
      shownOrder g true [0, 1, 2] = [1, 2, 0] := by decide

/-- `3` was found and skipped as a copy of the shown hit `1`, and `3` depends
on the pillar `0`. The answer shows `1` for it, so the pillar stays, also when
no leg found `1` itself. If only shown hits could hold a pillar it would move.
A skipped copy no leg found (`4`) holds nothing. -/
example :
    let f := { exFacts with
      skippedFor := fun i => if i = 1 then [3] else [], edges := [⟨3, 0, .dependency, 5⟩] }
    let g := { exFacts with
      skippedFor := fun i => if i = 1 then [4] else [], edges := [⟨4, 0, .dependency, 5⟩] }
    let shownOnly : Nat → Bool := fun h => f.loadBearing h && !f.found h &&
      ![0, 1, 2].any (fun g => f.found g && f.dependsOn g h)
    shownOrder f true [0, 1, 2] = [0, 1, 2] ∧
      shownOrder { f with vector := fun i => i == 2 || i == 3 } true [0, 1, 2] = [0, 1, 2] ∧
      presentOrder f.found shownOnly [0, 1, 2] = [1, 2, 0] ∧
      shownOrder g true [0, 1, 2] = [1, 2, 0] := by decide

/-- "A movable pillar that was in the context stays in it" is false. The
pillar's block is 60 tokens, two found hits are 240 each, the budget is 500.
Today the pillar and one hit fit; after the step the two hits fit and the
pillar is outside. Without the clause on dependents this would also happen to
a pillar the query's own match rests on. -/
example :
    let size : Nat → Nat := fun i => if i = 0 then 60 else 240
    let inContext : List Nat → List Nat := fun l =>
      l.take (Fit.fit (fun k => decide (((l.take k).map size).sum ≤ 500)) l.length)
    inContext [0, 1, 2] = [0, 1] ∧ inContext (shownOrder exFacts true [0, 1, 2]) = [1, 2] := by
  decide

/-- Accepted: when the first found block alone is larger than the budget, no
hit is whole after the step. The pillar's block is 60 tokens, the found hit's
700, the budget 500: today the pillar fits and the hit does not. -/
example :
    let size : Nat → Nat := fun i => if i = 0 then 60 else 700
    let inContext : List Nat → List Nat := fun l =>
      l.take (Fit.fit (fun k => decide (((l.take k).map size).sum ≤ 500)) l.length)
    inContext [0, 1] = [0] ∧ inContext (shownOrder exFacts true [0, 1]) = [] := by decide

/-- The step must run after the cut, once, on the final list: a cut at two
hits keeps the pillar when it comes first, and loses it when it comes after
the step. So a merge of several lists ranks by the position before the step. -/
example : shownOrder exFacts true ([0, 1, 2].take 2) = [1, 0] ∧
    (shownOrder exFacts true [0, 1, 2]).take 2 = [1, 2] := by decide

end Lambo.TopK

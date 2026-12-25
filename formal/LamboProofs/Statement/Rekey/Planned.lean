/-
# Planned: the re-key after the identity rule changes (#374)

Not in the Rust yet. `Statement/Planned.lean` changes the key and the order sequence of nearly
every stored sentence, so `lambo provision` has to re-key a store before a new build attaches to
it. Today's `plan_rekey` (`src/store/rekey.rs`, `Spec.rekey_plan_uniq`) moves plain concept rows
and trusts that the rows which keep their key still pass the load check. That fails when the order
sequence changes: two statements under one key, in two orders before and one after, both stay and
are now one concept. The planned re-key checks the rows that stay, re-keys durable names and
rewrites action keys. It gives every row it read back, one for one; only keys change.

1. Names take the key their spelling has now (`planNames`). A name that cannot is blocked
   (`nameBlocked`): `name_key` refuses its spelling (a stored `deadbeef.`, now an id; its key is
   never empty, `outer_key`), another name with another target takes the same key, or a concept
   other than its target holds it.
2. Plain concepts move as today, by `Spec.rekeyRound` in id order until a round refuses nothing. A
   refused row keeps its old key. A row on its own placeholder is a candidate too (`candidate`).
3. Actions: the canonical half moves as a plain key does, the order half is written again from the
   content (`storedAfter`). A row whose order half is neither the old nor the new sequence is left
   and reported (`stale`), and the session does not load while it is there.
4. Of two rows that stay and are now one concept the later is set aside on its placeholder key
   (`setAside`, `planned`). When another row holds a row's placeholder, which no rule derives, the
   session is blocked and nothing of it is written (`placeholderTaken`, `planRows`).

Results: the concept rows pass the load check, with nothing asked of the rows that stay
(`rekey_plan_load`); a row is refused, or set aside, exactly when at its turn it is the same concept
as a row already held (`rekey_turn`); the names pass when none is blocked, and with a blocked name
no keys of the name rows load the session (`rekey_names_load`, `blocked_never_loads`); the action
rows pass exactly when step 3 reported none, and the stores then read back the plan's rows
(`rekey_action_rows`, `rekey_reads_back`).

For the Rust: every row whose stored key changes is parked on its placeholder first, actions
included, because one can take the old stored key of another that stays (a case below).

Boundary: the rows are given in id order; that the rounds end, and the name check that adds to
`refused`, are as in `Spec.lean`. A name's stored key is taken to be the new key or an old form of
its spelling. Not modelled: synonym rows, the marker, the attach gate.
-/

import LamboProofs.Statement.Planned

namespace Lambo.Statement

open Lambo.Canonical (Text Token joinSp stop0 keyF)

variable {ι κ τ ω σ : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω]

/-! ## Concept rows: steps 2 and 4 -/

/-- The rows a round holds from its start: every non-Observation that does not move. -/
def stayers (new : ι → Option κ) (refused : List ι) (rows : List (Concept ι κ τ)) :
    List (Concept ι κ τ) :=
  (rows.filter (eligible ([] : List ι))).filter (fun c => !moves new refused c)

/-- Step 4: the rows that stay, taken in id order under the new order sequence. One that is the
same concept as an earlier one is set aside. -/
def setAside (ord : τ → ω) (new : ι → Option κ) (refused : List ι)
    (rows : List (Concept ι κ τ)) : List ι :=
  rekeyRound ord [] (stayers new refused rows)

/-- A row after the plan: on its placeholder key if it was set aside, else as step 2 leaves it.
An action that is set aside is still an action, with the placeholder as its canonical key. -/
def planned (ph : ι → κ) (new : ι → Option κ) (refused aside : List ι) (c : Concept ι κ τ) :
    Concept ι κ τ :=
  if c.id ∈ aside then { c with key := ph c.id } else rekeyed new refused c

/-- The key a row may move to in step 2: the one its text has now, when its stored key is another
and is an old form of its text's key (`old`) or the row's own placeholder. So a row an earlier run
set aside is taken up again, and gets its key once no other row is the same concept. -/
def candidate (old : τ → κ → Bool) (now : τ → κ) (ph : ι → κ) (c : Concept ι κ τ) : Option κ :=
  if (old c.content c.key || decide (c.key = ph c.id)) && decide (c.key ≠ now c.content)
  then some (now c.content) else none

/-- The new keys of a session's rows, by id. -/
def newOf (old : τ → κ → Bool) (now : τ → κ) (ph : ι → κ) (rows : List (Concept ι κ τ)) (i : ι) :
    Option κ :=
  (rows.find? (fun c => decide (c.id = i))).bind (candidate old now ph)

/-- Whether a row holds the placeholder of another. A row's own does not count: an earlier run put
it there. -/
def placeholderTaken (ph : ι → κ) (rows : List (Concept ι κ τ)) : Bool :=
  rows.any (fun c => rows.any (fun d => decide (d.id ≠ c.id) && decide (d.key = ph c.id)))

/-- Steps 2 and 4 for one session: the rows the plan writes, or `none` for a session blocked by a
taken placeholder, of which nothing is written. -/
def planRows (ord : τ → ω) (ph : ι → κ) (new : ι → Option κ) (refused : List ι)
    (rows : List (Concept ι κ τ)) : Option (List (Concept ι κ τ)) :=
  if placeholderTaken ph rows then none
  else some (rows.map (planned ph new refused (setAside ord new refused rows)))

/-- What a round holds once it has taken the rows `cs`: what it held, and each row not refused. -/
def heldAfter (ord : τ → ω) : List (Item κ τ) → List (Concept ι κ τ) → List (Item κ τ)
  | held, [] => held
  | held, c :: cs =>
    if held.any (same ord c.toItem) then heldAfter ord held cs
    else heldAfter ord (c.toItem :: held) cs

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

omit [DecidableEq ι] in
/-- **Which row keeps its old key.** A round refuses the row `c` exactly when, at its turn, `c` is
the same concept as a row it holds: one held from the start, or an earlier one it did not refuse
(`heldAfter`). So against a row that stays the moving row is refused, and of two moving rows that
collide the later by id; and, by the same test in `setAside`, of two rows that stay and are now one
concept the later is set aside. -/
theorem rekey_turn (ord : τ → ω) (held : List (Item κ τ)) (pre post : List (Concept ι κ τ))
    (c : Concept ι κ τ) (hid : ∀ d ∈ pre ++ post, d.id ≠ c.id) :
    c.id ∈ rekeyRound ord held (pre ++ c :: post) ↔
      ∃ x ∈ heldAfter ord held pre, same ord c.toItem x = true := by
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

/-- **After the plan the concept rows pass the load check, whatever the rows that stay.** The
round's exit is `plan_rekey`'s own. Two rows have two placeholders, and no rule derives one
(`placeholder_key`: a derived key does not contain `lambo-rekey`). Nothing is asked of the rows that
keep their key: step 4 has set aside every one that is now the same concept as an earlier one.
`ord` is the order sequence after the change. -/
theorem rekey_plan_load (ord : τ → ω) (ph : ι → κ) (new : ι → Option κ) (refused : List ι)
    (rows rows' : List (Concept ι κ τ))
    (hround : newlyRefused ord new refused rows = [])
    (hid : ∀ c ∈ rows, ∀ d ∈ rows, c.id = d.id → c = d)
    (hinj : ∀ i j, ph i = ph j → i = j)
    (hnew : ∀ i k, new i = some k → ∀ j, k ≠ ph j)
    (hplan : planRows ord ph new refused rows = some rows') : LoadOk ord rows' := by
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

/-! ## Durable names: step 1 -/

/-- A row of `concept_names`: the key, the concept the name is bound to, and the spelling the key
is derived from. A store holds one row per key. -/
structure NameRow (ι κ σ : Type) where
  key : κ
  target : ι
  spelling : σ
  deriving DecidableEq

/-- What `Graph::assert_invariants` asks of the durable names: each key is the one `name_key`
derives from the spelling (`nk`, `none` when it refuses the spelling), no two rows share a key,
and no concept but the target holds a name's key. `g` is the concepts as read, an action under its
canonical key. -/
def NamesLoad (nk : σ → Option κ) (g : List (Concept ι κ τ)) (names : List (NameRow ι κ σ)) :
    Prop :=
  (∀ r ∈ names, nk r.spelling = some r.key) ∧
    (∀ r ∈ names, ∀ r' ∈ names, r.key = r'.key → r = r') ∧
    ∀ r ∈ names, ∀ c ∈ g, c.key = r.key → c.id = r.target

/-- A name the re-key cannot move, the three blocked cases: `name_key` refuses its spelling now,
which happens when the spelling trims to an id (`nameKeyO_none_iff`); another name, bound to another
concept, has the same new key; or a concept other than its target holds that key after steps 2 to
4. -/
def nameBlocked (nk : σ → Option κ) (g : List (Concept ι κ τ)) (names : List (NameRow ι κ σ))
    (r : NameRow ι κ σ) : Bool :=
  match nk r.spelling with
  | none => true
  | some k =>
    names.any (fun r' => decide (nk r'.spelling = some k) && decide (r'.target ≠ r.target)) ||
      g.any (fun c => decide (c.key = k) && decide (c.id ≠ r.target))

/-- The first row of each key: a second spelling of one name is folded into the first. -/
def foldNames : List (NameRow ι κ σ) → List (NameRow ι κ σ)
  | [] => []
  | r :: rs => r :: (foldNames rs).filter (fun r' => decide (r'.key ≠ r.key))

/-- Step 1, for a session with no blocked name: every name on the key its spelling has now. -/
def planNames (nk : σ → Option κ) (names : List (NameRow ι κ σ)) : List (NameRow ι κ σ) :=
  foldNames (names.map (fun r => { r with key := (nk r.spelling).getD r.key }))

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

/-- **With no name blocked, the names pass the load check, and no name loses its target.** Each
name of the session is still bound, under the key its spelling has now, to the concept it was
bound to; the only rows that go are second spellings of one name on one concept. `g` is the
concept rows after the plan. -/
theorem rekey_names_load (nk : σ → Option κ) (g : List (Concept ι κ τ))
    (names : List (NameRow ι κ σ)) (h : ∀ r ∈ names, nameBlocked nk g names r = false) :
    NamesLoad nk g (planNames nk names) ∧
      ∀ r ∈ names, ∃ r' ∈ planNames nk names, nk r.spelling = some r'.key ∧
        r'.target = r.target := by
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

omit [DecidableEq ω] in
/-- **With a blocked name, no keys of the name rows load the session.** While the concepts are as
the plan leaves them and every name keeps its spelling and its target, the load check refuses the
session whatever keys its name rows are given. When a concept blocks the name, setting that concept
aside would load the session (a case below); the plan does not do it, because which of the two
gives way is the operator's choice. The way out is the documented one in every case: remove one
name row, then provision again. -/
theorem blocked_never_loads (nk : σ → Option κ) (g : List (Concept ι κ τ))
    (names names' : List (NameRow ι κ σ)) (r : NameRow ι κ σ) (hr : r ∈ names)
    (hb : nameBlocked nk g names r = true)
    (hkeep : ∀ x ∈ names, ∃ x' ∈ names', x'.spelling = x.spelling ∧ x'.target = x.target) :
    ¬ NamesLoad nk g names' := by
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

/-! ## Stored rows and action keys: step 3 -/

/-- Step 3's report: a stored key of the action form that is not on a Resource, or whose order
half is neither the old order sequence of the row's content nor the new one. The row is left. -/
def stale (ordOld ordNew : τ → List Token) (r : Concept ι Text τ) : Bool :=
  match readKey r.key with
  | none => false
  | some (_, o) =>
    decide (r.kind ≠ .resource) ||
      (decide (o ≠ joinSp (ordOld r.content)) && decide (o ≠ joinSp (ordNew r.content)))

/-- A stored row after the re-key: read (`ofRow`), given the plan's key, and written back with the
new order sequence (`toRow`), so an action's order half is always the new one. A reported row is
left as it is. -/
def storedAfter (ordOld ordNew : τ → List Token) (plan : Concept ι Text τ → Concept ι Text τ)
    (r : Concept ι Text τ) : Concept ι Text τ :=
  if stale ordOld ordNew r then r else toRow ordNew (plan (ofRow r))

omit [DecidableEq ι] in
/-- **The action rows pass the load check exactly when step 3 reported none.** After the re-key
every action key carries the new order sequence of its row's content, which `action_key_error`
asks at a load; today's `plan_rekey` leaves action keys alone, and the session would not load. A
session with a reported row does not load either.
The keys the plan gives must be keys a write makes (`KeyOk`, `write_keyOk`). -/
theorem rekey_action_rows (ordOld ordNew : τ → List Token)
    (plan : Concept ι Text τ → Concept ι Text τ) (rows : List (Concept ι Text τ))
    (hk : ∀ r ∈ rows, stale ordOld ordNew r = false → KeyOk (plan (ofRow r))) :
    ActionRowsOk ordNew (rows.map (storedAfter ordOld ordNew plan)) ↔
      ∀ r ∈ rows, stale ordOld ordNew r = false := by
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

omit [DecidableEq ι] in
/-- **The stores read back the rows the plan made.** With no row reported, what a load reads
after the re-key is the plan applied to what it read before, so `rekey_plan_load` and
`rekey_names_load` are about the session the next attach loads. -/
theorem rekey_reads_back (ordOld ordNew : τ → List Token)
    (plan : Concept ι Text τ → Concept ι Text τ) (rows : List (Concept ι Text τ))
    (hk : ∀ r ∈ rows, KeyOk (plan (ofRow r)))
    (hst : ∀ r ∈ rows, stale ordOld ordNew r = false) :
    (rows.map (storedAfter ordOld ordNew plan)).map ofRow = (rows.map ofRow).map plan := by
  rw [List.map_map, List.map_map]
  apply List.map_congr_left
  intro r hr
  simp only [Function.comp, storedAfter, hst r hr, Bool.false_eq_true, ↓reduceIte]
  exact ofRow_toRow ordNew _ (hk r hr)

/-! ## Cases

Keys, contents and spellings are numbers where the case does not depend on the text, as in
`Examples.lean` (`mk`); the order sequence is then the content itself. -/

/-- A placeholder key no case below uses otherwise. -/
def ph0 (i : Nat) : Nat := 1000 + i

/-- The keys after the plan, row by row. -/
def keysAfter (new : Nat → Option Nat) (refused : List Nat)
    (rows : List (Concept Nat Nat (List Nat))) : List Nat :=
  (rows.map (planned ph0 new refused (setAside id new refused rows))).map (·.key)

-- Two labels onto one new key: the later by id is refused and keeps its old key.
example : newlyRefused id (fun _ => some 9) [] [mk 1 .entity 1 [1], mk 2 .entity 2 [2]] = [2] ∧
    newlyRefused id (fun _ => some 9) [2] [mk 1 .entity 1 [1], mk 2 .entity 2 [2]] = [] ∧
    keysAfter (fun _ => some 9) [2] [mk 1 .entity 1 [1], mk 2 .entity 2 [2]] = [9, 2] := by
  decide

-- A row that stays wins, whatever the ids: the row that moves onto its key is refused.
example : newlyRefused id (fun i => if i = 1 then some 2 else none) []
    [mk 1 .logic 1 [1, 2], mk 2 .logic 2 [1, 2]] = [1] := by decide

-- Two rows that stay and are one concept under the new order: the later is set aside, and no
-- round sees it, because neither moves.
example : setAside (fun _ : List Nat => ()) (fun _ => none) []
      [mk 1 .logic 7 [1, 2], mk 2 .logic 7 [2, 1]] = [2] ∧
    (([mk 1 .logic 7 [1, 2], mk 2 .logic 7 [2, 1]].map
      (planned ph0 (fun _ => none) [] [2])).map (·.key)) = [7, 1002] := by decide

/-- The new keys of the next case: every text has key 7 now, and no stored key is an old form. -/
def new7 (rows : List (Concept Nat Nat (List Nat))) : Nat → Option Nat :=
  newOf (fun _ _ => false) (fun _ => 7) ph0 rows

-- The next run. The row set aside is a candidate; while the other row is there it is refused and
-- stays on its placeholder, which counts as free, and once the other is gone it gets its key back.
-- If only old forms were candidates it would stay on the placeholder for good.
example : let two := [mk 1 .logic 7 [1, 2], mk 2 .logic 1002 [2, 1]]
    let one := [mk 2 .logic 1002 [2, 1]]
    let ord : List Nat → Unit := fun _ => ()
    newlyRefused ord (new7 two) [] two = [2] ∧ newlyRefused ord (new7 two) [2] two = [] ∧
      planRows ord ph0 (new7 two) [2] two = some two ∧
      newlyRefused ord (new7 one) [] one = [] ∧
      planRows ord ph0 (new7 one) [] one = some [mk 2 .logic 7 [2, 1]] ∧
      planRows ord ph0 (fun _ => none) [] one = some one := by decide

-- A row that holds another row's placeholder blocks the session: nothing is planned for it.
example : planRows id ph0 (fun _ => none) [] [mk 1 .logic 7 [1], mk 2 .logic 1001 [2]] = none := by
  decide

/-- Two Logic rows stored under the key of one synonym target, so neither is a candidate. -/
def synRows : List (Concept Nat Text String) :=
  [{ kind := .logic, key := "lease".toList, content := "renew lease.", id := 1 },
   { kind := .logic, key := "lease".toList, content := "renew lease", id := 2 }]

-- Not true: "rows that keep their key still pass the load check". The two rows have two orders
-- today and one after, and step 4 sets the second aside.
example : LoadOk ord1 synRows ∧ ¬ LoadOk ordO1 synRows ∧
    newlyRefused ordO1 (fun _ => none) [] synRows = [] ∧
    setAside ordO1 (fun _ => none) [] synRows = [2] ∧
    LoadOk ordO1 (synRows.map (planned (fun i => List.replicate (i + 1) '~') (fun _ => none) []
      [2])) := by decide

-- Two spellings of one name on one concept take one new key: the second is folded.
example : nameBlocked (fun _ : Nat => some 3) ([] : List (Concept Nat Nat (List Nat)))
      [⟨1, 5, 10⟩, ⟨2, 5, 11⟩] ⟨2, 5, 11⟩ = false ∧
    planNames (fun _ : Nat => some 3) [⟨1, 5, 10⟩, ⟨2, 5, 11⟩] = [⟨3, 5, 10⟩] := by decide

-- Blocked: two names with two targets take one new key.
example : nameBlocked (fun _ : Nat => some 3) ([] : List (Concept Nat Nat (List Nat)))
    [⟨1, 5, 10⟩, ⟨2, 6, 11⟩] ⟨1, 5, 10⟩ = true := by decide

-- Blocked: a concept that is not the name's target holds the name's new key. The target may.
example : nameBlocked (fun _ : Nat => some 3) [mk 7 .logic 3 [1]] [⟨1, 5, 10⟩] ⟨1, 5, 10⟩ = true ∧
    nameBlocked (fun _ : Nat => some 3) [mk 5 .logic 3 [1]] [⟨1, 5, 10⟩] ⟨1, 5, 10⟩ = false := by
  decide

-- A concept whose new key is a name's, bound to another concept: refused by the name check it
-- keeps its old key and the session loads; moved, it would block the name.
example : nameBlocked (fun _ : Nat => some 3)
      ([mk 1 .logic 1 [1]].map (planned ph0 (fun _ => some 3) [1] [])) [⟨3, 9, 10⟩] ⟨3, 9, 10⟩
        = false ∧
    nameBlocked (fun _ : Nat => some 3)
      ([mk 1 .logic 1 [1]].map (planned ph0 (fun _ => some 3) [] [])) [⟨3, 9, 10⟩] ⟨3, 9, 10⟩
        = true := by decide

-- ... though the session would load if that concept were set aside: the load check does not need
-- the name to go. The operator chooses.
example : NamesLoad (fun _ : Nat => some 3) [{ mk 7 .logic 3 [1] with key := ph0 7 }]
    (planNames (fun _ : Nat => some 3) [⟨1, 5, 10⟩]) :=
  ⟨by decide, by decide, by decide⟩

/-- `name_key`, planned, with the concrete tables. -/
def nameKey1 (s : String) : Option Text :=
  nameKeyO tests1 (fun _ => true) (fun _ => false) stop0 stem1 s.toList

-- Blocked: `name_key` refuses the spelling now. `deadbeef.` is a name today and trims to an id. An
-- empty key is no such case: under the word test alone `the-A.` would get one, and with the key
-- test of `outer` its key stays `a.`, as today.
example : nameBlocked nameKey1 ([] : List (Concept Nat Text String))
      [⟨"deadbeef.".toList, 5, "deadbeef."⟩] ⟨"deadbeef.".toList, 5, "deadbeef."⟩ = true ∧
    keyF stop0 stem1 (outerWith (wordsKept stop0 stem1) "the-A.".toList) = [] ∧
    nameKey1 "the-A." = some "a.".toList := by decide

/-- An action with a final full stop, as a build with action keys stores it today. -/
def actRow : Concept Nat Text String :=
  toRow ord1 { kind := .action, key := keyF stop0 stem1 "renew the lease.".toList,
               content := "renew the lease.", id := 1 }

-- Its order half is today's sequence, which is not the new one: left alone, as today's
-- `plan_rekey` leaves it, the row fails the new load. Step 3 writes both halves again.
example : ord1 "renew the lease." ≠ ordO1 "renew the lease." ∧
    stale ord1 ordO1 actRow = false ∧
    (storedAfter ord1 ordO1
        (planned (fun _ => []) (fun _ => some (keyO1 "renew the lease.")) [] []) actRow).key =
      actionKey (keyO1 "renew the lease.") (ordO1 "renew the lease.") := by
  decide

/-- An action under a key a synonym row gave, which moves for no rule. -/
def synAct (i : Nat) (s : String) : Concept Nat Text String :=
  toRow ord1 { kind := .action, key := "release".toList, content := s, id := i }

-- Two actions under one synonym's key, with and without a full stop. Neither is a candidate, the
-- second is set aside, and the first, whose order half is written again, takes the stored key the
-- second had. So the rows are parked first, or the first write breaks the unique index.
example : setAside ordO1 (fun _ => none) [] ([synAct 1 "ship it.", synAct 2 "ship it"].map ofRow) =
      [2] ∧
    (synAct 1 "ship it.").key ≠ (synAct 2 "ship it").key ∧
    (storedAfter ord1 ordO1 (planned (fun _ => []) (fun _ => none) [] [2])
      (synAct 1 "ship it.")).key = (synAct 2 "ship it").key := by decide

end Lambo.Statement

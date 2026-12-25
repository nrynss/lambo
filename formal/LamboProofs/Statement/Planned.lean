/-
# Planned: identity reads a text without its outside marks (#374)

Not in the Rust yet. Today `canonical_key` and `ordered_stems` read every character of a text, so
`renew the lease.` and `renew the lease` are two concepts. The planned rule trims the outside of
the whole text before either reads it (`outer`): a final `.`, `,` or `;`, and one pair of quotes,
backticks or round brackets around everything, again and again. Marks inside the text stay. The
key, the order sequence, the name key and both halves of an action key are then today's functions
on the trimmed text (`keyO`, `orderO`, `nameKeyO`). So the results of `Statement/Spec.lean` that
take the order sequence as a parameter hold for the new one; those about `orderF` itself,
`orderF_eq_tokensF` and `actionKey_iff`, are then about the trimmed text, not the text as typed.

One round (`trimStep`) takes the candidate (`dropFinal`, else `unwrap`) and keeps it only if three
tests pass: the order sequence keeps its length (`wordsKept`); the key does not become empty
(`keyKept`; under the first test alone `the A.` would lose its key); and what is left is not a path
(`pathLeft`). A pair never comes off anything `is_path_like` accepts, so a path in backticks stays
as typed, one with spaces (`"./my notes.md"`) too. A final mark never comes off a path without
whitespace: `src/foo.rs.` stays, and `./run.sh starts the tests.` loses its full stop. So
`./my notes.md.` takes the key of the path, a known limit. Both path tests are parameters
(`PathTests`), and every result but `outer_bare_path` holds for any two.

Results: no word of the order sequence is dropped (`outer_words`); a text with a key keeps one, so
no key becomes empty (`outer_key`); a trim leaves a path only by taking a mark off one with spaces
in it (`outer_path`, `outer_bare_path`); once is enough (`outer_idem`); a text with and without one
final mark is one text, when the mark may go (`outer_final_mark`); two texts share a key exactly
when the stems of their trimmed texts form one multiset (`keyO_eq_iff_perm`); and a name loses its
key only when it trims to an id (`nameKeyO_none_iff`). A text can still be refused that is accepted
today, by a durable name whose key it now reaches in another word order (a case below).

Rust this will change: `canonical_key`, `ordered_stems`, `name_key` (`src/graph/canonical.rs`,
`src/graph/graph/names.rs`), `action_key` through them, and `plan_rekey` (`src/store/rekey.rs`;
planned in `Statement/Rekey/Planned.lean`). Its duties: `outer` runs after the invisible characters
are erased and after NFC, or `lease.` with a zero-width joiner behind it keeps its mark; and a
round per mark is quadratic on a text of `;` as long as the size limit allows, so the Rust trims in
one pass or bounds the rounds.

Boundary: ASCII marks only; the Rust is also to trim the marks of other scripts and curly quotes.
The words are those of `key_tokens` (`Canonical.tokensF`). The search rule of #374, which drops the
marks at the edges of every word (`normalize_tokens`), is in the Rust; it only ranks and is not
modelled. Synonym lookup stays on the raw text, as in `Canonical.lean`. A scoped path's key skips
`outer`.
-/

import LamboProofs.Statement.Examples

namespace Lambo.Statement

open Lambo.Canonical (Text Token isWs isSep trim trimEnd tokensF keyF idShaped NoSep ws_sep
  stop0 tokens_trim)

/-! ## The rule -/

/-- A mark that ends a text. -/
def finalMark (c : Char) : Bool := c == '.' || c == ',' || c == ';'

/-- A final `.` stays after another `.`, a `/`, a `\` or whitespace: `./...`, `HEAD..`, `docs/.`,
`cd .`. -/
def dotStays (p : Char) : Bool := p == '.' || p == '/' || p == '\\' || isWs p

/-- A quote that opens and closes a pair. -/
def isQuote (c : Char) : Bool := c == '"' || c == '`' || c == '\''

/-- Round brackets balance from depth `d`: never below zero, zero at the end. -/
def balanced : Nat → Text → Bool
  | d, [] => d == 0
  | d, c :: cs =>
    if c == '(' then balanced (d + 1) cs
    else if c == ')' then d != 0 && balanced (d - 1) cs
    else balanced d cs

/-- The text without its final mark, when it has one that may go and a character before it. -/
def dropFinal (t : Text) : Option Text :=
  match t.getLast?, t.dropLast.getLast? with
  | some c, some p => if finalMark c && !(c == '.' && dotStays p) then some t.dropLast else none
  | _, _ => none

/-- The inside of a text that one pair wraps: quotes with no such quote inside, or round brackets
whose inside balances. -/
def unwrap : Text → Option Text
  | [] => none
  | o :: rest =>
    match rest.getLast? with
    | none => none
    | some c =>
      if (isQuote o && c == o && !rest.dropLast.contains o) ||
          (o == '(' && c == ')' && balanced 0 rest.dropLast)
      then some rest.dropLast else none

/-- One round on a trimmed text: the candidate, if the test `ok cand t` lets it through. -/
def trimStep (ok : Text → Text → Bool) (t : Text) : Option Text :=
  ((dropFinal t).or (unwrap t)).filter (fun cand => ok cand t)

/-- Rounds until none applies; the number bounds them. -/
def outerGo (ok : Text → Text → Bool) : Nat → Text → Text
  | 0, s => trim s
  | n + 1, s =>
    match trimStep ok (trim s) with
    | some cand => outerGo ok n cand
    | none => trim s

/-- The trim under a test `ok`. Every round shortens the text, so its length bounds them. -/
def outerWith (ok : Text → Text → Bool) (s : Text) : Text := outerGo ok s.length s

/-- The word test: the order sequence keeps its length, so no word is lost. -/
def wordsKept (stop : Token → Bool) (stem : Token → Token) (cand t : Text) : Bool :=
  (orderF stop stem cand).length == (orderF stop stem t).length

/-- The key test: the trimmed text still has a key. -/
def keyKept (stop : Token → Bool) (stem : Token → Token) (cand : Text) : Bool :=
  !(tokensF stop stem cand).isEmpty

/-- The two path tests, each asked of the trimmed candidate: what may not be left when a pair is
taken off, and what may not be left when a final mark is. -/
structure PathTests where
  inPair : Text → Bool
  beforeMark : Text → Bool

/-- The two tests the Rust is to make from `is_path_like`, which is `isPath` here. It accepts an
anchored path with spaces in it, and so any sentence that starts with such a path. A sentence must
still lose its final mark, so there the test also asks that no whitespace is left. -/
def pathTests (isPath : Text → Bool) : PathTests where
  inPair := isPath
  beforeMark := fun t => !t.any isWs && isPath t

/-- Whether the round that takes `t` to `cand` leaves a path, by the test of its step. -/
def pathLeft (path : PathTests) (cand t : Text) : Bool :=
  if (dropFinal t).isSome then path.beforeMark (trim cand) else path.inPair (trim cand)

/-- `outer`, planned: the text identity reads. -/
def outer (path : PathTests) (stop : Token → Bool) (stem : Token → Token) : Text → Text :=
  outerWith (fun cand t =>
    wordsKept stop stem cand t && (keyKept stop stem cand && !pathLeft path cand t))

/-- `ordered_stems`, planned. -/
def orderO (path : PathTests) (stop : Token → Bool) (stem : Token → Token) (s : Text) :
    List Token :=
  orderF stop stem (outer path stop stem s)

/-- `canonical_key(s, |_| None)`, planned. -/
def keyO (path : PathTests) (stop : Token → Bool) (stem : Token → Token) (s : Text) : Text :=
  keyF stop stem (outer path stop stem s)

/-- `name_key`, planned: today's checks on the planned key, and the id check also on the trimmed
name, so `deadbeef.` is refused as `deadbeef` is. -/
def nameKeyO (path : PathTests) (sizeOk isUuid : Text → Bool) (stop : Token → Bool)
    (stem : Token → Token) (s : Text) : Option Text :=
  if sizeOk s = false then none
  else
    let k := keyO path stop stem s
    if k.isEmpty || idShaped isUuid (trim s) || idShaped isUuid (outer path stop stem s) then none
    else some k

/-! ## Trimming whitespace -/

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

/-! ## Results -/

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

/-- The trim never drops a word: the order sequence of the trimmed text is as long as that of the
text as typed. So a text with a word order keeps one, and a text whose last word would become a
stopword (`the flag is on.`) or an empty stem is left as it is. -/
theorem outer_words (path : PathTests) (stop : Token → Bool) (stem : Token → Token) (s : Text) :
    (orderO path stop stem s).length = (orderF stop stem s).length :=
  outerGo_words (fun c t h => by simpa [wordsKept] using (Bool.and_eq_true_iff.mp h).1) _ s

/-- No key becomes empty: a text whose key is not empty today has a key that is not empty under
the trim, so `reject_empty_key` refuses nothing it accepts today. -/
theorem outer_key (path : PathTests) (hn : NoSep stop stem) (s : Text)
    (h : keyF stop stem s ≠ []) : keyO path stop stem s ≠ [] := by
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

/-- When the trimmed text is a path, the text as typed was that path, or the last round took a
final mark off it and the test of that step lets it through. A pair taken off never leaves a
path. -/
theorem outer_path (path : PathTests) (stop : Token → Bool) (stem : Token → Token) (s : Text)
    (h : path.inPair (outer path stop stem s) = true) :
    outer path stop stem s = trim s ∨
      (path.beforeMark (outer path stop stem s) = false ∧
        ∃ t, (dropFinal t).map trim = some (outer path stop stem s)) := by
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

/-- With the Rust's two tests no trim leaves a path without whitespace: when the trimmed text is
one, the text as typed was that path. So marks around such a path never give a text the path's key,
and the Entity `src/foo.rs.` is not taken for the file `src/foo.rs`. -/
theorem outer_bare_path (isPath : Text → Bool) (stop : Token → Bool) (stem : Token → Token)
    (s : Text) (h : isPath (outer (pathTests isPath) stop stem s) = true)
    (hws : (outer (pathTests isPath) stop stem s).any isWs = false) :
    outer (pathTests isPath) stop stem s = trim s := by
  rcases outer_path (pathTests isPath) stop stem s h with h1 | ⟨h1, -⟩
  · exact h1
  · simp only [pathTests] at h hws h1
    simp [h, hws] at h1

/-- Trimming once is enough: every caller may trim a text that was trimmed before. -/
theorem outer_idem (path : PathTests) (stop : Token → Bool) (stem : Token → Token) (s : Text) :
    outer path stop stem (outer path stop stem s) = outer path stop stem s :=
  outerWith_idem s

/-- A text with and without one final mark is one text to identity, so one key and one order
(the issue's `x` and `x.`): when the text before the mark, leading whitespace aside, ends in `p`,
a `.` does not follow a `.`, `/`, `\` or whitespace, the mark's word is not lost, the text has a
key and it is no path the test of the final mark keeps. -/
theorem outer_final_mark (path : PathTests) (stop : Token → Bool) (stem : Token → Token)
    {s : Text} {c p : Char}
    (hc : finalMark c = true) (hp : (s.dropWhile isWs).getLast? = some p)
    (hd : (c == '.' && dotStays p) = false)
    (hw : (orderF stop stem s).length = (orderF stop stem (s ++ [c])).length)
    (hk : tokensF stop stem s ≠ []) (hb : path.beforeMark (trim s) = false) :
    outer path stop stem (s ++ [c]) = outer path stop stem s := by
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

/-- Two texts share a key exactly when the nonempty stems of their trimmed texts form the same
multiset: the sentence the docs quote for `canonical_key`, after the trim. -/
theorem keyO_eq_iff_perm (path : PathTests) (hn : NoSep stop stem) (a b : Text) :
    keyO path stop stem a = keyO path stop stem b ↔
      (tokensF stop stem (outer path stop stem a)).Perm
        (tokensF stop stem (outer path stop stem b)) :=
  Lambo.Canonical.keyF_eq_iff_perm hn _ _

/-- A name that has a key today loses it exactly when its trimmed text has the shape of an id
(`deadbeef.`, or `deadbeef` in quotes). It never gets an empty key. -/
theorem nameKeyO_none_iff (path : PathTests) (sizeOk isUuid : Text → Bool)
    (hn : NoSep stop stem) {s k : Text}
    (h : Lambo.Canonical.nameKeyF sizeOk isUuid stop stem s = some k) :
    nameKeyO path sizeOk isUuid stop stem s = none ↔
      idShaped isUuid (outer path stop stem s) = true := by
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

/-! ## Cases

The stopwords are the real `STOPWORDS`; the stemmer is the table of `Examples.lean`. -/

/-- A stand-in for `is_path_like`: a path anchored by `./`, `../`, `~/` or `/`, which may hold
spaces; else, without whitespace, a separated name whose first segment has no `.` inside, or a lone
file name by two of the known extensions. -/
def path1 (t : Text) : Bool :=
  let sep : Char → Bool := fun c => c == '/' || c == '\\'
  let anchored := ["./", "../", "~/", "/"].any (fun p =>
    p.toList.isPrefixOf t && (t.drop p.length).head?.any (fun c => !isWs c))
  anchored || (!t.any isWs &&
    if t.any sep then !((t.takeWhile (fun c => !sep c)).dropWhile (· == '.')).contains '.'
    else [".rs", ".md"].any (fun e => e.toList.isSuffixOf t && e.length < t.length))

/-- The two path tests of the cases. -/
def tests1 : PathTests := pathTests path1

/-- The trimmed text of a string, with the concrete tables. -/
def outer1 (s : String) : String := String.ofList (outer tests1 stop0 stem1 s.toList)

/-- The rule with the word test alone. -/
def outerD1 (s : String) : String := String.ofList (outerWith (wordsKept stop0 stem1) s.toList)

/-- The planned order sequence of a string. -/
def ordO1 (s : String) : List Token := orderO tests1 stop0 stem1 s.toList

/-- The planned key of a string. -/
def keyO1 (s : String) : Text := keyO tests1 stop0 stem1 s.toList

/-- A text of a given type, keyed by the planned key. -/
def itemO (k : Kind) (s : String) : Item Text String :=
  { kind := k, key := keyO1 s, content := s }

/-- Whether two strings have one key and one order sequence under the planned rule. -/
def one (a b : String) : Bool :=
  keyO1 a == keyO1 b && ordO1 a == ordO1 b

/-- The same under today's rule. -/
def oneToday (a b : String) : Bool :=
  keyF stop0 stem1 a.toList == keyF stop0 stem1 b.toList && ord1 a == ord1 b

-- The issue: a sentence with and without its full stop is two concepts today and one after.
example : oneToday "renew the lease." "renew the lease" = false ∧
    one "renew the lease." "renew the lease" = true := by decide

-- Marks inside a text stay, so the pairs a trim of every word would join stay apart.
example : one "No, changes are allowed" "No changes are allowed" = false ∧
    one "we do not deploy. on failure we roll back" "we do not deploy on failure. we roll back"
      = false ∧
    one "is the lease safe?" "the lease is safe" = false ∧
    one "(x + y) * z" "x + (y * z)" = false ∧
    one "index columns a, b" "index columns b" = false ∧
    one "the `or` operator" "the `and` operator" = false ∧
    one "x is in [0, 1)" "x is in (0, 1]" = false ∧
    one "go test ./..." "go test ./" = false := by decide

-- With the full stops trimmed the reversed pair has one key and two orders, so the word-order
-- guard of #375 sees it; today the keys differ and the guard is not asked.
example : keyO1 "migrate A to B." = keyO1 "migrate B to A." ∧
    ordO1 "migrate A to B." ≠ ordO1 "migrate B to A." ∧
    keyF stop0 stem1 "migrate A to B.".toList ≠ keyF stop0 stem1 "migrate B to A.".toList := by
  decide

-- What stays on the word: `#`, a path of dots, a square bracket; and what a final `.` leaves.
example : outer1 "C#." = "C#" ∧ one "C#" "C" = false ∧ outer1 "./..." = "./..." ∧
    outer1 "HEAD.." = "HEAD.." ∧ outer1 "cd ." = "cd ." ∧
    one "red [image:abc]" "red image:abc" = false := by decide

-- No trim that loses a word: a last word that would become a stopword keeps its mark, and
-- `plan A.` is `plan A` because an `A` after the first word counts.
example : outer1 "the flag is on." = "the flag is on." ∧ outer1 "`or`" = "`or`" ∧
    outer1 "a." = "a." ∧ outer1 "combine with or." = "combine with or." ∧
    outer1 "plan a." = "plan a." ∧ outer1 "plan A." = "plan A" := by decide

-- The word test alone is not enough: `the A.` keeps its one order word and loses its key,
-- so a text that is written today would be refused. The key test leaves it as it is.
example : outerD1 "the A." = "the A" ∧ keyF stop0 stem1 "the A".toList = [] ∧
    keyF stop0 stem1 "the A.".toList ≠ [] ∧ outer1 "the A." = "the A." ∧
    outerD1 "isA." = "isA" ∧ keyF stop0 stem1 "isA".toList = [] := by decide

-- Quotes and brackets stay around a text that starts with a stopword: inside them the stopword
-- would no longer be a word of the order sequence.
example : outer1 "\"the lease is safe\"" = "\"the lease is safe\"" ∧
    one "\"the lease is safe\"" "the lease is safe" = false ∧
    outer1 "(in the store)" = "(in the store)" ∧ outer1 "\"lease is safe\"" = "lease is safe" := by
  decide

-- The Rust erases invisible characters first. Read before that step, a zero-width joiner behind
-- the full stop hides it.
example : outer1 "renew the lease.\u200D" = "renew the lease.\u200D" ∧
    outer1 (String.ofList ("renew the lease.\u200D".toList.filter (· != '\u200D'))) =
      "renew the lease" := by decide

-- Not true: "what can be written today can be written after". The ruling is named. Its words in
-- another order are refused today without the full stop and stored with it; after the change both
-- are refused.
example : (let g := [stored 1 .logic "the single writer lease"]
     let own := named1 "single-writer-lease"
     let today := fun s => lookup ord1 own ⟨g, []⟩ (item .logic s).key (item .logic s)
     let after := fun s => lookup ordO1 own ⟨g, []⟩ (itemO .logic s).key (itemO .logic s)
     today "The lease of the single writer" = .refused 1 ∧
       today "The lease of the single writer." = .unmatched ∧
       after "The lease of the single writer." = .refused 1 ∧
       after "The single writer lease." = .matched 1) := by decide

-- Not true: "the key of a key is the key", even for the identity stemmer.
-- `b (x y)` has the key `(x b y)`, which the trim unwraps.
example : keyO tests1 stop0 id (keyO tests1 stop0 id "b (x y)".toList) ≠
    keyO tests1 stop0 id "b (x y)".toList := by decide

-- Not true: "a final full stop never changes the key".
example : one "./.." "./..." = false ∧ one "the flag is on" "the flag is on." = false := by
  decide

-- Pairs the rule joins that a reader may call different. A last word made of marks alone:
example : one ";;" ";" = true ∧ one "end with ;;" "end with ;" = true ∧ one "(())" "()" = true ∧
    oneToday ";;" ";" = false := by decide

-- ... and code, where the final mark or the pair carries meaning: a tuple, a float, an absolute
-- domain name, a string literal.
example : one "x = 1," "x = 1" = true ∧ one "x = 1." "x = 1" = true ∧
    one "example.com." "example.com" = true ∧ one "\"null\"" "null" = true ∧
    one "(1,)" "1" = true := by decide

-- Paths. What would leave a path without whitespace stays as typed, in every round, so
-- `src/foo.rs.` and a path in backticks are not the file's label; without the path tests they take
-- its key and its order. A sentence that ends in a path is trimmed.
example : outer1 "docs/." = "docs/." ∧ outer1 "\"docs/.\"" = "\"docs/.\"" ∧
    one "src/foo.rs." "src/foo.rs" = false ∧ one "`src/foo.rs`" "src/foo.rs" = false ∧
    outer1 "`src/foo.rs.`" = "`src/foo.rs.`" ∧ outer1 "( src/foo.rs )" = "( src/foo.rs )" ∧
    one "`README.md`" "README.md" = false ∧
    keyO (pathTests fun _ => false) stop0 stem1 "src/foo.rs.".toList = keyO1 "src/foo.rs" ∧
    outer1 "the lease is in src/foo.rs." = "the lease is in src/foo.rs" := by decide

-- An anchored path may hold spaces, and a pair around one stays too. With the final mark's test at
-- both steps, `"./my notes.md"` in quotes would take the key of the path itself.
example : outer1 "\"./my notes.md\"" = "\"./my notes.md\"" ∧
    outer1 "`./my notes.md`" = "`./my notes.md`" ∧ outer1 "(~/my notes.md)" = "(~/my notes.md)" ∧
    keyO1 "\"./my notes.md\"" ≠ keyO1 "./my notes.md" ∧
    keyO ⟨tests1.beforeMark, tests1.beforeMark⟩ stop0 stem1 "\"./my notes.md\"".toList =
      keyO1 "./my notes.md" := by decide

-- A sentence that starts with a path loses its final mark, which the pair's test at both steps
-- would keep.
example : outer1 "./run.sh starts the tests." = "./run.sh starts the tests" ∧
    outer1 "/etc/hosts maps names." = "/etc/hosts maps names" ∧
    outer ⟨tests1.inPair, tests1.inPair⟩ stop0 stem1 "./run.sh starts the tests.".toList =
      "./run.sh starts the tests.".toList := by decide

-- Known limits: a path with spaces and a final mark takes the key of the path, and a pair stays
-- around a sentence that starts with a path.
example : one "./my notes.md." "./my notes.md" = true ∧
    outer1 "\"./run.sh starts the tests\"" = "\"./run.sh starts the tests\"" := by decide

-- A known limit: slash prose without whitespace is path-like, so its mark stays.
example : one "TCP/IP." "TCP/IP" = false ∧ one "use TCP/IP." "use TCP/IP" = true := by decide

-- The id check reads the trimmed name too: `deadbeef.` has a key today and none after, where the
-- check of the name as typed alone would give it the key of the id `deadbeef`.
example : Lambo.Canonical.nameKeyF (fun _ => true) (fun _ => false) stop0 stem1
      "deadbeef.".toList = some "deadbeef.".toList ∧
    nameKeyO tests1 (fun _ => true) (fun _ => false) stop0 stem1 "deadbeef.".toList = none ∧
    nameKeyO tests1 (fun _ => true) (fun _ => false) stop0 stem1 "\"deadbeef\"".toList = none ∧
    keyO1 "deadbeef." = "deadbeef".toList := by
  decide

end Lambo.Statement

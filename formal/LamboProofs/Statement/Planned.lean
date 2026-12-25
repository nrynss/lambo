/-
# Statement identity: the planned stored key of an action (#385)

**Not in the Rust yet, and not citable from the docs.** The stored key of an action, over the
definitions of `Spec.lean` that the Rust follows today (`orderF`, `same`, `matchText`, `lookup`).
Each result is stated in full beside its proof, as in a history layer. When the Rust of #385 lands,
its definitions move to `Spec.lean`, and each of its results becomes a `Spec` proposition there,
proved in `Proofs.lean`. The parts of #403 and #402 have done so: a label that matches two concepts
is refused (`Spec.label_ambiguous_iff`, `Spec.match_stays`), and a sentence that reaches a durable
name is its target only in the target's own word order (`Spec.sentence_match_order`,
`Spec.refused_iff`).

It rests on a decision of the owner of 2026-12-24: an action keeps its type, Resource, and carries
its word order in its stored key. It also takes the plan's answer to a question the owner has not
ruled on by itself: a `depends_on` text or an undeclared `parent_of` end is still asked as a label.

## Results

* An action is a sentence (`Kind.action`), so every result of `Spec.lean` about `same` and about a
  sentence holds for it: its reverse, matched today, is a new concept, and an action text that
  reaches a durable name is the name's target only in the target's word order.
  `actionKey_iff`, `actionKey_apart`: its stored key determines its canonical key and word
  order, and is no other concept's key. `write_keyOk`, `ofRow_toRow`: it reads back as the same
  action.
* `index_of_load`: rows that pass the load check satisfy the stores' unique index, provided each
  action key carries the word order of its row's content. Writes make only such rows
  (`toRow_actionRowsOk`). The load check alone does not give it (`load_check_misses_index` in
  `Examples.lean`).

Boundary: what `Spec.lean` leaves out is left out here too, except the stores' labels index, which is
stated as `IndexOk`, and the form of a repository-scoped path's key, which no action key has
(`scopedPrefix`, `actionKey_apart`). Not modelled either: the edges an action writes; how the stores
search and re-key action keys; and builds that do not know the action key. Nor is a path-like action
text under a repository scope, which the plan leaves a label under its path's key. That key drops a
line reference, so `/etc/app.conf now listens on 0.0.0.0:443` and the same text with `:80` have one
key and stay one concept: nothing here is about such a text. A tokenizer change (#374) changes keys
too.
-/

import LamboProofs.Statement.Proofs

namespace Lambo.Statement

open Lambo.Canonical (Text Token joinSp isSep Good NoSep canonicalKeyF stemOrKeep dropEmpty)

variable {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω]

/-! ## The stored key of an action (#385)

In memory an action is a concept of kind `action` under its canonical key, so every rule of
`Spec.lean` treats it as a sentence. A store has no such type: it holds a Resource
whose key carries the word order. -/

/-- The start of an action's stored key. -/
def actionPrefix : Text := "Action:v1:".toList

/-- `RESOURCE_KEY_PREFIX` (`src/graph/resource.rs`), the start of a repository-scoped path's key. -/
def scopedPrefix : Text := "RepoResource:v1:".toList

/-- The stored key of an action: the prefix, its canonical key, a tab, its stems in the order
written. -/
def actionKey (key : Text) (order : List Token) : Text :=
  actionPrefix ++ (key ++ '\t' :: joinSp order)

/-- A text cut at its first tab, or `none` when it has none. -/
def cutTab : Text → Option (Text × Text)
  | [] => none
  | c :: cs => if c = '\t' then some ([], cs) else (cutTab cs).map (fun p => (c :: p.1, p.2))

/-- A stored key read back as an action's: its canonical key and its order half. `none` for a key
of any other form. -/
def readKey (k : Text) : Option (Text × Text) :=
  if actionPrefix.isPrefixOf k then cutTab (k.drop actionPrefix.length) else none

/-- The row a store holds for a concept: an action is a Resource under its action key, anything
else is itself. -/
def toRow (ord : τ → List Token) (c : Concept ι Text τ) : Concept ι Text τ :=
  if c.kind = .action then
    { c with kind := .resource, key := actionKey c.key (ord c.content) }
  else c

/-- The concept a row is read as: a Resource under a key of the action form is an action, under its
canonical key. -/
def ofRow (r : Concept ι Text τ) : Concept ι Text τ :=
  match r.kind, readKey r.key with
  | .resource, some (k, _) => { r with kind := .action, key := k }
  | _, _ => r

/-- The stores' unique index (`concepts_key_label_idx`): two rows of type Entity or Resource never
share a stored key. It reads no content. -/
def IndexOk (rows : List (Concept ι Text τ)) : Prop :=
  ∀ r ∈ rows, ∀ s ∈ rows, r.kind.isLabel = true → s.kind.isLabel = true → r.key = s.key → r = s

/-- The keys of a concept as a write makes them: an action's canonical key has no tab in it, and
no other concept's key has the action form. -/
def KeyOk (c : Concept ι Text τ) : Prop :=
  if c.kind = .action then '\t' ∉ c.key else readKey c.key = none

/-- Every stored key of the action form is on a Resource, and its order half is the word order of
the row's own content. -/
def ActionRowsOk (ord : τ → List Token) (rows : List (Concept ι Text τ)) : Prop :=
  ∀ r ∈ rows, ∀ k o, readKey r.key = some (k, o) →
    r.kind = .resource ∧ o = joinSp (ord r.content)

/-- A stemmer that puts no separator in a stem, the stem of `a` included: `orderF` stems an `A`
that `NoSep` does not cover, because `a` is a stopword. -/
def NoSepA (stop : Token → Bool) (stem : Token → Token) : Prop :=
  Lambo.Canonical.NoSep stop stem ∧ ∀ c ∈ stem ['a'], Lambo.Canonical.isSep c = false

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

/-- Two texts have one action key exactly when their canonical keys and their word orders are both
equal, whatever synonyms either key was read through. So the stores' index accepts two actions that
differ only in direction and still rejects a second copy of one. -/
theorem actionKey_iff :
  ∀ (stop : Token → Bool) (stem : Token → Token) (syn syn' : Text → Option Text) (s t : Text),
    NoSepA stop stem →
    (actionKey (canonicalKeyF stop stem syn s) (orderF stop stem s) =
        actionKey (canonicalKeyF stop stem syn' t) (orderF stop stem t) ↔
      canonicalKeyF stop stem syn s = canonicalKeyF stop stem syn' t ∧
        orderF stop stem s = orderF stop stem t) := by
  intro stop stem syn syn' s t hn
  constructor
  · exact actionKey_inj (canonicalKeyF_noTab hn.1 syn s) (canonicalKeyF_noTab hn.1 syn' t)
      (orderF_good hn s) (orderF_good hn t)
  · rintro ⟨h1, h2⟩
    rw [h1, h2]

/-- An action key is never the canonical key of any text, nor a repository-scoped path's key. So an
action shares no stored key with a label or a scoped path. -/
theorem actionKey_apart :
  ∀ (stop : Token → Bool) (stem : Token → Token) (syn : Text → Option Text) (key s rest : Text)
    (order : List Token),
    Lambo.Canonical.NoSep stop stem →
    actionKey key order ≠ canonicalKeyF stop stem syn s ∧
      actionKey key order ≠ scopedPrefix ++ rest := by
  intro stop stem syn key s rest order hn
  constructor
  · intro h
    exact canonicalKeyF_noTab hn syn s (h ▸ by simp [actionKey])
  · intro h
    simp [actionKey, actionPrefix, scopedPrefix] at h

/-- Every key a write makes is `KeyOk`: the canonical key of a text, for a concept of any kind, and
the key of a repository-scoped path, which is never an action's. -/
theorem write_keyOk :
  ∀ {ι τ : Type} (stop : Token → Bool) (stem : Token → Token) (syn : Text → Option Text)
    (s rest : Text) (c : Concept ι Text τ),
    Lambo.Canonical.NoSep stop stem →
    (c.key = canonicalKeyF stop stem syn s ∨
      (c.kind ≠ .action ∧ c.key = scopedPrefix ++ rest)) →
    KeyOk c := by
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

/-- A concept stored and read back is itself: a restart keeps an action an action, under its own
canonical key, and turns nothing else into one. -/
theorem ofRow_toRow :
  ∀ {ι τ : Type} (ord : τ → List Token) (c : Concept ι Text τ),
    KeyOk c → ofRow (toRow ord c) = c := by
  intro ι τ ord c h
  obtain ⟨⟨kind, key, content⟩, id⟩ := c
  unfold KeyOk at h
  by_cases hk : kind = .action
  · subst hk
    exact ofRow_action rfl (readKey_actionKey (ord content) (by simpa using h))
  · simp only [hk, ↓reduceIte] at h
    simp only [toRow, hk, ↓reduceIte]
    exact ofRow_plain h

/-- The rows written for a graph have consistent action keys, which is what `index_of_load` asks
for beside the load check. -/
theorem toRow_actionRowsOk :
  ∀ {ι τ : Type} (ord : τ → List Token) (g : List (Concept ι Text τ)),
    (∀ c ∈ g, KeyOk c) →
    ActionRowsOk ord (g.map (toRow ord)) := by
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

/-- Rows that pass the load check, and whose action keys carry the word order of their own content,
satisfy the stores' unique index. The load check alone does not give it: it reads an action's word
order from the content and the index reads it from the key
(`load_check_misses_index` in `Examples.lean`). The first hypothesis, that no word of an order
sequence is empty or holds a separator, is true of `orderF` when no stem holds one (`NoSepA`;
`orderF_good`). -/
theorem index_of_load :
  ∀ {ι τ : Type} [DecidableEq ι] (ord : τ → List Token) (rows : List (Concept ι Text τ)),
    (∀ t, ∀ w ∈ ord t, Lambo.Canonical.Good w) →
    LoadOk ord (rows.map ofRow) →
    ActionRowsOk ord rows →
    IndexOk rows := by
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

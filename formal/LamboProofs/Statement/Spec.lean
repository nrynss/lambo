/-
# Statement identity: when a canonical-key hit is the same concept (#375)

**This is the rule #375's Rust will implement, not what the Rust does today.** Today every key
hit is a match: `canonicalize` returns the key's holder without reading its content, so a Logic
`the embedder depends on the store` is folded into `the store depends on the embedder`. The
canonical key itself (`Canonical.lean`) does not change.

The rule. Entity and Resource are labels; Logic, Constraint and Observation are sentences. A new
text and a stored concept are the same concept (`same`) when their keys are equal and, if either
is a sentence, their order sequences are equal too. The order sequence (`orderF`) is the stems in
the order written, stopwords dropped, except that a word written exactly `A` counts unless it is
the text's first word. Two labels match on the key alone, as today.

Rust this is to become, every place that decides identity by key:
* `ordered_stems` and `same_concept`, new beside `canonical_key`, and `canonicalize`
  (`src/graph/canonical.rs`); its callers `canonicalize_keyed`, `legacy_non_resource` and
  `infer_identity` (`src/graph/resource.rs`);
* `Graph::insert_concept`'s key gate, `concept_by_key`, the load check and what a hybrid plan
  treats as changed (`src/graph/graph.rs`, `graph/keys.rs`, `graph/invariants.rs`,
  `graph/txn.rs`);
* derive: `resolve_concept`, `validate`'s reflexive pair, `reject_repeated_observation`,
  `reject_second_hierarchical_parent` (`src/graph/derive.rs`) and the planned ends of
  `reject_parent_of_cycles` (`src/graph/derive/cycles.rs`);
* hybrid: `validate_pairs`, the plan, `merge_guard` and the commit (`src/graph/hybrid.rs`);
* `resolve`, `resolve_dependency` and `unresolved_ids` (`src/graph/action.rs`); one name for two
  concepts of a derive (`validate_scoped`, `src/graph/cite.rs`);
* `resolve_reference_scoped` (`src/surface/resolve.rs`) and the retract target
  (`src/memory/writes.rs`);
* the cross-layer dedupe (`src/recall/layered.rs`), the type guard of `canon alias-preview
  --similar` (`src/canon/similar.rs`) and `plan_rekey` (`src/store/rekey.rs`).

Results:
* `same_order`, `find_same`: a match with a sentence on either side has that sentence's word
  order, so a reordered statement is never merged unless a durable name holds its key
  (`named_match`); `label_same_iff`, `label_find_by_key`: labels match by key alone, as today,
  unless a sentence holds the same key.
* `find_iff`: under the invariant the match is decided by which concepts exist, not by their
  order or ids; `restatement_matches`: a restatement in the same order matches;
  `created_match_iff`: exactly which later text of a call is a concept the call has created.
* `insert_uniq`, `create_uniq`, `uniq_mono`, `rekey_plan_uniq`: the invariant `Uniq` (the load
  check, `LoadOk`) is kept by the insert gate, by match-or-create, by removal and by a whole
  re-key plan. `create_names_ok`: match-or-create never makes a concept whose key a durable name
  holds, so the insert gate's name check never refuses one.
* `sentence_match_unique`, `two_matches`: a sentence has at most one match; a label can have
  two, a label in another order and a concept in its own order, and `find` takes the second.
* `named_match`: a durable name's key still captures every order and kind, before `find` is
  asked. So the reverse of a statement whose own key is a name's is still folded into it, #375's
  loss (`name_folds_reversed` in `Examples.lean`).
* `repeatsObservation_iff`: the repeat refusal, which for a text a name holds is today's, on the
  key of the name's target; `resolveRef_iff`, `ref_two_candidates`: what a
  content reference resolves to, and its one ambiguity; `dedupe_same`, `dedupe_joins`: the
  cross-layer key dedupe groups same concepts and only those.
* `orderF_eq_tokensF`: without an `A` after the first word the order sequence is
  `normalize_tokens`.

`same` is not an equivalence relation across kinds; `Examples.lean` has the counterexample, what
follows from it, and the pairs the order rule still merges or newly splits.

Synonyms change the key and never the order sequence, which is a function of the content alone:
`declare_synonym` is session state that can change after a concept is written, and a sequence
read through it could make two stored statements the same concept with no write to either
(`synonym_order_breaks_uniq`). So a synonym still joins two labels, and no longer joins two
sentences or a label and a sentence. A synonym of a durable name still reaches the name's target,
whatever the types: the registry is asked with the text's synonym-free key, as today, and then,
which is new, with the key its synonym gives (`nameOf`, `synonym_onto_name`).

Boundary: the order sequence is computed from content at compare time and is a parameter
(`ord`) of the graph results, so a change of tokenizer (#374) changes it for every stored
concept at once; nothing here says `Uniq` survives that, and `rekey_plan_uniq` asks for the new
sequence to be checked on the rows that keep their key. Not modelled: repository-scoped Resource
keys (labels, matched on the key), the id and name legs of reference resolution and retired names
(`Names.lean`), the exact-content leg of retract, the vector leg of the cross-layer dedupe and
its one copy per tier, the hybrid similarity merge and its guards, the stores' indexes, that the
re-key's loop ends (its refused set only grows), and concurrency.
-/

import LamboProofs.Canonical

namespace Lambo.Statement

open Lambo.Canonical (Text Token words camel lowerA stemOrKeep dropEmpty)

/-! ## The order sequence -/

/-- A text's words as written: `tokens`' camelCase split and separator split, before the
lowercasing. -/
def written (s : Text) : List Token := words (camel false s)

/-- A word lowercased. -/
def lower (w : Token) : Token := w.map lowerA

/-- The words that count for order, lowercased: stopwords are dropped, except a word written
exactly `A` that is not the first word. The case is read before the lowercasing. -/
def keepOrder (stop : Token → Bool) : List Token → List Token
  | [] => []
  | w :: ws =>
    ([w].filter (fun t => !stop (lower t)) ++
      ws.filter (fun t => !stop (lower t) || t == ['A'])).map lower

/-- `ordered_stems` (to be added to `src/graph/canonical.rs`): the kept words in the order
written, stemmed as `normalize_tokens` stems them, empty stems dropped. Never sorted, and no
synonym lookup. -/
def orderF (stop : Token → Bool) (stem : Token → Token) (s : Text) : List Token :=
  dropEmpty ((keepOrder stop (written s)).map (stemOrKeep stem))

/-! ## Concepts and the match -/

/-- `ConceptType`. -/
inductive Kind where
  | entity | logic | constraint | resource | observation
  deriving DecidableEq, Repr

/-- Entity and Resource are labels; Logic, Constraint and Observation are sentences. -/
def Kind.isLabel : Kind → Bool
  | .entity => true
  | .resource => true
  | _ => false

/-- A text to match, or a concept's own identity: its type, canonical key and content. -/
structure Item (κ τ : Type) where
  kind : Kind
  key : κ
  content : τ
  deriving DecidableEq

/-- A stored concept. -/
structure Concept (ι κ τ : Type) extends Item κ τ where
  id : ι
  deriving DecidableEq

variable {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω]

/-- `same_concept` (to be added): equal keys and, unless both are labels, equal order
sequences. `ord` is the order sequence of a content. -/
def same (ord : τ → ω) (a b : Item κ τ) : Bool :=
  decide (a.key = b.key) &&
    ((a.kind.isLabel && b.kind.isLabel) || decide (ord a.content = ord b.content))

/-- The concepts a write may match: every non-Observation, and whatever this call created
(derive's `call_by_key`). `call` must not hold what the call only matched, as derive's
`written_this_call` and the hybrid commit's `call_by_key` do: a stored Observation matched through
its durable name would become matchable, and `Uniq` over the call would no longer follow from the
load check (`call_holds_created_only` in `Examples.lean`). -/
def eligible (call : List ι) (c : Concept ι κ τ) : Bool :=
  decide (c.kind ≠ .observation) || decide (c.id ∈ call)

/-- A matchable concept with the text's key and order sequence. -/
def exactHit (ord : τ → ω) (call : List ι) (a : Item κ τ) (c : Concept ι κ τ) : Bool :=
  eligible call c && decide (c.key = a.key) && decide (ord c.content = ord a.content)

/-- A matchable label with a label text's key. -/
def labelHit (call : List ι) (a : Item κ τ) (c : Concept ι κ τ) : Bool :=
  eligible call c && decide (c.key = a.key) && (a.kind.isLabel && c.kind.isLabel)

/-- The key step of `canonicalize` under the rule: the concept with the text's key and order
if there is one; otherwise, for a label, the label with its key. -/
def find (ord : τ → ω) (call : List ι) (g : List (Concept ι κ τ)) (a : Item κ τ) :
    Option (Concept ι κ τ) :=
  match g.find? (exactHit ord call a) with
  | some c => some c
  | none => g.find? (labelHit call a)

/-- The uniqueness invariant: two different matchable concepts are never the same concept.
That is, no two share a key and an order sequence, and no two labels share a key. -/
def Uniq (ord : τ → ω) (call : List ι) (g : List (Concept ι κ τ)) : Prop :=
  ∀ c ∈ g, ∀ d ∈ g, eligible call c = true → eligible call d = true →
    same ord c.toItem d.toItem = true → c = d

/-- What `Graph::assert_invariants` is to check at a load, in place of key uniqueness: `Uniq`
over the non-Observations. -/
abbrev LoadOk (ord : τ → ω) (g : List (Concept ι κ τ)) : Prop := Uniq ord ([] : List ι) g

/-! ## Match or create -/

/-- A graph during one write call: its concepts and the ids the call has created. -/
structure St (ι κ τ : Type) where
  g : List (Concept ι κ τ)
  call : List ι

/-- The durable name a text reaches. `raw` is the text's key read without synonyms, which is all
`Graph::name_target` asks with today; `a.key` is read through them and differs from `raw` only for
a text that has a synonym. Asking with `a.key` too is new: without it a synonym of a named
statement matches nothing, and `insert_concept` then refuses the concept created for it, because
the name holds its key (`synonym_onto_name` in `Examples.lean`). -/
def nameOf (named : κ → Option ι) (raw : κ) (a : Item κ τ) : Option ι :=
  (named raw).or (named a.key)

/-- `canonicalize`: a durable name the text reaches decides first, on the key alone as today;
otherwise `find`. -/
def lookup (ord : τ → ω) (named : κ → Option ι) (s : St ι κ τ) (raw : κ) (a : Item κ τ) :
    Option ι :=
  match nameOf named raw a with
  | some t => some t
  | none => (find ord s.call s.g a).map (·.id)

/-- What `Graph::insert_concept` requires of a durable name and the load check tests: only the
name's target may hold its key. Observations are not exempt. -/
def NamesOk (named : κ → Option ι) (g : List (Concept ι κ τ)) : Prop :=
  ∀ c ∈ g, ∀ t, named c.key = some t → c.id = t

/-- `resolve_concept` (derive's declared concepts, and the `parent_of` ends of derive and hybrid),
the hybrid commit's own step for each declared concept, and `record_action`'s `resolve`: reuse the
match, else create the concept under `fresh` and remember the call made it. The hybrid step does
not do this today: for a declared concept it asks only `canonicalize`, which never matches an
Observation, so an Observation the call declares in two spellings becomes two concepts and `Uniq`
over the call fails. It has to look among what the call created as well, as derive does. -/
def matchOrCreate (ord : τ → ω) (named : κ → Option ι) (s : St ι κ τ) (raw : κ) (a : Item κ τ)
    (fresh : ι) : St ι κ τ × ι :=
  match lookup ord named s raw a with
  | some i => (s, i)
  | none => ({ g := s.g ++ [{ toItem := a, id := fresh }], call := fresh :: s.call }, fresh)

/-- `reject_repeated_observation` (the `Canonical` strategy's pre-pass; hybrid does not run it):
a declared Observation is a repeat when a stored Observation is the same concept. A text that
reaches a durable name keeps today's check, on the key of the name's target alone: such a text is
matched to the target in any order, so comparing orders would drop it without a refusal. -/
def repeatsObservation (ord : τ → ω) (named : κ → Option ι) (g : List (Concept ι κ τ))
    (raw : κ) (a : Item κ τ) : Bool :=
  decide (a.kind = .observation) &&
    g.any (fun c => decide (c.kind = .observation) &&
      match nameOf named raw a with
      | some t => g.any (fun d => decide (d.id = t) && decide (c.key = d.key))
      | none => same ord a c.toItem)

/-! ## Content references -/

/-- What a content reference names (`Resolved`, the key leg). -/
inductive Resolved (ι : Type) where
  | missing
  | concept (id : ι)
  | ambiguous (ids : List ι)
  deriving DecidableEq

/-- The candidates of a content reference. A reference has no type: it is matched as a label
is, so a stored label answers on the key and a stored sentence only in the reference's order. -/
def refCands (ord : τ → ω) (g : List (Concept ι κ τ)) (key : κ) (text : τ) :
    List (Concept ι κ τ) :=
  g.filter (fun c => eligible ([] : List ι) c &&
    same ord { kind := .entity, key := key, content := text } c.toItem)

/-- The key leg of `resolve_reference_scoped`: exactly one candidate resolves; none is missing,
several are refused as ambiguous. -/
def resolveRef (ord : τ → ω) (g : List (Concept ι κ τ)) (key : κ) (text : τ) : Resolved ι :=
  match refCands ord g key text with
  | [] => .missing
  | [c] => .concept c.id
  | cs => .ambiguous (cs.map (·.id))

/-! ## The cross-layer dedupe, key leg -/

/-- A hit joins the first group whose every member is the same concept, else starts one. -/
def place (ord : τ → ω) : List (List (Item κ τ)) → Item κ τ → List (List (Item κ τ))
  | [], c => [[c]]
  | grp :: rest, c =>
    if grp.all (fun m => same ord c m) then (grp ++ [c]) :: rest else grp :: place ord rest c

/-- The groups of a merged walk (`merge_lists`, rule 3, by key only). -/
def dedupe (ord : τ → ω) (hits : List (Item κ τ)) : List (List (Item κ τ)) :=
  hits.foldl (place ord) []

/-! ## The re-key plan -/

/-- Whether a concept moves: the plan has a new key for it and has not refused it. -/
def moves (new : ι → Option κ) (refused : List ι) (c : Concept ι κ τ) : Bool :=
  (new c.id).isSome && !decide (c.id ∈ refused)

/-- A concept under the plan: its new key if it moves, else unchanged. -/
def rekeyed (new : ι → Option κ) (refused : List ι) (c : Concept ι κ τ) : Concept ι κ τ :=
  if moves new refused c then { c with key := (new c.id).getD c.key } else c

/-- One round over the moving concepts: each that is the same concept as one already held is
refused, any other is held from then on. -/
def rekeyRound (ord : τ → ω) : List (Item κ τ) → List (Concept ι κ τ) → List ι
  | _, [] => []
  | held, c :: cs =>
    if held.any (same ord c.toItem) then c.id :: rekeyRound ord held cs
    else rekeyRound ord (c.toItem :: held) cs

/-- The concepts one round of `plan_rekey` newly refuses, given those already refused: it starts
by holding every non-Observation that does not move, under its old key, and takes the moving ones
under their new keys. `plan_rekey` repeats the round until it refuses nothing. -/
def newlyRefused (ord : τ → ω) (new : ι → Option κ) (refused : List ι)
    (rows : List (Concept ι κ τ)) : List ι :=
  let live := rows.filter (eligible ([] : List ι))
  rekeyRound ord ((live.filter (fun c => !moves new refused c)).map (·.toItem))
    ((live.filter (moves new refused)).map (rekeyed new refused))

/-! ## Results -/

/-- A match with a sentence on either side has equal order sequences: `same_concept` never
joins a statement to a reordered one. -/
abbrev Spec.same_order : Prop :=
  ∀ {κ τ ω : Type} [DecidableEq κ] [DecidableEq ω] (ord : τ → ω) (a b : Item κ τ),
    same ord a b = true →
    a.kind.isLabel = false ∨ b.kind.isLabel = false →
    ord a.content = ord b.content

/-- Two labels are the same concept exactly when their keys are equal, as today. -/
abbrev Spec.label_same_iff : Prop :=
  ∀ {κ τ ω : Type} [DecidableEq κ] [DecidableEq ω] (ord : τ → ω) (a b : Item κ τ),
    a.kind.isLabel = true →
    b.kind.isLabel = true →
    (same ord a b = true ↔ a.key = b.key)

/-- Whatever the graph holds, the concept `find` returns is in it, matchable and the same
concept as the text. -/
abbrev Spec.find_same : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (call : List ι) (g : List (Concept ι κ τ)) (a : Item κ τ) (c : Concept ι κ τ),
    find ord call g a = some c →
    c ∈ g ∧ eligible call c = true ∧ same ord a c.toItem = true

/-- Under `Uniq`, `find` returns `c` exactly when `c` is matchable with the text's key and
either has its order, or both are labels and no matchable concept with that key has its order.
So the answer does not depend on the order or ids of the concepts. -/
abbrev Spec.find_iff : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (call : List ι) (g : List (Concept ι κ τ)) (a : Item κ τ) (c : Concept ι κ τ),
    Uniq ord call g →
    (find ord call g a = some c ↔
      c ∈ g ∧ eligible call c = true ∧ c.key = a.key ∧
        (ord c.content = ord a.content ∨
          (a.kind.isLabel = true ∧ c.kind.isLabel = true ∧
            ∀ d ∈ g, eligible call d = true → d.key = a.key →
              ord d.content ≠ ord a.content)))

/-- A label is matched by its key alone, as `concept_by_key` does today, whenever no matchable
sentence holds that key; what the rest of the graph holds does not matter. -/
abbrev Spec.label_find_by_key : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (call : List ι) (g : List (Concept ι κ τ)) (a : Item κ τ),
    Uniq ord call g →
    (∀ c ∈ g, eligible call c = true → c.key = a.key → c.kind.isLabel = true) →
    a.kind.isLabel = true →
    find ord call g a = g.find? (fun c => eligible call c && decide (c.key = a.key))

/-- The insert gate keeps `Uniq`: a concept may enter when no other matchable concept is the
same concept (`Graph::insert_concept`; an Observation outside its call always may, as `demote`
relies on). -/
abbrev Spec.insert_uniq : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (call : List ι) (g : List (Concept ι κ τ)) (c : Concept ι κ τ),
    Uniq ord call g →
    (eligible call c = true →
      ∀ d ∈ g, eligible call d = true → same ord c.toItem d.toItem = true → d = c) →
    Uniq ord call (g ++ [c])

/-- Match-or-create keeps `Uniq`: what it creates passes the insert gate. -/
abbrev Spec.create_uniq : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option ι) (s : St ι κ τ) (raw : κ) (a : Item κ τ) (fresh : ι),
    Uniq ord s.call s.g →
    fresh ∉ s.g.map (·.id) →
    Uniq ord (matchOrCreate ord named s raw a fresh).1.call
      (matchOrCreate ord named s raw a fresh).1.g

/-- Match-or-create keeps the durable names' keys to their targets: no concept it creates carries
a key a name holds, a text keyed through a synonym included. So `insert_concept`'s name check
never refuses what match-or-create creates. -/
abbrev Spec.create_names_ok : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option ι) (s : St ι κ τ) (raw : κ) (a : Item κ τ) (fresh : ι),
    NamesOk named s.g →
    NamesOk named (matchOrCreate ord named s raw a fresh).1.g

/-- Removing concepts (retract, GC, an alias repair) and ending the call keep `Uniq`. -/
abbrev Spec.uniq_mono : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (call call' : List ι) (g g' : List (Concept ι κ τ)),
    Uniq ord call g →
    (∀ c ∈ g', c ∈ g) →
    (∀ i ∈ call', i ∈ call) →
    Uniq ord call' g'

/-- A whole re-key plan keeps the load check. When a round refuses nothing more (`plan_rekey`'s
loop exit), the plan's result passes it, rows that trade or share new keys included, provided the
rows that keep their key pass it among themselves. `ord` is the order sequence after the change:
if only keys change, the rows passed the check before, so those that stay do too (`uniq_mono`);
if the tokenizer changes (#374), the planner has to check the rows that stay. Whatever else
refuses a row first (its placeholder, a durable name) only adds to `refused`. -/
abbrev Spec.rekey_plan_uniq : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (new : ι → Option κ) (refused : List ι) (rows : List (Concept ι κ τ)),
    LoadOk ord (rows.filter (fun c => !moves new refused c)) →
    newlyRefused ord new refused rows = [] →
    LoadOk ord (rows.map (rekeyed new refused))

/-- A text that reaches a durable name, by its key read without synonyms or else through them, is
that name's target, whatever its type or word order, and nothing is created: names keep today's
key-only rule. A reversed statement is no exception, so `same_order` does not reach it. (A
repeated Observation is refused before this step, `repeatsObservation`.) -/
abbrev Spec.named_match : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option ι) (s : St ι κ τ) (raw : κ) (a : Item κ τ) (fresh t : ι),
    nameOf named raw a = some t →
    matchOrCreate ord named s raw a fresh = (s, t)

/-- A restatement matches: a text that reaches no durable name and has the key and order sequence
of a matchable concept is that concept, whatever either type, and nothing is created. -/
abbrev Spec.restatement_matches : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option ι) (s : St ι κ τ) (raw : κ) (a : Item κ τ) (fresh : ι)
    (c : Concept ι κ τ),
    Uniq ord s.call s.g →
    nameOf named raw a = none →
    c ∈ s.g →
    eligible s.call c = true →
    c.key = a.key →
    ord c.content = ord a.content →
    matchOrCreate ord named s raw a fresh = (s, c.id)

/-- Within a call, a later text is the concept the call just created exactly when no durable name
holds its synonym-free key, the keys are equal, and either the orders are, or both are labels and
no matchable concept has the later text's key and order (an Observation the call created
included, `call_by_key`). So the checks that run before anything is written (reflexive pairs,
cycles, a second parent, one name for two concepts) must identify a planned concept this way, not
by its key. -/
abbrev Spec.created_match_iff : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option ι) (s : St ι κ τ) (rawA rawB : κ) (a b : Item κ τ) (fresh : ι),
    Uniq ord s.call s.g →
    fresh ∉ s.g.map (·.id) →
    (∀ k, named k ≠ some fresh) →
    lookup ord named s rawA a = none →
    (lookup ord named (matchOrCreate ord named s rawA a fresh).1 rawB b = some fresh ↔
      named rawB = none ∧ a.key = b.key ∧
        (ord a.content = ord b.content ∨
          (a.kind.isLabel = true ∧ b.kind.isLabel = true ∧
            ∀ d ∈ s.g, eligible s.call d = true → d.key = b.key →
              ord d.content ≠ ord b.content)))

/-- Under `Uniq` a sentence is the same concept as at most one matchable concept. -/
abbrev Spec.sentence_match_unique : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (call : List ι) (g : List (Concept ι κ τ)) (a : Item κ τ) (c d : Concept ι κ τ),
    Uniq ord call g →
    a.kind.isLabel = false →
    c ∈ g → d ∈ g →
    eligible call c = true → eligible call d = true →
    same ord a c.toItem = true → same ord a d.toItem = true →
    c = d

/-- Under `Uniq` a text is the same concept as two matchable concepts only when it is a label,
one of the two is a label in another order and the other a sentence in the text's order. -/
abbrev Spec.two_matches : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (call : List ι) (g : List (Concept ι κ τ)) (a : Item κ τ) (c d : Concept ι κ τ),
    Uniq ord call g →
    c ∈ g → d ∈ g →
    eligible call c = true → eligible call d = true →
    same ord a c.toItem = true → same ord a d.toItem = true →
    c ≠ d →
    a.kind.isLabel = true ∧
      ((c.kind.isLabel = true ∧ ord c.content ≠ ord a.content ∧
          ord d.content = ord a.content ∧ d.kind.isLabel = false) ∨
        (d.kind.isLabel = true ∧ ord d.content ≠ ord a.content ∧
          ord c.content = ord a.content ∧ c.kind.isLabel = false))

/-- A declared Observation that reaches no durable name is refused as a repeat exactly when a
stored Observation has its key and its order sequence; a reordered one is not a repeat. One that
reaches a name is refused, in any order, exactly when a stored Observation, the name's target
itself for one, has the target's key: as today. With no such Observation the text is matched to
the target (`named_match`). -/
abbrev Spec.repeatsObservation_iff : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option ι) (g : List (Concept ι κ τ)) (raw : κ) (a : Item κ τ),
    repeatsObservation ord named g raw a = true ↔
      a.kind = .observation ∧
        ∃ c ∈ g, c.kind = .observation ∧
          ((nameOf named raw a = none ∧ c.key = a.key ∧ ord c.content = ord a.content) ∨
            ∃ d ∈ g, nameOf named raw a = some d.id ∧ c.key = d.key)

/-- On a graph that passes the load check, a content reference resolves to a concept exactly
when that concept is a non-Observation with its key and either has its order and no other label
holds the key, or is a label and no other concept has its order. So a stored Logic or Constraint
is found by its own order unless a label holds its key too, and is never found by a reordered
reference; a label is found by any order of its words. This is the key leg only: a reference whose
key is a durable name's reaches the name's target first, in any order. -/
abbrev Spec.resolveRef_iff : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (g : List (Concept ι κ τ)) (key : κ) (text : τ) (i : ι),
    LoadOk ord g →
    (g.map (·.id)).Nodup →
    (resolveRef ord g key text = .concept i ↔
      ∃ c ∈ g, c.id = i ∧ c.kind ≠ .observation ∧ c.key = key ∧
        ((ord c.content = ord text ∧
            ∀ d ∈ g, d.key = key → d.kind.isLabel = true → d = c) ∨
          (c.kind.isLabel = true ∧
            ∀ d ∈ g, d.kind ≠ .observation → d.key = key → ord d.content = ord text → d = c)))

/-- On a graph that passes the load check, two candidates of one content reference are a label
in another order and a sentence in the reference's order: the only ambiguity the rule adds. -/
abbrev Spec.ref_two_candidates : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (g : List (Concept ι κ τ)) (key : κ) (text : τ) (c d : Concept ι κ τ),
    LoadOk ord g →
    c ∈ refCands ord g key text →
    d ∈ refCands ord g key text →
    c ≠ d →
    (c.kind.isLabel = true ∧ ord c.content ≠ ord text ∧
        ord d.content = ord text ∧ d.kind.isLabel = false) ∨
      (d.kind.isLabel = true ∧ ord d.content ≠ ord text ∧
        ord c.content = ord text ∧ c.kind.isLabel = false)

/-- Any two hits the cross-layer key dedupe puts in one group are the same concept, so a group
never holds a statement and a reordered one. -/
abbrev Spec.dedupe_same : Prop :=
  ∀ {κ τ ω : Type} [DecidableEq κ] [DecidableEq ω] (ord : τ → ω) (hits : List (Item κ τ)),
    ∀ grp ∈ dedupe ord hits, ∀ a ∈ grp, ∀ b ∈ grp, same ord a b = true

/-- A hit that is the same concept as every member of a group already there joins one: the key
dedupe starts no second group for it. -/
abbrev Spec.dedupe_joins : Prop :=
  ∀ {κ τ ω : Type} [DecidableEq κ] [DecidableEq ω] (ord : τ → ω) (hits : List (Item κ τ))
    (c : Item κ τ),
    (∃ grp ∈ dedupe ord hits, ∀ m ∈ grp, same ord c m = true) →
    (dedupe ord (hits ++ [c])).length = (dedupe ord hits).length

/-- For text with no `A` after its first word, the order sequence is `normalize_tokens`
(`Canonical.tokensF`): the stems the key sorts, before the sort. -/
abbrev Spec.orderF_eq_tokensF : Prop :=
  ∀ (stop : Token → Bool) (stem : Token → Token) (s : Text),
    (∀ t ∈ (written s).tail, t ≠ ['A']) →
    orderF stop stem s = Lambo.Canonical.tokensF stop stem s

end Lambo.Statement

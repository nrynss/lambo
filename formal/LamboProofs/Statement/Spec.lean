/-
# Statement identity: when a canonical-key hit is the same concept (#375)

**This is the rule #375's Rust will implement, not what the Rust does today.** Today every key
hit is a match: `canonicalize` returns the key's holder without reading its content, so a Logic
`the embedder depends on the store` is folded into `the store depends on the embedder`. The
canonical key itself (`Canonical.lean`) does not change.

The rule. Entity and Resource are labels; Logic, Constraint and Observation are sentences. A new
text and a stored concept are the same concept (`same`) when their keys are equal and, if either
is a sentence, their order sequences are equal too. The order sequence (`orderF`) is the stems in
the order written, stopwords dropped, except that the stopword `a` counts as a word unless it is
the text's first word. Two labels match on the key alone, as today.

Rust this is to become: `ordered_stems` and `same_concept` beside `canonical_key` and
`canonicalize` (`src/graph/canonical.rs`); `Graph::insert_concept`'s key gate, `concept_by_key`
and the load check (`src/graph/graph.rs`, `graph/keys.rs`, `graph/invariants.rs`);
`resolve_concept` and `reject_repeated_observation` (`src/graph/derive.rs`), the plan and the
commit of `src/graph/hybrid.rs`, `resolve` and `resolve_dependency` (`src/graph/action.rs`);
`resolve_reference_scoped` (`src/surface/resolve.rs`) and the retract target
(`src/memory/writes.rs`); the key leg of the cross-layer dedupe (`src/recall/layered.rs`);
`plan_rekey` (`src/store/rekey.rs`).

Results:
* `same_order`, `find_same`: a match with a sentence on either side has that sentence's word
  order, so a reordered statement is never merged; `label_same_iff`, `label_find_by_key`: labels
  behave as today.
* `find_iff`: under the invariant the match is decided by which concepts exist, not by their
  order or ids; `restatement_matches`, `created_then_matched`: a restatement in the same order
  matches, also one the same call created.
* `insert_uniq`, `create_uniq`, `uniq_mono`, `rekey_uniq`: the invariant `Uniq` (the load check,
  `LoadOk`) is kept by the insert gate, by match-or-create, by removal and by a guarded re-key.
* `sentence_match_unique`, `two_matches`: a sentence has at most one match; a label can have
  two, a label in another order and a concept in its own order, and `find` takes the second.
* `named_match`: a durable name's key still captures every order and kind.
* `repeatsObservation_iff`, `resolveRef_sound`, `ref_two_candidates`, `dedupe_same`: the repeat
  refusal, a content reference and the cross-layer key dedupe never join a statement to a
  reordered one.
* `orderF_eq_tokensF`: without an `a` after the first word the order sequence is
  `normalize_tokens`.

`same` is not an equivalence relation across kinds; `Examples.lean` has the counterexample, what
follows from it, and the pairs the order rule still merges.

Boundary: the order sequence is computed from content at compare time and is a parameter
(`ord`) of the graph results, so a change of tokenizer (#374) changes it for every stored
concept at once; nothing here says `Uniq` survives that. Not modelled: synonyms changing between
a concept's write and a later compare, repository-scoped Resource keys (labels, matched on the
key), the id and name legs of reference resolution and retired names (`Names.lean`), the
exact-content leg of retract, the vector leg of the cross-layer dedupe and its one copy per
tier, the hybrid similarity merge and its guards, the stores' indexes, and concurrency.
-/

import LamboProofs.Canonical

namespace Lambo.Statement

open Lambo.Canonical (Text Token words camel lowerA stemOrKeep dropEmpty trim)

/-! ## The order sequence -/

/-- A text's words before the stopword filter: `tokens`' split and lowercasing. -/
def lowered (s : Text) : List Token := (words (camel false s)).map (List.map lowerA)

/-- The words that count for order: stopwords are dropped, except an `a` that is not the first
word. -/
def keepOrder (stop : Token → Bool) : List Token → List Token
  | [] => []
  | w :: ws => (if stop w then [] else [w]) ++ ws.filter (fun t => !stop t || t == ['a'])

/-- `ordered_stems` (to be added to `src/graph/canonical.rs`): the kept words in the order
written, stemmed as `normalize_tokens` stems them, empty stems dropped. Never sorted. -/
def orderF (stop : Token → Bool) (stem : Token → Token) (s : Text) : List Token :=
  dropEmpty ((keepOrder stop (lowered s)).map (stemOrKeep stem))

/-- The order sequence of content, through the synonym lookup `canonical_key` makes. -/
def statementOrder (stop : Token → Bool) (stem : Token → Token) (syn : Text → Option Text)
    (s : Text) : List Token :=
  let raw := trim s
  orderF stop stem ((syn raw).getD raw)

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
(`written_this_call`, `call_by_key`). -/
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

/-- `canonicalize`: a durable name with the text's key decides first, on the key alone as
today; otherwise `find`. -/
def lookup (ord : τ → ω) (named : κ → Option ι) (s : St ι κ τ) (a : Item κ τ) : Option ι :=
  match named a.key with
  | some t => some t
  | none => (find ord s.call s.g a).map (·.id)

/-- `resolve_concept` (derive, the hybrid commit, a `parent_of` end) and `record_action`'s
`resolve`: reuse the match, else create the concept under `fresh` and remember the call made it. -/
def matchOrCreate (ord : τ → ω) (named : κ → Option ι) (s : St ι κ τ) (a : Item κ τ)
    (fresh : ι) : St ι κ τ × ι :=
  match lookup ord named s a with
  | some i => (s, i)
  | none => ({ g := s.g ++ [{ toItem := a, id := fresh }], call := fresh :: s.call }, fresh)

/-- `reject_repeated_observation`: a declared Observation is a repeat when a stored Observation
is the same concept. -/
def repeatsObservation (ord : τ → ω) (g : List (Concept ι κ τ)) (a : Item κ τ) : Bool :=
  decide (a.kind = .observation) &&
    g.any (fun c => decide (c.kind = .observation) && same ord a c.toItem)

/-! ## Content references -/

/-- What a content reference names (`Resolved`, the key leg). -/
inductive Resolved (ι : Type) where
  | missing
  | concept (id : ι)
  | ambiguous (ids : List ι)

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

/-- Where every matchable concept is a label, a label is matched by its key alone, as
`concept_by_key` does today. -/
abbrev Spec.label_find_by_key : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (call : List ι) (g : List (Concept ι κ τ)) (a : Item κ τ),
    Uniq ord call g →
    (∀ c ∈ g, eligible call c = true → c.kind.isLabel = true) →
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
    (named : κ → Option ι) (s : St ι κ τ) (a : Item κ τ) (fresh : ι),
    Uniq ord s.call s.g →
    fresh ∉ s.g.map (·.id) →
    Uniq ord (matchOrCreate ord named s a fresh).1.call (matchOrCreate ord named s a fresh).1.g

/-- Removing concepts (retract, GC, an alias repair) and ending the call keep `Uniq`. -/
abbrev Spec.uniq_mono : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (call call' : List ι) (g g' : List (Concept ι κ τ)),
    Uniq ord call g →
    (∀ c ∈ g', c ∈ g) →
    (∀ i ∈ call', i ∈ call) →
    Uniq ord call' g'

/-- A re-key of one concept keeps the load check when the concept is an Observation or no
other non-Observation is the same concept under the new key (`plan_rekey`'s collision rule). -/
abbrev Spec.rekey_uniq : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (pre post : List (Concept ι κ τ)) (c : Concept ι κ τ) (k : κ),
    LoadOk ord (pre ++ c :: post) →
    (c.kind = .observation ∨
      ∀ d ∈ pre ++ post, eligible ([] : List ι) d = true →
        same ord { c.toItem with key := k } d.toItem = false) →
    LoadOk ord (pre ++ { c with key := k } :: post)

/-- A text whose key is a durable name's is that name's target, whatever its type or word
order, and nothing is created: names keep today's key-only rule. -/
abbrev Spec.named_match : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option ι) (s : St ι κ τ) (a : Item κ τ) (fresh t : ι),
    named a.key = some t →
    matchOrCreate ord named s a fresh = (s, t)

/-- A restatement matches: a text with the key and order sequence of a matchable concept is
that concept, whatever either type, and nothing is created. -/
abbrev Spec.restatement_matches : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option ι) (s : St ι κ τ) (a : Item κ τ) (fresh : ι) (c : Concept ι κ τ),
    Uniq ord s.call s.g →
    named a.key = none →
    c ∈ s.g →
    eligible s.call c = true →
    c.key = a.key →
    ord c.content = ord a.content →
    matchOrCreate ord named s a fresh = (s, c.id)

/-- Within a call, a later text with the key and order of one the call just created is that
concept, an Observation included (`call_by_key`). -/
abbrev Spec.created_then_matched : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option ι) (s : St ι κ τ) (a b : Item κ τ) (fresh : ι),
    Uniq ord s.call s.g →
    fresh ∉ s.g.map (·.id) →
    lookup ord named s a = none →
    b.key = a.key →
    ord b.content = ord a.content →
    lookup ord named (matchOrCreate ord named s a fresh).1 b = some fresh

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

/-- A declared Observation is refused as a repeat exactly when a stored Observation has its
key and its order sequence; a reordered one is not a repeat. -/
abbrev Spec.repeatsObservation_iff : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (g : List (Concept ι κ τ)) (a : Item κ τ),
    repeatsObservation ord g a = true ↔
      a.kind = .observation ∧
        ∃ c ∈ g, c.kind = .observation ∧ c.key = a.key ∧ ord c.content = ord a.content

/-- A content reference resolves only to a non-Observation with its key that is a label or has
the reference's order sequence: never to a reordered statement. -/
abbrev Spec.resolveRef_sound : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (g : List (Concept ι κ τ)) (key : κ) (text : τ) (i : ι),
    resolveRef ord g key text = .concept i →
    ∃ c ∈ g, c.id = i ∧ c.kind ≠ .observation ∧ c.key = key ∧
      (c.kind.isLabel = true ∨ ord c.content = ord text)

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

/-- For text with no `a` after its first word, the order sequence is `normalize_tokens`
(`Canonical.tokensF`): the stems the key sorts, before the sort. -/
abbrev Spec.orderF_eq_tokensF : Prop :=
  ∀ (stop : Token → Bool) (stem : Token → Token) (s : Text),
    (∀ t ∈ (lowered s).tail, t ≠ ['a']) →
    orderF stop stem s = Lambo.Canonical.tokensF stop stem s

end Lambo.Statement

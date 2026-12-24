/-
# Statement identity: when a canonical-key hit is the same concept (#375)

The rule #375's Rust implements. Before #375 every key hit was a match: `canonicalize` returned
the key's holder without reading its content, so a Logic `the embedder depends on the store` was
folded into `the store depends on the embedder`. The canonical key itself (`Canonical.lean`) did
not change. Statements that an earlier build folded are not separated again: the second text was
never stored.

The rule. Entity and Resource are labels; Logic, Constraint and Observation are sentences. A new
text and a stored concept are the same concept (`same`) when their keys are equal and, if either
is a sentence, their order sequences are equal too. The order sequence (`orderF`) is the stems in
the order written, stopwords dropped, except that a word written exactly `A` counts unless it is
the text's first word. Two labels match on the key alone, as before #375.

Rust: every place that decides identity by key or by a durable name.
* `ordered_stems` (`orderF`), `is_label`, `same_concept` (`same`) and `canonicalize` with its
  write-step form `canonicalize_in_call` and its name leg `name_leg` (`lookup`), in
  `src/graph/canonical.rs`; `Graph::match_concept` (`find`) and its two legs `match_exact` and
  `match_label` (`src/graph/graph/keys.rs`); the callers `canonicalize_keyed`,
  `legacy_non_resource` and `infer_identity` with its rule `infer_from`
  (`src/graph/resource.rs`);
* the durable-name rule in the name leg: `Graph::name_for_text` (`nameOf`), `Graph::name_accepts`
  (`accepts`), `row_leads_to` (`rowLeads`), whose test for one candidate (`under_row`) the legacy
  synonym import `upgrade` shares (`src/graph/graph/names.rs`), and the typed refusal
  `ReferenceRefusalKind::NameOrder` (`src/types/reference.rs`), built by
  `Graph::name_order_refusal`;
* `Graph::insert_concept`'s key gate (`same_concept_other_than`), the load check and what a
  hybrid plan treats as changed (`src/graph/graph.rs`, `graph/keys.rs`, `graph/invariants.rs`,
  `graph/txn.rs`). `Graph::concept_by_key` reads the key alone and is kept, crate-private, for
  repository-scoped Resource keys;
* derive: the one dry run `plan_ends` (`src/graph/derive/plan.rs`; one lookup is `plan_one`, whose
  legs `match_in_call` are `match_concept`'s over the graph and the concepts planned so far, and
  `infer_in_call` gives a `parent_of` end its identity under a repository scope), whose `End`s the
  checks that run before a write compare in place of keys: `validate_planned`'s reflexive pair,
  `reject_repeated_observation`, `reject_second_hierarchical_parent` (`src/graph/derive.rs`) and
  `reject_parent_of_cycles` (`src/graph/derive/cycles.rs`); and the write step `resolve_concept`;
* hybrid: the pre-pass (`validate_graph_inputs_scoped`, which runs the same dry run on every
  call, and `validate_pairs`), the plan (`plan_inputs_from`), `merge_guard` and the commit
  (`derive_planned`, `resolve_concept`), in `src/graph/hybrid.rs`;
* `resolve`, `resolve_dependency` and `unresolved_ids` (`src/graph/action.rs`); the name checks of
  a derive over the dry run's ends (`validate_planned`, `src/graph/cite.rs`);
* `resolve_reference_scoped` (`src/surface/resolve.rs`) and the retract target
  (`resolve_concept`, `src/memory/writes.rs`);
* the cross-layer dedupe (`HitIdentity`, `merge`, `src/recall/layered.rs`), the type guard of
  `canon alias-preview --similar` (`detect_similar`, `src/canon/similar.rs`) and `plan_rekey`
  with `Held::same` (`same` on rows, `src/store/rekey.rs`).

The stores cannot read a word order, so their unique index on the key covers labels only
(`concepts_key_label_idx` on SQLite and CockroachDB, `concepts_key_digest_label_idx` on
PostgreSQL). `Uniq` for sentences is kept in RAM alone, by the insert gate and the load check.

Results:
* `same_order`, `find_same`: a match with a sentence on either side has that sentence's word
  order; `label_same_iff`, `label_find_by_key`: labels match by key alone, as before #375, unless
  a sentence holds the same key.
* `sentence_fold`: with the durable names counted in, a sentence is matched to a stored concept
  only when that concept has its word order, or a name it reaches is bound to that concept and
  either the name has its word order or its synonym row leads there.
* `find_iff`: under the invariant the match is decided by which concepts exist, not by their
  order or ids; `restatement_matches`: a restatement in the same order matches;
  `created_match_iff`: exactly which later text of a call is a concept the call has created.
* `insert_uniq`, `create_uniq`, `uniq_mono`, `rekey_plan_uniq`: the invariant `Uniq` (the load
  check, `LoadOk`) is kept by the insert gate, by match-or-create, by removal and by a whole
  re-key plan. `create_names_ok`: match-or-create never makes a concept whose key a durable name
  holds, whether the name's text was matched or refused, so the insert gate's name check never
  refuses one.
* `sentence_match_unique`, `two_matches`: a sentence has at most one match; a label can have
  two, a label in another order and a concept in its own order, and `find` takes the second.
* `named_match`, `refused_iff`, `refused_writes_nothing`: a durable name is asked before `find`.
  A label that reaches one is its target in any order, as before. A sentence is its target when
  an acceptance rule holds: its order is the name's, or the target's, or its synonym row leads
  to the target. Any other sentence is refused, and a refused text writes nothing. So the name's
  own words and a same-order restatement of the target are never refused, and the reverse of a
  named statement is not folded into it (`named_reorder_refused` in `Examples.lean`),
  unless the name itself is spelled in the reverse order (`name_in_reverse_order_folds`).
* `named_answer_stable`: what a text that reaches a name is answered depends on the name's target
  and on no other concept. So the ack and the commit agree whatever the call plans or creates in
  between, and no unrelated write turns a text the name accepted into a refused one.
* `repeatsObservation_iff`: the repeat refusal, which for a text a name holds is the one from
  before #375, on the key of the name's target; `resolveRef_iff`, `ref_two_candidates`: what a
  content reference resolves to, and its one ambiguity; `dedupe_same`, `dedupe_joins`: the
  cross-layer key dedupe groups same concepts and only those.
* `orderF_eq_tokensF`: without an `A` after the first word the order sequence is
  `normalize_tokens`.

`same` is not an equivalence relation across kinds; `Examples.lean` has the counterexample, what
follows from it, and the pairs the order rule still merges or newly splits.

**Planned, not in the Rust yet (#385, #402, #403).** The sections titled "Planned" hold the rule that
is to replace `lookup` on the write path, beside the definitions the Rust follows today (`orderF`,
`same`, `accepts`, `find`, `lookup`), which do not change here. It rests on three decisions of the
owner of 2026-12-24: a label that matches two concepts is refused, not given to one of them; a
sentence that reaches a durable name is accepted only in the target's own word order, which
replaces the decision of 2026-12-22 below; and an action keeps its type, Resource, and carries its
word order in its stored key. It also takes the plan's answers to two questions the owner has not
ruled on by themselves: a label still reaches a durable name in any order (`ownOrder` and
`nameOrder_iff` say so), and a `depends_on` text or an undeclared `parent_of` end is still asked as
a label.
* `match_never_moves`: a text that is a stored concept stays that concept, or is refused as
  ambiguous, whatever concepts and names are added later, as long as the text's key does not change
  and with two exceptions. A text that is an Observation its own call created is not that
  Observation in a later call: it is a new concept there, or another stored one
  (`call_observation_moves`). And a name declared on the words of a text that a legacy synonym row
  keys elsewhere takes the text over (`name_beside_row_moves_label`, both in `Examples.lean`).
* `ambiguous_iff`: only a label is ever ambiguous, between a label in another order and a sentence
  in its own (`Clash`), and the refusal lists those two.
* `sentence_own_order`: a sentence is only ever a concept in its own word order, with no exception
  for names or synonym rows. `nameOrder_iff`: exactly what a name refuses.
* `refusal_writes_nothing`; `planned_only_refuses`: for a text of a given kind the rule creates
  what `lookup`'s match-or-create does and matches nothing that `lookup` does not, so `Uniq` and
  `NamesOk` are kept. An action's text changes kind, from `resource` to `action`, so there the two
  differ further: its reverse is matched today and is created under the plan.
* An action is a sentence (`Kind.action`), so all of the above and every result about `same` hold
  for it. `actionKey_iff`, `actionKey_apart`: its stored key determines its canonical key and word
  order, and is no other concept's key. `write_keyOk`, `ofRow_toRow`: it reads back as the same
  action.
* `index_of_load`: rows that pass the load check satisfy the stores' unique index, provided each
  action key carries the word order of its row's content. Writes make only such rows
  (`toRow_actionRowsOk`). The load check alone does not give it (`load_check_misses_index` in
  `Examples.lean`).

Synonyms change the key and never the order sequence, which is a function of the content alone:
`declare_synonym` is session state that can change after a concept is written, and a sequence
read through it could make two stored statements the same concept with no write to either
(`synonym_order_breaks_uniq`). So a synonym still joins two labels, and since #375 does not join
two sentences or a label and a sentence. A synonym of a durable name still reaches the name's
target, whatever the types: the registry is asked with the text's synonym-free key, as
`Graph::name_target` asks it, and then, which #375 added, with the key its synonym gives (`nameOf`,
`synonym_onto_name`); the row that gave that key leads to the target, which is the third
acceptance rule.

The acceptance rules are the owner's decision of 2026-12-22 (option B of the design note), which the
Rust follows until the planned rule above replaces them. They apply to a text declared Logic,
Constraint or Observation. Labels, undeclared `parent_of` ends, content references and the retract
target stay key-only: each is asked as a label.

Boundary: the order sequence is computed from content at compare time and is a parameter
(`ord`) of the graph results, so a change of tokenizer (#374) changes it for every stored
concept at once; nothing here says `Uniq` survives that, and `rekey_plan_uniq` asks for the new
sequence to be checked on the rows that keep their key. A text's synonym row is an input (`Row`):
that `a.key` is the key its target text gives, and which retired aliases held one of the row's
keys, is not derived. Not modelled either: repository-scoped Resource
keys (labels, matched on the key), the id and name legs of reference resolution and retired names
(`Names.lean`), the exact-content leg of retract, the vector leg of the cross-layer dedupe and
its one copy per tier, the hybrid similarity merge and its guards, the stores' indexes (the planned
part states the labels index as `IndexOk`), that the
re-key's loop ends (its refused set only grows), and concurrency. Of the planned rule, not modelled:
that a refusal of one text refuses its whole call; the rule that one text declared under two types in
a call is one concept or the call is refused, which `judge` applied text by text does not give
(`text_twice_in_call` in `Examples.lean`); the edges an action writes; how the stores search and
re-key action keys; and builds that do not know the action key. Nor is a path-like action text under
a repository scope, which the plan leaves a label under its path's key. That key drops a line
reference, so `/etc/app.conf now listens on 0.0.0.0:443` and the same text with `:80` have one key
and stay one concept: nothing here is about such a text. Nor is a text's key changing between two
writes, which is a third way for a match to move. A `depends_on` text or undeclared `parent_of` end
under a repository scope takes its path's key once that path is stored (`infer_from`), so
`docs/reference` goes from an unscoped Resource to the scoped one with no refusal. A tokenizer
change (#374) changes keys too. Nor is the removal of a concept, which can move a match as well: a
label refused between two concepts is the other one once the first is retracted or collected, and an
alias repair makes the alias's text a name of the ruling.
-/

import LamboProofs.Canonical

namespace Lambo.Statement

open Lambo.Canonical (Text Token words camel lowerA stemOrKeep dropEmpty joinSp canonicalKeyF)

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

/-- `ordered_stems` (`src/graph/canonical.rs`): the kept words in the order
written, stemmed as `normalize_tokens` stems them, empty stems dropped. Never sorted, and no
synonym lookup. -/
def orderF (stop : Token → Bool) (stem : Token → Token) (s : Text) : List Token :=
  dropEmpty ((keepOrder stop (written s)).map (stemOrKeep stem))

/-! ## Concepts and the match -/

/-- `ConceptType`, and `action`, which is not one. `action` is the planned kind of an action's own
text (#385): `record_action`'s `action` argument, stored as a Resource under an action key
(`actionKey`). No Rust makes one yet: today that text is a `resource`. -/
inductive Kind where
  | entity | logic | constraint | resource | observation | action
  deriving DecidableEq, Repr

/-- Entity and Resource are labels; Logic, Constraint and Observation are sentences, and so is the
planned `action`. -/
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

/-- `same_concept`: equal keys and, unless both are labels, equal order sequences. `ord` is the
order sequence of a content, which the Rust computes from the stored content at compare time and
never stores. -/
def same (ord : τ → ω) (a b : Item κ τ) : Bool :=
  decide (a.key = b.key) &&
    ((a.kind.isLabel && b.kind.isLabel) || decide (ord a.content = ord b.content))

/-- The concepts a write may match: every non-Observation, and whatever this call created
(`created_this_call`, which derive's and the hybrid commit's write steps fill only where they
create and pass to `canonicalize_in_call`). `call` must not hold what the call only matched, as
derive's `written_this_call` and the hybrid commit's `written` do: a stored Observation matched
through its durable name would become matchable, and `Uniq` over the call would no longer follow
from the load check (`call_holds_created_only` in `Examples.lean`). -/
def eligible (call : List ι) (c : Concept ι κ τ) : Bool :=
  decide (c.kind ≠ .observation) || decide (c.id ∈ call)

/-- A matchable concept with the text's key and order sequence. -/
def exactHit (ord : τ → ω) (call : List ι) (a : Item κ τ) (c : Concept ι κ τ) : Bool :=
  eligible call c && decide (c.key = a.key) && decide (ord c.content = ord a.content)

/-- A matchable label with a label text's key. -/
def labelHit (call : List ι) (a : Item κ τ) (c : Concept ι κ τ) : Bool :=
  eligible call c && decide (c.key = a.key) && (a.kind.isLabel && c.kind.isLabel)

/-- `Graph::match_concept`, the key step of `canonicalize`: the concept with the text's key and
order if there is one (`match_exact`); otherwise, for a label, the label with its key
(`match_label`). The Rust reads the non-Observations from the key index and the Observations the
call created from the call's set, and takes the lowest id where the model takes the first in the
list; under `Uniq` each leg has one candidate at most (`find_iff`), so neither choice decides. -/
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

/-- What `Graph::assert_invariants` checks at a load, where before #375 it checked key
uniqueness: `Uniq` over the non-Observations. -/
abbrev LoadOk (ord : τ → ω) (g : List (Concept ι κ τ)) : Prop := Uniq ord ([] : List ι) g

/-! ## Match or create -/

/-- A graph during one write call: its concepts and the ids the call has created. -/
structure St (ι κ τ : Type) where
  g : List (Concept ι κ τ)
  call : List ι

/-- A durable name as the registry holds it under its key: the concept it is bound to, and the
order sequence of the name as registered (`ordered_stems` of `ConceptName.name`). -/
structure Name (ι ω : Type) where
  target : ι
  order : ω
  deriving DecidableEq

/-- What `canonicalize` answers for a text: no concept (`Unmatched`), a concept (`Matched`), or a
refusal that names the durable name's target (an `Err` carrying
`ReferenceRefusalKind::NameOrder`, so no caller can take it for "unmatched" and create the
concept). -/
inductive Answer (ι : Type) where
  | unmatched
  | matched (id : ι)
  | refused (target : ι)
  deriving DecidableEq

/-- `Graph::name_for_text`: the durable name a text reaches. `raw` is the text's key read without
synonyms, which is all `Graph::name_target` asks with; `a.key` is read through them and differs
from `raw` only for a text that has a synonym. Asking with `a.key` too came with #375: without it
a synonym of a named statement matches nothing, and `insert_concept` then refuses the concept
created for it, because the name holds its key (`synonym_onto_name` in `Examples.lean`). -/
def nameOf (named : κ → Option (Name ι ω)) (raw : κ) (a : Item κ τ) : Option (Name ι ω) :=
  (named raw).or (named a.key)

/-- A text's legacy synonym row, for the third acceptance rule of a durable name. The key of the
row's target text is the text's own `key`, which is read through the row, so only the rest is
here: `verbatim`, the target text itself taken as a key, because some legacy rows hold a
canonical key and stemming one again can change it; and `retired`, the targets of the retired
aliases whose concept held either key. -/
structure Row (ι κ : Type) where
  verbatim : κ
  retired : List ι

/-- The concepts under a row's key in either form, Observations included, and the targets of the
retired aliases under it: the candidates `upgrade` (`src/graph/graph/names.rs`) collects for a
row. The import takes a row only when they are one concept. -/
def rowCands (g : List (Concept ι κ τ)) (r : Row ι κ) (a : Item κ τ) : List ι :=
  (g.filter (fun c => decide (c.key = a.key) || decide (c.key = r.verbatim))).map (·.id) ++
    r.retired

/-- `row_leads_to`: the text has a synonym row and the row leads to `t`. The names
entry under the row's key is `t`, or `t` is among the row's candidates. Among them, not the only
one: the name has already chosen the target, so other holders of the key leave nothing to decide,
and #375 itself lets a reversed statement hold it too. Were the target required to be the only
one, storing such a statement would turn a text that matched into a refused one
(`second_row_spelling` in `Examples.lean`). The Rust scans no graph for `rowCands`: an id is
among the concepts under the row's key exactly when its own node's key is (`under_row`), so it
reads the target's node and then the retired aliases whose target it is. -/
def rowLeads (named : κ → Option (Name ι ω)) (g : List (Concept ι κ τ)) (row : Option (Row ι κ))
    (a : Item κ τ) (t : ι) : Bool :=
  match row with
  | none => false
  | some r =>
    (named a.key).any (fun n => decide (n.target = t)) || decide (t ∈ rowCands g r a)

/-- `Graph::name_accepts`: whether a text that reaches the durable name `n` is its
target. A label always is, as before #375. A sentence is when one of three rules holds: its order
sequence is the name's; or it is the target's; or its synonym row leads to the target (`leads`,
which `lookup` fills with `rowLeads`). The order of the row's own target text is never
compared. -/
def accepts (ord : τ → ω) (g : List (Concept ι κ τ)) (leads : ι → Bool) (a : Item κ τ)
    (n : Name ι ω) : Bool :=
  a.kind.isLabel || decide (ord a.content = n.order) ||
    g.any (fun d => decide (d.id = n.target) && decide (ord d.content = ord a.content)) ||
    leads n.target

/-- `canonicalize` (`canonicalize_in_call`): a durable name the text reaches decides first
(`name_leg`), and answers its target or a refusal (`accepts`); a text that reaches none is asked
of `find`. A name whose target is gone refuses as `Retired` before either, which is `Names.lean`'s
and is not modelled here. -/
def lookup (ord : τ → ω) (named : κ → Option (Name ι ω)) (row : Option (Row ι κ)) (s : St ι κ τ)
    (raw : κ) (a : Item κ τ) : Answer ι :=
  match nameOf named raw a with
  | some n =>
    if accepts ord s.g (rowLeads named s.g row a) a n then .matched n.target
    else .refused n.target
  | none =>
    match find ord s.call s.g a with
    | some c => .matched c.id
    | none => .unmatched

/-- What `Graph::insert_concept` requires of a durable name and the load check tests: only the
name's target may hold its key. Observations are not exempt. -/
def NamesOk (named : κ → Option (Name ι ω)) (g : List (Concept ι κ τ)) : Prop :=
  ∀ c ∈ g, ∀ n, named c.key = some n → c.id = n.target

/-- `resolve_concept` (derive's declared concepts, and the `parent_of` ends of derive and hybrid),
the hybrid commit's own step for each declared concept, and `record_action`'s `resolve`: reuse the
match, else create the concept under `fresh` and remember the call made it. The result is the
concept the text is, or `none` for a refused text, which changes nothing (in the Rust the whole
call is refused, at the ack and again at the commit). Every such step looks among what the call
created: before #375 the hybrid step for a declared concept asked only `canonicalize`, which never
matches an Observation, so an Observation one call declared in two spellings became two concepts.
The dry run `plan_ends` is the same fold over the texts of a call with nothing written: its
`End::New` is the concept this function would create. -/
def matchOrCreate (ord : τ → ω) (named : κ → Option (Name ι ω)) (row : Option (Row ι κ))
    (s : St ι κ τ) (raw : κ) (a : Item κ τ) (fresh : ι) : St ι κ τ × Option ι :=
  match lookup ord named row s raw a with
  | .matched i => (s, some i)
  | .refused _ => (s, none)
  | .unmatched =>
    ({ g := s.g ++ [{ toItem := a, id := fresh }], call := fresh :: s.call }, some fresh)

/-- `reject_repeated_observation` (the `Canonical` strategy's pre-pass; hybrid does not run it):
a declared Observation is a repeat when a stored Observation is the same concept. A text that
reaches a durable name keeps the check from before #375, on the key of the name's target alone
(`PlannedEnd::named`, whose `key` is then the target's): a text the
name accepts is matched to the target whatever the target's own words, the name's own words for
one, so comparing orders would drop it without a refusal. -/
def repeatsObservation (ord : τ → ω) (named : κ → Option (Name ι ω)) (g : List (Concept ι κ τ))
    (raw : κ) (a : Item κ τ) : Bool :=
  decide (a.kind = .observation) &&
    g.any (fun c => decide (c.kind = .observation) &&
      match nameOf named raw a with
      | some n => g.any (fun d => decide (d.id = n.target) && decide (c.key = d.key))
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

/-- A hit joins the first group whose every member is the same concept, else starts one. The
Rust (`merge`) asks that no member hold the hit's key as another concept (`HitIdentity::opposes`);
on the key leg every member of a group has the hit's key, so that is this test. A member that
joined by vector under another key does not block a join, which is outside this model. -/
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

/-! ## Planned: a write matches one concept or is refused (#402, #403)

Not in the Rust yet. `judge` is to replace `lookup` on the write path. A citation goes on looking a
concept up as it does now. -/

/-- The stored concepts a text is the same concept as, among those a write may match. `find` takes
one of them; `refCands` is this list for a content reference. -/
def cands (ord : τ → ω) (call : List ι) (g : List (Concept ι κ τ)) (a : Item κ τ) :
    List (Concept ι κ τ) :=
  g.filter (fun c => eligible call c && same ord a c.toItem)

/-- What the planned `canonicalize` answers for a text: no concept, one concept, or one of two
refusals. `nameOrder` is today's `NameOrder`; `ambiguous` is new and carries every candidate. -/
inductive Verdict (ι : Type) where
  | unmatched
  | matched (id : ι)
  | nameOrder (target : ι)
  | ambiguous (ids : List ι)
  deriving DecidableEq

/-- The planned `Graph::name_accepts` (#402): a label that reaches the durable name `n` is its
target in any order, as now; a sentence only in the word order of the target's own content. The
name's spelling and the text's synonym row no longer count, which are the first and third rules of
`accepts`. -/
def ownOrder (ord : τ → ω) (g : List (Concept ι κ τ)) (a : Item κ τ) (n : Name ι ω) : Bool :=
  a.kind.isLabel ||
    g.any (fun d => decide (d.id = n.target) && decide (ord d.content = ord a.content))

/-- The planned `canonicalize`: a durable name decides first, by `ownOrder`; a text that reaches
none is the one concept it is the same as, or a new one, or, with several, refused (#403). As for
`lookup`, a name whose target is gone refuses as `Retired` before either and is not modelled. -/
def judge (ord : τ → ω) (named : κ → Option (Name ι ω)) (s : St ι κ τ) (raw : κ) (a : Item κ τ) :
    Verdict ι :=
  match nameOf named raw a with
  | some n => if ownOrder ord s.g a n then .matched n.target else .nameOrder n.target
  | none =>
    match cands ord s.call s.g a with
    | [] => .unmatched
    | [c] => .matched c.id
    | cs => .ambiguous (cs.map (·.id))

/-- The planned match-or-create: `matchOrCreate` over `judge`. Both refusals leave the graph and
the call as they were; in the Rust either refuses the whole call. -/
def writeText (ord : τ → ω) (named : κ → Option (Name ι ω)) (s : St ι κ τ) (raw : κ)
    (a : Item κ τ) (fresh : ι) : St ι κ τ × Option ι :=
  match judge ord named s raw a with
  | .unmatched =>
    ({ g := s.g ++ [{ toItem := a, id := fresh }], call := fresh :: s.call }, some fresh)
  | .matched i => (s, some i)
  | .nameOrder _ => (s, none)
  | .ambiguous _ => (s, none)

/-- Two stored concepts a label text cannot be told between: `c`, a label with its key in another
word order, and `d`, a sentence with its key in its own. -/
def Clash (ord : τ → ω) (s : St ι κ τ) (a : Item κ τ) (c d : Concept ι κ τ) : Prop :=
  (c ∈ s.g ∧ eligible s.call c = true ∧ c.key = a.key ∧
      c.kind.isLabel = true ∧ ord c.content ≠ ord a.content) ∧
    d ∈ s.g ∧ eligible s.call d = true ∧ d.key = a.key ∧
      d.kind.isLabel = false ∧ ord d.content = ord a.content

/-! ## Planned: the stored key of an action (#385)

Not in the Rust yet. In memory an action is a concept of kind `action` under its canonical key, so
every rule above treats it as a sentence. A store has no such type: it holds a Resource whose key
carries the word order. -/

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

/-! ## Results -/

/-- A match with a sentence on either side has equal order sequences: `same_concept` never
joins a statement to a reordered one. -/
abbrev Spec.same_order : Prop :=
  ∀ {κ τ ω : Type} [DecidableEq κ] [DecidableEq ω] (ord : τ → ω) (a b : Item κ τ),
    same ord a b = true →
    a.kind.isLabel = false ∨ b.kind.isLabel = false →
    ord a.content = ord b.content

/-- Two labels are the same concept exactly when their keys are equal, as before #375. -/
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

/-- A label is matched by its key alone, as `concept_by_key` matched every text before #375,
whenever no matchable sentence holds that key; what the rest of the graph holds does not matter. -/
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
    (named : κ → Option (Name ι ω)) (row : Option (Row ι κ)) (s : St ι κ τ) (raw : κ) (a : Item κ τ)
    (fresh : ι),
    Uniq ord s.call s.g →
    fresh ∉ s.g.map (·.id) →
    Uniq ord (matchOrCreate ord named row s raw a fresh).1.call
      (matchOrCreate ord named row s raw a fresh).1.g

/-- Match-or-create keeps the durable names' keys to their targets: no concept it creates carries
a key a name holds, a text keyed through a synonym included, because a text that reaches a name
is its target or is refused and is never created. So `insert_concept`'s name check never refuses
what match-or-create creates. -/
abbrev Spec.create_names_ok : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι ω)) (row : Option (Row ι κ)) (s : St ι κ τ) (raw : κ) (a : Item κ τ)
    (fresh : ι),
    NamesOk named s.g →
    NamesOk named (matchOrCreate ord named row s raw a fresh).1.g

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

/-- What a durable name accepts. A text that reaches a name, by its key read without synonyms or
else through them, is that name's target, and nothing is created, when it is a label (any order,
as before #375: an undeclared `parent_of` end, a content reference and the retract target are
asked as labels), or its order sequence is the name's (the name's own words), or it is the target's (a
restatement of the target in the same order), or its synonym row leads to the target. None of
these is ever refused. (A repeated Observation is refused apart from this, `repeatsObservation`.) -/
abbrev Spec.named_match : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι ω)) (row : Option (Row ι κ)) (s : St ι κ τ) (raw : κ) (a : Item κ τ)
    (fresh : ι) (n : Name ι ω),
    nameOf named raw a = some n →
    (a.kind.isLabel = true ∨ ord a.content = n.order ∨
      (∃ d ∈ s.g, d.id = n.target ∧ ord d.content = ord a.content) ∨
      rowLeads named s.g row a n.target = true) →
    matchOrCreate ord named row s raw a fresh = (s, some n.target)

/-- What is refused, exactly: a sentence that reaches a durable name whose order sequence is
neither the name's nor the target's, and whose synonym row, if it has one, does not lead to the
target. The refusal names the target. No label is refused, and no text that reaches no name. -/
abbrev Spec.refused_iff : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι ω)) (row : Option (Row ι κ)) (s : St ι κ τ) (raw : κ) (a : Item κ τ)
    (t : ι),
    lookup ord named row s raw a = .refused t ↔
      ∃ n, nameOf named raw a = some n ∧ n.target = t ∧ a.kind.isLabel = false ∧
        ord a.content ≠ n.order ∧ (∀ d ∈ s.g, d.id = t → ord d.content ≠ ord a.content) ∧
        rowLeads named s.g row a t = false

/-- A refused text writes nothing: no concept is created for it, none is matched, and the call's
set does not change. -/
abbrev Spec.refused_writes_nothing : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι ω)) (row : Option (Row ι κ)) (s : St ι κ τ) (raw : κ) (a : Item κ τ)
    (fresh t : ι),
    lookup ord named row s raw a = .refused t →
    matchOrCreate ord named row s raw a fresh = (s, none)

/-- What a text that reaches a durable name is answered depends on the name's target and on
nothing else the graph holds or the call has created. So the dry run at the ack and the commit
answer alike whatever the call plans or creates in between, in either order of its declarations;
and storing the target's reverse, or an Observation with its key, never turns an accepted text
into a refused one. -/
abbrev Spec.named_answer_stable : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι ω)) (row : Option (Row ι κ)) (s s' : St ι κ τ) (raw : κ)
    (a : Item κ τ) (n : Name ι ω),
    nameOf named raw a = some n →
    (∀ c, c.id = n.target → (c ∈ s.g ↔ c ∈ s'.g)) →
    lookup ord named row s raw a = lookup ord named row s' raw a

/-- A sentence is never folded into a concept in another word order, a named one included, unless
a rule of the name says so. When `canonicalize` answers a stored concept for a Logic, Constraint
or Observation text, that concept has the text's order sequence, or the text reaches a durable
name bound to it and either the name has the text's order sequence or the text's synonym row
leads to it. -/
abbrev Spec.sentence_fold : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι ω)) (row : Option (Row ι κ)) (s : St ι κ τ) (raw : κ) (a : Item κ τ)
    (i : ι),
    a.kind.isLabel = false →
    lookup ord named row s raw a = .matched i →
    (∃ c ∈ s.g, c.id = i ∧ ord c.content = ord a.content) ∨
      ∃ n, nameOf named raw a = some n ∧ n.target = i ∧
        (ord a.content = n.order ∨ rowLeads named s.g row a i = true)

/-- A restatement matches: a text that reaches no durable name and has the key and order sequence
of a matchable concept is that concept, whatever either type, and nothing is created. (One that
reaches a name and has the order sequence of the name's target is the target, `named_match`.) -/
abbrev Spec.restatement_matches : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι ω)) (row : Option (Row ι κ)) (s : St ι κ τ) (raw : κ) (a : Item κ τ)
    (fresh : ι) (c : Concept ι κ τ),
    Uniq ord s.call s.g →
    nameOf named raw a = none →
    c ∈ s.g →
    eligible s.call c = true →
    c.key = a.key →
    ord c.content = ord a.content →
    matchOrCreate ord named row s raw a fresh = (s, some c.id)

/-- Within a call, a later text is the concept the call just created exactly when no durable name
holds its synonym-free key, the keys are equal, and either the orders are, or both are labels and
no matchable concept has the later text's key and order (an Observation the call created
included, `created_this_call`). So the checks that run before anything is written (reflexive pairs,
cycles, a second parent, one name for two concepts) identify a planned concept this way, not
by its key (`plan_ends`, `End`). A later text that reaches a name is the name's target or refuses
the call; it is never the planned concept. -/
abbrev Spec.created_match_iff : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι ω)) (rowA rowB : Option (Row ι κ)) (s : St ι κ τ) (rawA rawB : κ)
    (a b : Item κ τ) (fresh : ι),
    Uniq ord s.call s.g →
    fresh ∉ s.g.map (·.id) →
    (∀ k n, named k = some n → n.target ≠ fresh) →
    lookup ord named rowA s rawA a = .unmatched →
    (lookup ord named rowB (matchOrCreate ord named rowA s rawA a fresh).1 rawB b =
        .matched fresh ↔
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
itself for one, has the target's key: as before #375. So under `Canonical` an Observation text is
never folded into a named Observation: every such text that reaches the name is a repeat, one the name
accepts (its own words, the target's order, a synonym row that leads to the target,
`named_match`) and one it refuses as well (`refused_iff`). With no such Observation the text is
the target or is refused, as the name decides. -/
abbrev Spec.repeatsObservation_iff : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι ω)) (g : List (Concept ι κ τ)) (raw : κ) (a : Item κ τ),
    repeatsObservation ord named g raw a = true ↔
      a.kind = .observation ∧
        ∃ c ∈ g, c.kind = .observation ∧
          ((nameOf named raw a = none ∧ c.key = a.key ∧ ord c.content = ord a.content) ∨
            ∃ n, ∃ d ∈ g, nameOf named raw a = some n ∧ d.id = n.target ∧ c.key = d.key)

/-- On a graph that passes the load check, a content reference resolves to a concept exactly
when that concept is a non-Observation with its key and either has its order and no other label
holds the key, or is a label and no other concept has its order. So a stored Logic or Constraint
is found by its own order unless a label holds its key too, and is never found by a reordered
reference; a label is found by any order of its words. This is the key leg only: a reference whose
key is a durable name's reaches the name's target first, in any order, because a reference is
asked as a label (`named_match`). -/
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

/-! ### Planned (#385, #402, #403) -/

/-- When the planned rule keeps a match. When a text is a stored concept, then after any concepts
are stored and any durable names declared, with none removed, it is still that concept, or it is
refused as ambiguous and the refusal lists that concept. So no later write redirects the text to
another concept (#403), with two exceptions, each the negation of a hypothesis:
* the text was matched, by no name, to an Observation its own call created. A later call does not
  match that Observation. There the text is a new concept, or, with no refusal, another stored
  concept it is the same as (`call_observation_moves` in `Examples.lean`);
* a name was declared on the words of a text whose legacy synonym row gives it another key
  (`name_beside_row_moves_label`).

The text is one `raw` and one `a` before and after, so this says nothing about a text whose key
changes in between (the boundary at the top of the file). -/
abbrev Spec.match_never_moves : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named named' : κ → Option (Name ι ω)) (s s' : St ι κ τ) (raw : κ) (a : Item κ τ) (i : ι),
    (∀ c ∈ s.g, c ∈ s'.g) →
    (nameOf named raw a = none → ∀ c ∈ s.g, c.id = i → c.kind = .observation → i ∈ s'.call) →
    (∀ k n, named k = some n → named' k = some n) →
    NamesOk named' s'.g →
    raw = a.key ∨ named' raw = named raw →
    judge ord named s raw a = .matched i →
    judge ord named' s' raw a = .matched i ∨
      ∃ ids, judge ord named' s' raw a = .ambiguous ids ∧ i ∈ ids

/-- When a write is refused as ambiguous, exactly, on a graph that keeps `Uniq` and whose ids are
distinct, which a load checks and match-or-create keeps (`create_uniq`): the text reaches no durable
name and is a label, and beside a label with its key in another word order there is a sentence with
its key in its own word order (`Clash`). The refusal lists those two and nothing else. So a Logic, Constraint,
Observation or action text is never ambiguous, nor is a label while only labels hold its key. -/
abbrev Spec.ambiguous_iff : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι ω)) (s : St ι κ τ) (raw : κ) (a : Item κ τ),
    Uniq ord s.call s.g →
    (s.g.map (·.id)).Nodup →
    ((∃ ids, judge ord named s raw a = .ambiguous ids) ↔
        nameOf named raw a = none ∧ a.kind.isLabel = true ∧ ∃ c d, Clash ord s a c d) ∧
      ∀ ids, judge ord named s raw a = .ambiguous ids → ∀ c d, Clash ord s a c d →
        ids = [c.id, d.id] ∨ ids = [d.id, c.id]

/-- Under the planned rule a sentence is only ever a concept in its own word order, a durable name
or a synonym row notwithstanding. `sentence_fold` without its exceptions (#402); for an action's
text it is #385's rule. -/
abbrev Spec.sentence_own_order : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι ω)) (s : St ι κ τ) (raw : κ) (a : Item κ τ) (i : ι),
    a.kind.isLabel = false →
    judge ord named s raw a = .matched i →
    ∃ c ∈ s.g, c.id = i ∧ ord c.content = ord a.content

/-- What the planned `NameOrder` refuses, exactly: a sentence that reaches a durable name and is
not in the word order of the name's target. A label is never refused by it, nor is a restatement of
the target in the target's order. -/
abbrev Spec.nameOrder_iff : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι ω)) (s : St ι κ τ) (raw : κ) (a : Item κ τ) (t : ι),
    judge ord named s raw a = .nameOrder t ↔
      ∃ n, nameOf named raw a = some n ∧ n.target = t ∧ a.kind.isLabel = false ∧
        ∀ d ∈ s.g, d.id = t → ord d.content ≠ ord a.content

/-- Under the planned rule a text refused for either reason writes nothing: no concept is created,
none is matched, and the call's set does not change. -/
abbrev Spec.refusal_writes_nothing : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι ω)) (s : St ι κ τ) (raw : κ) (a : Item κ τ) (fresh : ι),
    ((∃ t, judge ord named s raw a = .nameOrder t) ∨
      ∃ ids, judge ord named s raw a = .ambiguous ids) →
    writeText ord named s raw a fresh = (s, none)

/-- What the planned rule changes in `lookup`, for a text of a given kind: only that some matches
become refusals. It creates a concept exactly when `lookup` finds none, so what it writes is what
match-or-create writes, and the load check and the names' keys are kept as before (`create_uniq`,
`create_names_ok`); and when it matches, it is the concept `lookup` answers, whatever the text's
synonym row. It does not compare an action's text with what is done today, because that text is
looked up as a `resource` now and as an `action` under the plan. -/
abbrev Spec.planned_only_refuses : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι ω)) (row : Option (Row ι κ)) (s : St ι κ τ) (raw : κ) (a : Item κ τ)
    (fresh : ι),
    (writeText ord named s raw a fresh).1 = (matchOrCreate ord named row s raw a fresh).1 ∧
      ∀ i, judge ord named s raw a = .matched i → lookup ord named row s raw a = .matched i

/-- Two texts have one action key exactly when their canonical keys and their word orders are both
equal, whatever synonyms either key was read through. So the stores' index accepts two actions that
differ only in direction and still rejects a second copy of one. -/
abbrev Spec.actionKey_iff : Prop :=
  ∀ (stop : Token → Bool) (stem : Token → Token) (syn syn' : Text → Option Text) (s t : Text),
    NoSepA stop stem →
    (actionKey (canonicalKeyF stop stem syn s) (orderF stop stem s) =
        actionKey (canonicalKeyF stop stem syn' t) (orderF stop stem t) ↔
      canonicalKeyF stop stem syn s = canonicalKeyF stop stem syn' t ∧
        orderF stop stem s = orderF stop stem t)

/-- An action key is never the canonical key of any text, nor a repository-scoped path's key. So an
action shares no stored key with a label or a scoped path. -/
abbrev Spec.actionKey_apart : Prop :=
  ∀ (stop : Token → Bool) (stem : Token → Token) (syn : Text → Option Text) (key s rest : Text)
    (order : List Token),
    Lambo.Canonical.NoSep stop stem →
    actionKey key order ≠ canonicalKeyF stop stem syn s ∧
      actionKey key order ≠ scopedPrefix ++ rest

/-- Every key a write makes is `KeyOk`: the canonical key of a text, for a concept of any kind, and
the key of a repository-scoped path, which is never an action's. -/
abbrev Spec.write_keyOk : Prop :=
  ∀ {ι τ : Type} (stop : Token → Bool) (stem : Token → Token) (syn : Text → Option Text)
    (s rest : Text) (c : Concept ι Text τ),
    Lambo.Canonical.NoSep stop stem →
    (c.key = canonicalKeyF stop stem syn s ∨
      (c.kind ≠ .action ∧ c.key = scopedPrefix ++ rest)) →
    KeyOk c

/-- A concept stored and read back is itself: a restart keeps an action an action, under its own
canonical key, and turns nothing else into one. -/
abbrev Spec.ofRow_toRow : Prop :=
  ∀ {ι τ : Type} (ord : τ → List Token) (c : Concept ι Text τ),
    KeyOk c → ofRow (toRow ord c) = c

/-- The rows written for a graph have consistent action keys, which is what `index_of_load` asks
for beside the load check. -/
abbrev Spec.toRow_actionRowsOk : Prop :=
  ∀ {ι τ : Type} (ord : τ → List Token) (g : List (Concept ι Text τ)),
    (∀ c ∈ g, KeyOk c) →
    ActionRowsOk ord (g.map (toRow ord))

/-- Rows that pass the load check, and whose action keys carry the word order of their own content,
satisfy the stores' unique index. The load check alone does not give it: it reads an action's word
order from the content and the index reads it from the key
(`load_check_misses_index` in `Examples.lean`). The first hypothesis, that no word of an order
sequence is empty or holds a separator, is true of `orderF` when no stem holds one (`NoSepA`;
`orderF_good` in `Proofs.lean`). -/
abbrev Spec.index_of_load : Prop :=
  ∀ {ι τ : Type} [DecidableEq ι] (ord : τ → List Token) (rows : List (Concept ι Text τ)),
    (∀ t, ∀ w ∈ ord t, Lambo.Canonical.Good w) →
    LoadOk ord (rows.map ofRow) →
    ActionRowsOk ord rows →
    IndexOk rows

end Lambo.Statement

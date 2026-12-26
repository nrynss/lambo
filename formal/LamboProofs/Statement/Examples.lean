/-
# Statement identity: worked cases and findings (#375, #385, #402, #403, #374)

Concrete cases, checked by `decide`, of the rule in `Statement/Spec.lean`, which the Rust
implements. **Every theorem in this file is a finding about that rule**: the issues' pairs,
what the order rule still merges or newly splits, what follows from `same` not being an equivalence
relation across kinds, where a match can still move, what the name rule costs, and what the stored
key of an action does. A docs page may not cite this file.

The stopwords are the real `STOPWORDS` (`Canonical.stop0`). The stemmer is `Canonical.stem0`
with a few more Snowball English stems, written by hand; the cases depend only on which words
share a stem, never on the stem's spelling, and `src/graph/canonical/statement_tests.rs` asserts
`ordered_stems` on the texts of #375's cases, and `src/graph/stored_key.rs` asserts the two action
keys of `issue385`.

## Results

* `issue375_pairs`: the issue's four pairs share a key and are not the same Logic concept,
  `migrate A to B` / `migrate B to A` included, which the plain stopword-free sequence merges
  (`plain_order_merges_migrate`).
* `restatements_match`: the same statement in another case, spacing, article or word ending is
  the same concept, `the lease` / `lease`, a first-word `A` and `holds a lease` /
  `holds the lease` included.
* `labels_ignore_order`: two labels match on the key, in any order, as before #375.
* `order_rule_merges`: what the order rule still merges.
* `order_rule_splits`: what it newly splits, where the key alone merged, and what that does to a
  reference and to a repeated Observation.
* `label_text_merges_reversed`: reversed sentences that both arrive as labels still merge, as two
  `produces` texts of `record_action` do, and a content reference reaches a reversed sentence
  stored as a label.
* `named_reorder_refused`: a sentence that reaches a durable name in a word order that is not its
  target's is refused, where before #375 it was folded into the target; the target's own words
  and a label in any order are still the target.
* `issue402`: the issue's case and its row cases. The reverse of a statement is refused when the
  name spells that reverse, and when a synonym row that spells it leads to the statement, as a
  Logic, a Constraint and an Observation; until #402 each was folded into the statement.
* `strict_name_costs`: what the refusal costs. A name's own words typed as a sentence, a harmless
  reordering of them, a restatement that differs in a capital `A`, the text of a legacy synonym
  row, and a stored statement's own text when a row keys it apart from a name are refused too.
* `named_observation_repeats`: the reverse of a named Observation and the name's own words are
  refused by the name under both strategies, and each is a repeat under `Canonical` as well.
* `synonym_joins_labels_only`, `synonym_order_breaks_uniq`: a synonym does not join two
  sentences, nor a label and a sentence, and why the order sequence must not read the synonym
  table; `synonym_onto_name`: why the name registry must be asked with the synonym's key too.
* `same_not_transitive`, `label_has_two_matches`, `reference_ambiguous`: `same` is not transitive
  across kinds, so a label can match two stored concepts, and is then refused as a content
  reference is. `label_fallback_not_stable`: what #403 fixed. Until then the statement won, so a
  label's match changed when a statement was created.
* `call_holds_created_only`: a call may match the Observations it created, not those it matched.
* `issue403`, `prefer_label_moves`: the issue's last write is refused, in its mirror case too,
  which preferring the label would not fix.
* `call_observation_moves`, `name_beside_row_moves_label`: the two ways a match can still move while
  the text's key stays the same and nothing is removed. A text that is an Observation of its own
  call is a new concept or another stored one in a later call, and a name declared on the words of a
  text that has a legacy synonym row takes the text over: a label always, and a sentence when the
  name's target has its word order (it is refused otherwise).
* `text_twice_in_call`: one text under two types in a call is two concepts or a refusal, by the
  order of the two, when `lookup` is applied text by text; the Rust refuses both orders.
* `rekey_plan_cases`: rows may trade keys, and two statements in different orders may take one
  new key.
* `order_rule_change_breaks_uniq`: `Uniq` depends on the order function, so a tokenizer change
  can break it without any key changing. The rounds, which look only at rows that move, do not
  notice; step 4 of the re-key checks the rows that stay and sets the later one aside.

The stored key of an action (#385):
* `issue385`, `old_action_rows`: the two reversed actions are two concepts with two stored
  keys; an action stored before #385 is still matched in its own order, and its reverse is a
  new action.
* `uniq_alone_misses_index`: rows that pass `LoadOk` and break the unique index, when an
  action's stored key does not carry its content's word order. The load check refuses them by
  its other part (`ActionRowsOk`).

`demote` (#386):
* `demote_unnamed`: on a chunk no durable name touches, `demote` does what the loop before #386
  did (`demoteOld`): the same Observations in the same order, identical sentences included, and
  the same ids. The cases beside it: that loop kept the sentences before a refused one; the same
  chunk is now refused and nothing of it is stored; a sentence that states the ruling in its own
  order is the ruling, so a returned id can be old and can repeat; a name whose target is worded
  otherwise refuses its own words, and a name whose target is gone refuses every sentence with
  its key; and a sentence with its full stop reaches a name only since #374.

Boundary: each case is one concrete input; the general statements are in the specification.
-/

import LamboProofs.Statement.Proofs

namespace Lambo.Statement

open Lambo.Canonical (Text Token stop0 stem0 keyF tokensF canonicalKeyF joinSp)

/-! ## The order rule on concrete text -/

def stemTable1 : List (String × String) :=
  [("depends", "depend"), ("depending", "depend"), ("embedder", "embedd"),
   ("embedders", "embedd"), ("stores", "store"), ("replaces", "replac"),
   ("migrate", "migrat"), ("expires", "expir"), ("holds", "hold"), ("moved", "move"),
   ("issue", "issu"), ("blocks", "block"), ("blocked", "block")]

/-- `stem0` with the stems above. -/
def stem1 (t : Token) : Token :=
  match stemTable1.find? (fun p => p.1.toList == t) with
  | some p => p.2.toList
  | none => stem0 t

/-- The order sequence of a string, with the concrete tables and no synonyms. -/
def ord1 (s : String) : List Token := orderF stop0 stem1 s.toList

/-- A text of a given type, keyed by the canonical key. -/
def item (k : Kind) (s : String) : Item Text String :=
  { kind := k, key := keyF stop0 stem1 s.toList, content := s }

/-- Whether two typed texts are the same concept. -/
def same1 (a b : Item Text String) : Bool := same ord1 a b

/-- **The issue's pairs.** Each pair shares a canonical key, so before #375 the second was folded
into the first; under the rule neither is the same Logic concept as its reverse. -/
theorem issue375_pairs :
    ((item .logic "the store depends on the embedder").key =
        (item .logic "the embedder depends on the store").key ∧
      same1 (item .logic "the store depends on the embedder")
        (item .logic "the embedder depends on the store") = false) ∧
    ((item .logic "X replaces Y").key = (item .logic "Y replaces X").key ∧
      same1 (item .logic "X replaces Y") (item .logic "Y replaces X") = false) ∧
    ((item .logic "retry before failover").key = (item .logic "failover before retry").key ∧
      same1 (item .logic "retry before failover") (item .logic "failover before retry") = false) ∧
    ((item .logic "migrate A to B").key = (item .logic "migrate B to A").key ∧
      same1 (item .logic "migrate A to B") (item .logic "migrate B to A") = false) := by
  decide

/-- The issue's own proposal, the stems `key_tokens` gives in order, does not separate
`migrate A to B` from `migrate B to A`: `a` is a stopword, so both are `migrat b`. Counting a
later `A` as a word does. -/
theorem plain_order_merges_migrate :
    tokensF stop0 stem1 "migrate A to B".toList = tokensF stop0 stem1 "migrate B to A".toList ∧
      ord1 "migrate A to B" ≠ ord1 "migrate B to A" := by
  decide

/-- A restatement in the same order is the same concept: case, separators, stopwords, word
endings, `the lease` / `lease`, a first-word `A`, and a lowercase article `a` anywhere. -/
theorem restatements_match :
    same1 (item .logic "the store depends on the embedder")
        (item .logic "Store depending on embedders") = true ∧
      same1 (item .constraint "the lease") (item .constraint "lease") = true ∧
      same1 (item .logic "A lease expires") (item .logic "the lease expires") = true ∧
      same1 (item .logic "A lease expires") (item .observation "lease-expires") = true ∧
      same1 (item .logic "store_depends on embedder") (item .entity "store depends embedder")
        = true ∧
      same1 (item .logic "store holds a lease") (item .logic "store holds the lease") = true ∧
      same1 (item .logic "store holds a lease") (item .logic "store holds lease") = true := by
  decide

/-- Two labels match on the key in any order, as before #375; a label and a sentence in different
orders do not. -/
theorem labels_ignore_order :
    same1 (item .entity "user schema") (item .entity "schema user") = true ∧
      same1 (item .entity "user schema") (item .resource "schema of the user") = true ∧
      same1 (item .entity "user schema") (item .logic "schema user") = false ∧
      same1 (item .entity "user schema") (item .logic "user schema") = true := by
  decide

/-- **What the order rule still merges.** A stopword other than `a` used as a term
(`on` / `off`); statements that differ only in stopwords (`and` / `or`, `to` / `for`); a
first-word `A` that is a name, not an article; `a` used as a name in lower case; `blocks` and
`is blocked on`, which say opposite things and differ only in stopwords and a word ending; and a
number and its negative, because `-` separates words. Each pair is one Logic concept, with or
without a durable name on either. -/
theorem order_rule_merges :
    same1 (item .logic "switch on to off") (item .logic "switch off to on") = true ∧
      same1 (item .logic "retry and fail") (item .logic "retry or fail") = true ∧
      same1 (item .logic "copy X to Y") (item .logic "copy X for Y") = true ∧
      same1 (item .logic "A replaces B") (item .logic "replaces B") = true ∧
      same1 (item .logic "migrate a to b") (item .logic "migrate b to a") = true ∧
      same1 (item .logic "issue 402 blocks issue 385")
        (item .logic "issue 402 is blocked on issue 385") = true ∧
      same1 (item .logic "the retry limit is -1") (item .logic "the retry limit is 1") = true := by
  decide

/-- A registry with no durable name. -/
def noName : Text → Option (Name Nat) := fun _ => none

/-- `Uniq` over a concrete graph is decidable, for the cases below. -/
instance {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq τ] [DecidableEq ω]
    (ord : τ → ω) (call : List ι) (g : List (Concept ι κ τ)) : Decidable (Uniq ord call g) := by
  unfold Uniq
  infer_instance

/-- A stored concept with id `i`. -/
def stored (i : Nat) (k : Kind) (s : String) : Concept Nat Text String :=
  { toItem := item k s, id := i }

/-- What a content reference resolves to. -/
def ref1 (g : List (Concept Nat Text String)) (s : String) : Resolved Nat :=
  resolveRef ord1 g (keyF stop0 stem1 s.toList) s

/-- **What the order rule newly splits.** An article written `A` after the first word counts as a
word: in a text all in capitals, and at the start of a later sentence. Each pair shares a key and
was one concept before #375; under the rule it is two Logic concepts, so nothing is lost. But a content
reference that spells the article the other way finds nothing, which refuses its call, and a
second Observation that does so is not refused as a repeat. -/
theorem order_rule_splits :
    ((item .logic "STORE HOLDS A LEASE").key = (item .logic "store holds a lease").key ∧
      same1 (item .logic "STORE HOLDS A LEASE") (item .logic "store holds a lease") = false) ∧
    ((item .logic "It fails. A retry follows").key =
        (item .logic "It fails. The retry follows").key ∧
      same1 (item .logic "It fails. A retry follows")
        (item .logic "It fails. The retry follows") = false) ∧
    ref1 [stored 1 .logic "It fails. A retry follows"] "It fails. The retry follows" = .missing ∧
    repeatsObservation ord1 noName [stored 1 .observation "It fails. A retry follows"]
      (item .observation "It fails. The retry follows").key
      (item .observation "It fails. The retry follows") = false := by
  decide

/-- What the write path makes of a text that has no synonym row, so both its keys are one. -/
def look1 (named : Text → Option (Name Nat)) (g : List (Concept Nat Text String))
    (a : Item Text String) : Answer Nat :=
  lookup ord1 named ⟨g, []⟩ a.key a

/-- **Reversed sentences that both arrive as labels still merge.** The `produces` and `modifies`
texts of `record_action` are Resources, its `depends_on` text and an undeclared `parent_of` end are
Entities, so two reversed sentences given only there are one concept: the second is folded into the
first, and the call reports success, as before #375. Until #385 the commonest case was the action
text itself, which is a sentence now (`issue385`). And a content reference to the reverse of a
sentence stored as a label resolves to it, as it does not when the sentence is a Logic. -/
theorem label_text_merges_reversed :
    look1 noName [stored 1 .resource "moved lease from store to graph"]
        (item .resource "moved lease from graph to store") = .matched 1 ∧
      same1 (item .entity "the store depends on the embedder")
        (item .entity "the embedder depends on the store") = true ∧
      ref1 [stored 1 .entity "the embedder depends on the store"]
        "the store depends on the embedder" = .concept 1 ∧
      ref1 [stored 1 .logic "the embedder depends on the store"]
        "the store depends on the embedder" = .missing := by
  decide

/-- A registry with one durable name, bound to concept `i`. -/
def namedAt (i : Nat) (name : String) (k : Text) : Option (Name Nat) :=
  if k = keyF stop0 stem1 name.toList then some ⟨i⟩ else none

/-- A registry with one durable name, bound to concept 1. -/
def named1 : String → Text → Option (Name Nat) := namedAt 1

/-- What the write path makes of a text that has the synonym row `s` for `target`: the text's key is
the one the row's target gives. -/
def lookRow (named : Text → Option (Name Nat)) (g : List (Concept Nat Text String))
    (k : Kind) (s target : String) : Answer Nat :=
  lookup ord1 named ⟨g, []⟩ (keyF stop0 stem1 s.toList)
    { kind := k, key := keyF stop0 stem1 target.toList, content := s }

/-- **A durable name refuses a sentence in another word order.** With the Logic
`the store depends on the embedder` stored, its reverse is a new concept. Once that Logic is named
`store-depends-embedder`, the reverse reaches the name by its key and is refused, where before #375 it was
folded into the named Logic and the call reports success; declared as an Observation it is refused
the same way. The same holds when the name's target says something else (`embedder ruling`): no
sentence with the name's key is then the target, the name's own words included.
What the name still accepts: a restatement of the target in the target's order,
and a label in any order (an undeclared `parent_of` end, a content reference, the retract target),
which is why a reversed content reference still reaches the named Logic. -/
theorem named_reorder_refused :
    let g := [stored 1 .logic "the store depends on the embedder"]
    let own := named1 "store-depends-embedder"
    look1 noName g (item .logic "the embedder depends on the store") = .unmatched ∧
      look1 own g (item .logic "the embedder depends on the store") = .refused 1 ∧
      look1 own g (item .observation "the embedder depends on the store") = .refused 1 ∧
      look1 own [stored 1 .logic "embedder ruling"]
        (item .logic "the embedder depends on the store") = .refused 1 ∧
      look1 own [stored 1 .logic "embedder ruling"]
        (item .logic "the store depends on the embedder") = .refused 1 ∧
      look1 own g (item .logic "Store depending on embedders") = .matched 1 ∧
      look1 own g (item .entity "the embedder depends on the store") = .matched 1 := by
  decide

/-- The synonym `register_user` for `create_user`. -/
def syn1 (t : Text) : Option Text :=
  if t = "register_user".toList then some "create_user".toList else none

/-- A text of a given type, keyed through `syn1`. -/
def itemSyn (k : Kind) (s : String) : Item Text String :=
  { kind := k, key := canonicalKeyF stop0 stem1 syn1 s.toList, content := s }

/-- **#402.** With the Logic `the store depends on the embedder` named `embedder-depends-store`, a
name that spells its reverse, the reversed statement is refused, as a Constraint and an Observation
too; until #402 the name's own words were accepted, so it was folded into that Logic and the call
reported success. It is refused as well when a synonym row that spells the reverse leads to the
Logic, and when the name's target says the opposite of what the text's row leads to, whether or not
that opposite statement is stored: until #402 a row that led to the target was accepted, and a row
is read by its key alone. The target's own words are still the target, a label still reaches it in
any order, and a name on other words changes nothing. -/
theorem issue402 :
    let g := [stored 1 .logic "the store depends on the embedder"]
    let own := named1 "embedder-depends-store"
    let rev := "the embedder depends on the store"
    look1 own g (item .logic rev) = .refused 1 ∧
      look1 own g (item .constraint rev) = .refused 1 ∧
      look1 own g (item .observation rev) = .refused 1 ∧
      (∀ k ∈ [Kind.logic, .constraint, .observation],
        lookRow (named1 "store-depends-embedder") g k rev "the store depends on the embedder"
          = .refused 1) ∧
      lookRow (namedAt 2 "X replaces Y") [stored 2 .logic rev] .logic "Y replaces X"
        "the store depends on the embedder" = .refused 2 ∧
      lookRow (namedAt 2 "X replaces Y") (g ++ [stored 2 .logic rev]) .logic "Y replaces X"
        "the store depends on the embedder" = .refused 2 ∧
      look1 own g (item .logic "Store depending on embedders") = .matched 1 ∧
      look1 own g (item .entity rev) = .matched 1 ∧
      look1 (named1 "retry-policy") g (item .logic rev) = .unmatched := by
  decide

/-- **What the refusal costs.** It also refuses sentences that are not reversals; nothing is
written for any of them. Before #375 each was folded into the name's target. Until #402 the
second, fourth and fifth still were, and the third when the name is the statement's words in order.
* A harmless reordering of a name's words: with `writer-lease` naming a ruling in other words, the
  Logic `lease of the writer` is refused.
* The name's own words typed as a Logic, when the ruling says it in other words: `embedder ruling`.
* A restatement that differs only in a capital `A` after the first word (`order_rule_splits`):
  with `STORE HOLDS A LEASE` named, the Logic `store holds a lease` is refused, whether the name is
  the statement's words in order (`store-holds-lease`) or not.
* The text of a legacy synonym row: `register_user`, whose row gives it the key of the named Logic
  `create_user`.
* A second row's spelling of a name: `RULE LEASE`, beside the name `lease rule`.
* A stored statement's own text. The Logic `register_user` was written under the legacy synonym
  row `register_user` for `create_user`, so its key is `create_user`'s, and the name
  `user-register` is bound to another ruling. The text `register_user` reaches the name by its
  synonym-free key: refused, where with no name it is that Logic. -/
theorem strict_name_costs :
    look1 (named1 "writer-lease") [stored 1 .logic "one holder at a time"]
        (item .logic "lease of the writer") = .refused 1 ∧
      look1 (named1 "embedder-ruling") [stored 1 .logic "the store depends on the embedder"]
        (item .logic "embedder ruling") = .refused 1 ∧
      look1 (named1 "lease-store-holds") [stored 1 .logic "STORE HOLDS A LEASE"]
        (item .logic "store holds a lease") = .refused 1 ∧
      look1 (named1 "store-holds-lease") [stored 1 .logic "STORE HOLDS A LEASE"]
        (item .logic "store holds a lease") = .refused 1 ∧
      lookRow (named1 "create-user") [stored 1 .logic "create_user"] .logic "register_user"
        "create_user" = .refused 1 ∧
      lookRow (named1 "lease rule") [stored 1 .logic "the store depends on the embedder"] .logic
        "RULE LEASE" "the store depends on the embedder" = .refused 1 ∧
      (let g := [stored 1 .logic "signup ruling",
          { toItem := itemSyn .logic "register_user", id := 2 }]
       lookRow noName g .logic "register_user" "create_user" = .matched 2 ∧
         lookRow (named1 "user-register") g .logic "register_user" "create_user"
           = .refused 1) := by
  decide

/-- **A named Observation does not take a reordered Observation.** The Observation
`retry before failover` is named `retry-before-failover`. Its reverse, declared as an Observation,
is refused by the name under both strategies, where hybrid folded it before #375, and the `Canonical`
pre-pass also counts it a repeat, as before #375; with no name it is neither. The name's own
words, when the target says something else, are refused by the name as well since #402, and are a
repeat too: the repeat check tests the target's key, not a word order. Until #402 the name
accepted them, so `Canonical` refused them as a repeat and hybrid, which does not run that check,
folded them into the Observation. -/
theorem named_observation_repeats :
    let g := [stored 1 .observation "retry before failover"]
    let rev := item .observation "failover before retry"
    let words := item .observation "embedder ruling"
    look1 (named1 "retry-before-failover") g rev = .refused 1 ∧
      repeatsObservation ord1 (named1 "retry-before-failover") g rev.key rev = true ∧
      repeatsObservation ord1 noName g rev.key rev = false ∧
      look1 noName g rev = .unmatched ∧
      repeatsObservation ord1 (named1 "embedder-ruling") g words.key words = true ∧
      look1 (named1 "embedder-ruling") g words = .refused 1 := by
  decide

/-! ## Synonyms -/

/-- **A synonym still joins two labels, and does not join two sentences or a label and a
sentence.** It gives both texts one key, as before #375, and leaves their order sequences different. So
an action or `depends_on` text that is a synonym of a stored Logic does not reach it, nor a
Logic that is a synonym of a stored Entity. The text still matches itself. -/
theorem synonym_joins_labels_only :
    same1 (itemSyn .entity "register_user") (itemSyn .entity "create_user") = true ∧
      (itemSyn .logic "register_user").key = (itemSyn .logic "create_user").key ∧
      same1 (itemSyn .logic "register_user") (itemSyn .logic "create_user") = false ∧
      same1 (itemSyn .entity "register_user") (itemSyn .logic "create_user") = false ∧
      same1 (itemSyn .resource "register_user") (itemSyn .logic "create_user") = false ∧
      same1 (itemSyn .logic "register_user") (itemSyn .entity "create_user") = false ∧
      same1 (itemSyn .logic "register_user") (itemSyn .logic "register_user") = true := by
  decide

/-- **A synonym of a named statement must reach the name.** The Logic `create_user` is named
`create-user`. Asked with the synonym-free key of `register_user`, as `Graph::name_target` asks,
the registry has no answer, and the text matches no concept either; the concept then created would carry
the key the name holds, which `insert_concept` refuses with an error that stops a replay. Asked
with the synonym's key as well, the text reaches the name. Its words are not the target's, so as a
sentence it gets the name's typed refusal, also when the name's target says something else; as a
label it is the target. Until #402 its row made the sentence the target. -/
theorem synonym_onto_name :
    let g := [stored 1 .logic "create_user"]
    let a := itemSyn .logic "register_user"
    named1 "create-user" (item .logic "register_user").key = none ∧
      matchText ord1 [] g a = .unmatched ∧
      (named1 "create-user" a.key).map (·.target) = some 1 ∧
      lookRow (named1 "create-user") g .logic "register_user" "create_user" = .refused 1 ∧
      lookRow (named1 "create-user") [stored 1 .logic "signup ruling"] .logic "register_user"
        "create_user" = .refused 1 ∧
      lookRow (named1 "create-user") g .entity "register_user" "create_user" = .matched 1 := by
  decide

/-- The rejected order sequence, read through the synonym `Y replaces X` for
`X replaces Y`. -/
def ordSyn (s : String) : List Token :=
  ord1 (if s = "Y replaces X" then "X replaces Y" else s)

/-- **Why the order sequence does not follow synonyms.** Two stored statements pass the load
check; were the sequence read through the synonym table, declaring one as a synonym of the other
would make them fail it, with no key and no concept changed. -/
theorem synonym_order_breaks_uniq :
    LoadOk ord1
        [stored 1 .logic "X replaces Y", stored 2 .logic "Y replaces X"] ∧
      ¬ LoadOk ordSyn
        [stored 1 .logic "X replaces Y", stored 2 .logic "Y replaces X"] := by
  decide +kernel

/-! ## Across kinds

Small graphs over numbers: a key is a number, a content is its list of words, and the order
sequence is the content itself. -/

/-- A concept with id `i`, type `k`, key `key` and words `ws`. -/
def mk (i : Nat) (k : Kind) (key : Nat) (ws : List Nat) : Concept Nat Nat (List Nat) :=
  { kind := k, key := key, content := ws, id := i }

/-- The Entity `schema user`. -/
def labelBA : Concept Nat Nat (List Nat) := mk 1 .entity 7 [2, 1]
/-- The Logic `user schema`. -/
def stmtAB : Concept Nat Nat (List Nat) := mk 2 .logic 7 [1, 2]
/-- The text `user schema`, as an Entity. -/
def probeAB : Item Nat (List Nat) := { kind := .entity, key := 7, content := [1, 2] }

/-- **`same` is not transitive across kinds.** The Entity `schema user` is the same concept as
the Entity `user schema`, and that as the Logic `user schema`, but the Entity `schema user` is
not the same concept as the Logic `user schema`. -/
theorem same_not_transitive :
    same id labelBA.toItem probeAB = true ∧ same id probeAB stmtAB.toItem = true ∧
      same id labelBA.toItem stmtAB.toItem = false := by
  decide

/-- What the write path makes of the text `user schema`, as an Entity, in a call that has created
`call`. -/
def lookAB (call : List Nat) (g : List (Concept Nat Nat (List Nat))) : Answer Nat :=
  lookup id (fun _ => (none : Option (Name Nat))) ⟨g, call⟩ probeAB.key probeAB

/-- `match_concept` before #403: the concept with the text's key and order if there was one,
otherwise, for a label, the label with its key. -/
def findOld (call : List Nat) (g : List (Concept Nat Nat (List Nat))) (a : Item Nat (List Nat)) :
    Option (Concept Nat Nat (List Nat)) :=
  (g.find? (fun c => eligible call c && decide (c.key = a.key) &&
      decide (c.content = a.content))).or
    (g.find? (fun c => eligible call c && decide (c.key = a.key) &&
      (a.kind.isLabel && c.kind.isLabel)))

/-- **A label can match two stored concepts.** A graph holding the Entity `schema user` and the
Logic `user schema` passes the load check, yet the Entity text `user schema` is the same concept
as both, and is refused with both listed, whatever their order. So `Uniq` does not make a label's
match unique, and the Rust must not pick by lowest id. -/
theorem label_has_two_matches :
    LoadOk id [labelBA, stmtAB] ∧
      same id probeAB labelBA.toItem = true ∧ same id probeAB stmtAB.toItem = true ∧
      lookAB [] [labelBA, stmtAB] = .ambiguous [1, 2] ∧
      lookAB [] [stmtAB, labelBA] = .ambiguous [2, 1] := by
  decide

/-- **Before #403 a label's match by key alone was not stable.** The statement in the text's own
order was taken before a label in another. With only the Entity `schema user` stored, the Entity
text `user schema` matched it; once the Logic `user schema` existed, the same text matched that
instead, and the write's edges went to the Logic with no error. The text is now refused there. A
hybrid plan's match must still be decided again at the commit, against the graph as the call has
written it: the refusal can arise in between. -/
theorem label_fallback_not_stable :
    findOld [] [labelBA] probeAB = some labelBA ∧
      findOld [] [labelBA, stmtAB] probeAB = some stmtAB ∧
      lookAB [] [labelBA] = .matched 1 ∧
      lookAB [] [labelBA, stmtAB] = .ambiguous [1, 2] := by
  decide

/-- **A content reference can be ambiguous on a graph that passes the load check.** The
reference `user schema` has two candidates, the Entity `schema user` and the Logic
`user schema`, and is refused; the reference `schema user` has one. -/
theorem reference_ambiguous :
    LoadOk id [labelBA, stmtAB] ∧
      (refCands id [labelBA, stmtAB] 7 [1, 2]).map (·.id) = [1, 2] ∧
      (refCands id [labelBA, stmtAB] 7 [2, 1]).map (·.id) = [1] := by
  decide

/-- The Observation `user schema`, stored beside the Logic `stmtAB`: Observations may share keys. -/
def obsAB : Concept Nat Nat (List Nat) := mk 3 .observation 7 [1, 2]

/-- **The call's set holds what it created, not what it matched.** A graph with a Logic and an
Observation of one text passes the load check, and the text matches the Logic. If a call that
reached the Observation through its durable name counted it as its own, `Uniq` would fail over the
call. `lookup` then answers ambiguous, between two statements in one word order that no spelling
tells apart; the Rust's `match_exact`, which asks the key index first, would answer the Logic, so
the two agree only while the call holds no more than it created. -/
theorem call_holds_created_only :
    LoadOk id [stmtAB, obsAB] ∧
      lookAB [] [obsAB, stmtAB] = .matched 2 ∧
      ¬ Uniq id [3] [stmtAB, obsAB] ∧
      lookAB [3] [stmtAB, obsAB] = .ambiguous [2, 3] := by
  decide

/-- **What a re-key round accepts.** Two labels may trade keys, which a check of each new key
against the others' present keys would refuse. Two Logic concepts in different orders may take one
new key; in the same order the second is refused, and with it refused the round ends. -/
theorem rekey_plan_cases :
    newlyRefused id (fun i => if i = 1 then some 2 else if i = 2 then some 1 else none) []
        [mk 1 .entity 1 [1], mk 2 .entity 2 [2]] = [] ∧
      newlyRefused id (fun _ => some 3) [] [mk 1 .logic 1 [1, 2], mk 2 .logic 2 [2, 1]] = [] ∧
      newlyRefused id (fun _ => some 3) [] [mk 1 .logic 1 [1, 2], mk 2 .logic 2 [1, 2]] = [2] ∧
      newlyRefused id (fun _ => some 3) [2] [mk 1 .logic 1 [1, 2], mk 2 .logic 2 [1, 2]] = [] := by
  decide

/-- **`Uniq` depends on the order function.** Two Logic concepts with one key and different
order sequences pass the load check; under an order function that gives them the same sequence
they fail it, though no key changed. A tokenizer change (#374) is such a change. A re-key round
under the new function refuses neither, because neither moves: the planner has to check the rows
that keep their key as well, which is step 4 of the re-key (`setAside`, `rekey_plan_load`). -/
theorem order_rule_change_breaks_uniq :
    LoadOk id [mk 1 .logic 7 [1, 2], mk 2 .logic 7 [2, 1]] ∧
      ¬ LoadOk (fun _ : List Nat => ()) [mk 1 .logic 7 [1, 2], mk 2 .logic 7 [2, 1]] ∧
      newlyRefused (fun _ : List Nat => ()) (fun _ => none) []
        [mk 1 .logic 7 [1, 2], mk 2 .logic 7 [2, 1]] = [] := by
  decide

/-! ## A label between two concepts (#403)

What the write path answers, text after text. -/

/-- Texts written one call each to a graph, the new concepts numbered from `i`: the answer to each
text, and the graph at the end. -/
def writes : Nat → List (Concept Nat Text String) → List (Item Text String) →
    List (Answer Nat) × List (Concept Nat Text String)
  | _, g, [] => ([], g)
  | i, g, a :: as =>
    let rest := writes (i + 1) (matchOrCreate ord1 noName ⟨g, []⟩ a.key a i).1.g as
    (look1 noName g a :: rest.1, rest.2)

/-- Texts written in one call to a graph, the new concepts numbered from `i`: the answer to each
text, and the graph at the end. -/
def oneCall (i : Nat) (g : List (Concept Nat Text String)) (as : List (Item Text String)) :
    List (Answer Nat) × List (Concept Nat Text String) :=
  let rec go : Nat → St Nat Text String → List (Item Text String) →
      List (Answer Nat) × List (Concept Nat Text String)
    | _, s, [] => ([], s.g)
    | i, s, a :: as =>
      let rest := go (i + 1) (matchOrCreate ord1 noName s a.key a i).1 as
      (lookup ord1 noName s a.key a :: rest.1, rest.2)
  go i ⟨g, []⟩ as

/-- **#403, and its mirror.** The issue's writes: the Entity `schema user`, the Entity text
`user schema`, the Logic `user schema`, and that Entity text again. The text is the Entity at
first; once the Logic exists it is refused, and both concepts are listed. Mirror: with the Logic
stored first the text is the Logic, and once the Entity `schema user` exists it is refused. In
both, each concept's own words still reach it. A Resource text is refused as an Entity is. -/
theorem issue403 :
    let ba := item .entity "schema user"
    let ab := item .entity "user schema"
    let stmt := item .logic "user schema"
    (writes 1 [] [ba, ab, stmt, ab, ba, stmt, item .resource "user schema"]).1 =
        [.unmatched, .matched 1, .unmatched, .ambiguous [1, 3], .matched 1, .matched 3,
          .ambiguous [1, 3]] ∧
      (writes 1 [] [stmt, ab, ba, ab, ba, stmt]).1 =
        [.unmatched, .matched 1, .unmatched, .ambiguous [1, 3], .matched 3, .matched 1] := by
  decide +kernel

/-- **Preferring the label would not fix #403.** Were a label text to take the label with its key
before the statement in its own order, the issue's case would keep its Entity; but in the mirror
case the text `user schema` is the Logic until the Entity `schema user` is stored, and the Entity
from then on. -/
theorem prefer_label_moves :
    let prefer := fun g => (findOld [] g { probeAB with content := [] }).or (findOld [] g probeAB)
    prefer [labelBA] = some labelBA ∧ prefer [labelBA, stmtAB] = some labelBA ∧
      prefer [stmtAB] = some stmtAB ∧ prefer [stmtAB, labelBA] = some labelBA := by
  decide

/-- **A text that is an Observation of its own call is something else in a later call**, the first
case `match_stays` leaves out. One call declares the Observation `retry before failover` and
the Logic `Retry before failover`, and the Logic is the Observation, which that call created. The
next call matches no Observation, so the same Logic is created there, and is itself from then on.
A label can go to another stored concept instead: the Entity `User schema` is the Observation
`user schema` of its own call, and once the Entity `schema user` is stored it is that Entity, with
no refusal in between (`call_holds_created_only` is why a call may match only what it created). -/
theorem call_observation_moves :
    let obs := item .observation "retry before failover"
    let stmt := item .logic "Retry before failover"
    let g := [stored 1 .observation "retry before failover"]
    let seen := item .observation "user schema"
    let ent := item .entity "User schema"
    let h := [stored 1 .observation "user schema"]
    oneCall 1 [] [obs, stmt] = ([.unmatched, .matched 1], g) ∧
      (writes 2 g [stmt, stmt]).1 = [.unmatched, .matched 2] ∧
      oneCall 1 [] [seen, ent] = ([.unmatched, .matched 1], h) ∧
      (writes 2 h [item .entity "schema user", ent]).1 = [.unmatched, .matched 2] := by
  decide +kernel

/-- **One text under two types in a call.** With the Entity `schema user` stored, a call declares
`user schema` as an Entity and as a Logic. Taken one after the other, the Entity first gives the
stored Entity and a new Logic, two concepts for one text; the Logic first gives the new Logic, and
then the Entity text is ambiguous. So `lookup` alone would accept or refuse the call by the order of
the two entries, and the Rust refuses both orders by two checks of the whole call (`plan_ends`). A
text written alike under two types must be one concept under both (`TypedTwice`). Two spellings of
one text, `User schema` and `user schema`, do the same as one, and a comparison of the texts as
written misses them, so every label text is asked again once the whole call is planned. Before #403 the second entry was skipped whatever its type, when the two were written
alike, and in the first order the Logic was lost. -/
theorem text_twice_in_call :
    let g := [stored 1 .entity "schema user"]
    let ent := item .entity "user schema"
    let stmt := item .logic "user schema"
    let ent' := item .entity "User schema"
    (oneCall 2 g [ent, stmt]).1 = [.matched 1, .unmatched] ∧
      (oneCall 2 g [stmt, ent]).1 = [.unmatched, .ambiguous [1, 2]] ∧
      (oneCall 2 g [ent', stmt]).1 = [.matched 1, .unmatched] ∧
      (oneCall 2 g [stmt, ent']).1 = [.unmatched, .ambiguous [1, 2]] := by
  decide +kernel

/-- **A name can still move a label text that has a legacy synonym row**, the second case
`match_stays` leaves out. The row gives the Entity text `register_user` the key of
`create_user`, and the text is that Entity. Naming another ruling `register-user` is allowed,
because no concept holds that key, and the name is asked first, with the text's own words: the text
is then the ruling. Declared as a Logic the text is refused there, not moved: a sentence can move
that way only between two concepts in its own word order (`sentence_match_order`). -/
theorem name_beside_row_moves_label :
    let g := [stored 1 .entity "create_user", stored 2 .logic "signup ruling"]
    let named := namedAt 2 "register-user"
    lookRow noName g .entity "register_user" "create_user" = .matched 1 ∧
      (∀ c ∈ g, named c.key = none) ∧
      lookRow named g .entity "register_user" "create_user" = .matched 2 ∧
      lookRow named g .logic "register_user" "create_user" = .refused 2 := by
  decide

/-! ## The stored key of an action (#385) -/

/-- `IndexOk` over concrete rows is decidable. -/
instance {ι τ : Type} [DecidableEq ι] [DecidableEq τ] (rows : List (Concept ι Text τ)) :
    Decidable (IndexOk rows) := by
  unfold IndexOk
  infer_instance

/-- **#385.** The issue's two action texts are two concepts, so the edges each call writes start
at its own action; the first text repeated, in other case and with other stopwords, is the first
action. Their rows have different stored keys, pass `LoadOk` and satisfy the unique index. An
action text that spells a ruling's durable name in another order than the ruling's own words is
refused, where before #385 it became the ruling. -/
theorem issue385 :
    let there := "moved lease from store to graph"
    let back := "moved lease from graph to store"
    let g := [stored 1 .action there, stored 2 .action back]
    writes 1 [] [item .action there, item .action back, item .action "Moved the lease from store to graph"]
        = ([.unmatched, .unmatched, .matched 1], g) ∧
      g.map (fun c => (toRow ord1 c).key) =
        ["Action:v1:from graph leas move store\tmove leas from store graph".toList,
          "Action:v1:from graph leas move store\tmove leas from graph store".toList] ∧
      g.map (fun c => (toRow ord1 c).kind) = [.resource, .resource] ∧
      LoadOk ord1 ((g.map (toRow ord1)).map ofRow) ∧ IndexOk (g.map (toRow ord1)) ∧
      look1 (named1 "embedder-depends-store") [stored 1 .logic "the store depends on the embedder"]
        (item .action "the embedder depends on the store") = .refused 1 := by
  decide +kernel

/-- **Actions stored before #385 keep their plain key**, and count as labels. Repeating one in
its own order is still that action. Its reverse is a new action, and the two pass `LoadOk` and
the unique index together. Citing the new action by its text then finds both and is refused,
because a label answers in any order; the old action's text still finds the old one alone. -/
theorem old_action_rows :
    let there := "moved lease from store to graph"
    let back := "moved lease from graph to store"
    let old := stored 1 .resource there
    let g := [old, stored 3 .action back]
    writes 2 [old] [item .action there, item .action back] = ([.matched 1, .unmatched], g) ∧
      ofRow old = old ∧ LoadOk ord1 g ∧ IndexOk (g.map (toRow ord1)) ∧
      ref1 g back = .ambiguous [1, 3] ∧ ref1 g there = .concept 1 := by
  decide +kernel

/-- **`LoadOk` alone does not give the unique index.** Two rows with one action key, whose
contents are the two directions, pass `LoadOk`: it reads each word order from the content,
finds two, and takes them for two statements. The index reads the key and refuses the second row.
What is wrong is the second row's key, whose order half is not its content's, which is why the load
check also asks `ActionRowsOk` and refuses these rows. The
writes of one build make no such row (`toRow_actionRowsOk`); a row whose key was written under
another order rule is one, and the session then does not load, which is why the re-key after #374
writes action keys again. `index_of_load` also
asks that no word of an order sequence is empty or holds a separator, which is true of `orderF` when
no stem holds one (`NoSepA`). -/
theorem uniq_alone_misses_index :
    let key := actionKey (keyF stop0 stem1 "moved lease from store to graph".toList)
      (ord1 "moved lease from store to graph")
    let row := fun i s => ({ kind := .resource, key := key, content := s, id := i } :
      Concept Nat Text String)
    let rows := [row 1 "moved lease from store to graph", row 2 "moved lease from graph to store"]
    LoadOk ord1 (rows.map ofRow) ∧ ¬ IndexOk rows ∧
      (readKey key).map (·.2) ≠ some (joinSp (ord1 "moved lease from graph to store")) := by
  decide +kernel

open Lambo.Canonical (isWs)

/-! ## The outside marks (#374)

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

/-- The order sequence of a string, read through `outer`. -/
def ordO1 (s : String) : List Token := orderO tests1 stop0 stem1 s.toList

/-- The key of a string, read through `outer`. -/
def keyO1 (s : String) : Text := keyO tests1 stop0 stem1 s.toList

/-- A text of a given type, under the key read through `outer`. -/
def itemO (k : Kind) (s : String) : Item Text String :=
  { kind := k, key := keyO1 s, content := s }

/-- Whether two strings have one key and one order sequence. -/
def one (a b : String) : Bool :=
  keyO1 a == keyO1 b && ordO1 a == ordO1 b

/-- The same under the rule before #374, which read the marks. -/
def oneBefore (a b : String) : Bool :=
  keyF stop0 stem1 a.toList == keyF stop0 stem1 b.toList && ord1 a == ord1 b

-- The issue: a sentence with and without its full stop was two concepts before #374 and is one.
example : oneBefore "renew the lease." "renew the lease" = false ∧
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
-- guard of #375 sees it; before #374 the keys differed and the guard was not asked.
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
-- so a text that was written before #374 would be refused. The key test leaves it as it is.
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

-- Not true: "what could be written before #374 can be written since". The ruling is named. Its
-- words in another order were refused without the full stop and stored with it; since #374 both
-- are refused.
example : (let g := [stored 1 .logic "the single writer lease"]
     let own := named1 "single-writer-lease"
     let before := fun s => lookup ord1 own ⟨g, []⟩ (item .logic s).key (item .logic s)
     let after := fun s => lookup ordO1 own ⟨g, []⟩ (itemO .logic s).key (itemO .logic s)
     before "The lease of the single writer" = .refused 1 ∧
       before "The lease of the single writer." = .unmatched ∧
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
    oneBefore ";;" ";" = false := by decide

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

-- The id check reads the trimmed name too: `deadbeef.` had a key before #374 and has none, where
-- the
-- check of the name as typed alone would give it the key of the id `deadbeef`.
example : Lambo.Canonical.nameKeyF (fun _ => true) (fun _ => false) stop0 stem1
      "deadbeef.".toList = some "deadbeef.".toList ∧
    nameKeyO tests1 (fun _ => true) (fun _ => false) stop0 stem1 "deadbeef.".toList = none ∧
    nameKeyO tests1 (fun _ => true) (fun _ => false) stop0 stem1 "\"deadbeef\"".toList = none ∧
    keyO1 "deadbeef." = "deadbeef".toList := by
  decide

/-! ## The re-key after #374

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
-- before #374 and one since, and step 4 sets the second aside.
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

/-- `name_key` with the concrete tables. -/
def nameKey1 (s : String) : Option Text :=
  nameKeyO tests1 (fun _ => true) (fun _ => false) stop0 stem1 s.toList

-- Blocked: `name_key` refuses the spelling now. `deadbeef.` was a name before #374 and trims to an
-- id. An
-- empty key is no such case: under the word test alone `the-A.` would get one, and with the key
-- test of `outer` its key stays `a.`, as before.
example : nameBlocked nameKey1 ([] : List (Concept Nat Text String))
      [⟨"deadbeef.".toList, 5, "deadbeef."⟩] ⟨"deadbeef.".toList, 5, "deadbeef."⟩ = true ∧
    keyF stop0 stem1 (outerWith (wordsKept stop0 stem1) "the-A.".toList) = [] ∧
    nameKey1 "the-A." = some "a.".toList := by decide

/-- An action with a final full stop, as a build before #374 stored it. -/
def actRow : Concept Nat Text String :=
  toRow ord1 { kind := .action, key := keyF stop0 stem1 "renew the lease.".toList,
               content := "renew the lease.", id := 1 }

-- Its order half is the sequence of that build, which is not the new one: left alone, as the
-- re-key before #374 left it, the row fails the new load. Step 3 writes both halves again.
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

/-! ## Demote (#386)

The loop `demote` was before #386, beside the rule the Rust follows now. The Logic
`the single writer lease` is stored as concept 1 and named `single-writer-lease`. -/

/-- `demote` before #386: each sentence was inserted in turn, with no plan and no transaction, and
the insert gate refused the first whose key a name holds (a fresh Observation is never the name's
target). What was inserted before it stayed. -/
def demoteOld {ι κ τ : Type} (named : κ → Option (Name ι)) :
    List (Concept ι κ τ) → List (Item κ τ × ι) → List (Concept ι κ τ) × Option (List ι)
  | g, [] => (g, some [])
  | g, p :: rest =>
    match named p.1.key with
    | some _ => (g, none)
    | none =>
      let r := demoteOld named (g ++ [{ toItem := p.1, id := p.2 }]) rest
      (r.1, r.2.map (p.2 :: ·))

/-- **An unnamed chunk is stored as before #386.** When no sentence's key is held by a name the
call does what the loop did: the same Observations in the same order, duplicates included, and
the same ids. -/
theorem demote_unnamed {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι)) :
    ∀ (ss : List (Item κ τ × ι)) (g : List (Concept ι κ τ)),
      (∀ p ∈ ss, named p.1.key = none) → demote ord named g ss = demoteOld named g ss := by
  intro ss
  induction ss with
  | nil => intro g _; simp [demote, demotePlan, demoteOld]
  | cons p rest ih =>
    intro g h
    have hr : ∀ q ∈ rest, named q.1.key = none := fun q hq => h q (List.mem_cons_of_mem _ hq)
    have := ih (g ++ [{ toItem := p.1, id := p.2 }]) hr
    rw [demote_unnamed_stored ord named _ rest hr] at this
    rw [demote_unnamed_stored ord named g (p :: rest) h]
    simp [demoteOld, h p (List.mem_cons_self ..), ← this]

/-- The graph of the cases. -/
def ruling : List (Concept Nat Text String) := [stored 1 .logic "the single writer lease"]

/-- Its durable name. -/
def rulingName : Text → Option (Name Nat) := named1 "single-writer-lease"

/-- A chunk under the keys before #374, which keep a final full stop: its sentences as
Observations, with fresh ids from 10. -/
def chunk (ss : List String) : List (Item Text String × Nat) :=
  (ss.map (item .observation)).zip (List.range' 10 ss.length)

/-- The same chunk under the keys of #374, which the Rust uses. -/
def chunkO (ss : List String) : List (Item Text String × Nat) :=
  (ss.map (itemO .observation)).zip (List.range' 10 ss.length)

-- Before #386: the second line is held by the name, the call failed, and the first line stayed
-- stored.
example : demoteOld rulingName ruling
      (chunk ["First fact.", "The lease of the single writer", "Last fact."]) =
    (ruling ++ [stored 10 .observation "First fact."], none) := by decide

-- Now the same chunk is refused and nothing is stored.
example : demote ord1 rulingName ruling
      (chunk ["First fact.", "The lease of the single writer", "Last fact."]) = (ruling, none) := by
  decide

-- A line that states the ruling in its own order is the ruling: the others are stored, and the
-- ruling's id is returned in the line's place. So not every returned id is new.
example : demote ord1 rulingName ruling
      (chunk ["First fact.", "The single writer lease", "Last fact."]) =
    (ruling ++ [stored 10 .observation "First fact.", stored 12 .observation "Last fact."],
      some [10, 1, 12]) := by decide

-- The ruling stated twice: its id is returned twice. So the returned ids are not distinct.
example : (demote ord1 rulingName ruling
    (chunk ["The single writer lease", "the single-writer lease"])).2 = some [1, 1] := by decide

-- Not only another word order is refused. A name need not be spelled in its target's words: when
-- the target says something else, a line in the name's own words is not the target.
example : demote ord1 rulingName [stored 1 .logic "each session has one writer at a time"]
      (chunk ["First fact.", "Single writer lease", "Last fact."]) =
    ([stored 1 .logic "each session has one writer at a time"], none) := by decide

-- And when the target is gone, every line that holds the name's key is refused: the name stays
-- reserved.
example : demote ord1 rulingName [] (chunk ["First fact.", "The single writer lease"]) =
    ([], none) := by decide

-- Under the keys before #374 a sentence with its full stop did not reach the name: it was
-- stored, in either order.
example : demote ord1 rulingName ruling (chunk ["The single writer lease."]) =
      (ruling ++ [stored 10 .observation "The single writer lease."], some [10]) ∧
    (demote ord1 rulingName ruling (chunk ["The lease of the single writer."])).2 = some [10] := by
  decide

-- Since #374 it does: in the ruling's order it is the ruling, in another order the call is
-- refused, and the loop before #386 would have kept the first sentence. So the refusal is not a
-- matter of headings and unfinished last lines.
example : demote ordO1 rulingName ruling (chunkO ["The single writer lease."]) =
      (ruling, some [1]) ∧
    demote ordO1 rulingName ruling
      (chunkO ["First fact.", "The lease of the single writer.", "Last fact."]) = (ruling, none) ∧
    (demoteOld rulingName ruling
      (chunkO ["First fact.", "The lease of the single writer.", "Last fact."])).1.length = 2 := by
  decide

end Lambo.Statement

/-
# Statement identity: worked cases and findings (#375, #403)

Concrete cases, checked by `decide`, of the rule in `Statement/Spec.lean`, which the Rust
implements, and of the rule planned to follow it, in `Statement/Planned.lean` (#385, #402).
**Every theorem in this file is a finding about one of the two**: the issue's pairs under the first,
what the order rule still merges or newly splits, what follows from `same` not being an equivalence
relation across kinds, where a match can still move, and what the planned rule changes and costs. A
docs page may not cite this file.

The stopwords are the real `STOPWORDS` (`Canonical.stop0`). The stemmer is `Canonical.stem0`
with a few more Snowball English stems, written by hand; the cases depend only on which words
share a stem, never on the stem's spelling, and `src/graph/canonical/statement_tests.rs` asserts
`ordered_stems` on the texts of #375's cases. No Rust test covers the texts the planned cases add.

## Results

* `issue375_pairs`: the issue's four pairs share a key and are not the same Logic concept,
  `migrate A to B` / `migrate B to A` included, which the plain stopword-free sequence merges
  (`plain_order_merges_migrate`).
* `restatements_match`: the same statement in another case, spacing, article or word ending is
  the same concept, `the lease` / `lease`, a first-word `A` and `holds a lease` /
  `holds the lease` included.
* `labels_ignore_order`: two labels match on the key, in any order, as before #375.
* `order_rule_merges`: what the order rule still merges, under the planned rule too.
* `order_rule_splits`: what it newly splits, where the key alone merged, and what that does to a
  reference and to a repeated Observation.
* `label_text_merges_reversed`: reversed sentences that both arrive as labels still merge, two
  `record_action` action texts among them, and a content reference reaches a reversed sentence
  stored as a label.
* `named_reorder_refused`: a sentence that reaches a durable name in a word order that is
  neither the name's nor its target's is refused, where before #375 it was folded into the target; the
  name's own words, the target's own words and a label in any order are still the target.
* `named_refusal_costs`: what the refusal costs. A harmless reordering of a name's words, a
  restatement that differs in a capital `A`, and a stored statement's own text when a legacy
  synonym row keys it apart from a name are refused too.
* `name_in_reverse_order_folds`: the gap that stays. A name spelled in the reverse order of its
  own statement, or a synonym row that spells the reverse and leads to the statement, still folds
  the reversed sentence; and a row is read by its key alone, so it can excuse a text whose row
  spells the reverse of the name's target.
* `named_observation_repeats`: the reverse of a named Observation is refused by the name under
  both strategies and as a repeat under `Canonical`; the name's own words are a repeat under
  `Canonical` and are folded under hybrid.
* `synonym_joins_labels_only`, `synonym_order_breaks_uniq`: a synonym does not join two
  sentences, nor a label and a sentence, and why the order sequence must not read the synonym
  table; `synonym_onto_name`: why the name registry must be asked with the synonym's key too, and
  that the row is what accepts such a text; `second_row_spelling`: why a row excuses a text even
  when its synonym-free key already reached the name, and why it does so whatever else holds the
  row's key; `second_spelling_without_row`: a name keeps only the first spelling's order, so a
  second spelling declared for it later is refused as a sentence.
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
  text that has a legacy synonym row takes the text over.
* `text_twice_in_call`: one text under two types in a call is two concepts or a refusal, by the
  order of the two, when `lookup` is applied text by text; the Rust refuses both orders.
* `rekey_plan_cases`: rows may trade keys, and two statements in different orders may take one
  new key.
* `order_rule_change_breaks_uniq`: `Uniq` depends on the order function, so a tokenizer change
  can break it without any key changing, and no re-key round notices.

Under the planned rule, which the Rust does not follow yet (`Planned.lean`):
* `issue385_planned`, `old_action_rows`: the two reversed actions are two concepts with two stored
  keys; an action stored before the change is still matched in its own order, and its reverse is a
  new action.
* `issue402_planned`, `strict_name_costs`: a reversed statement is refused whatever the name's or a
  synonym row's words; so are a name's own words typed as a statement.
* `load_check_misses_index`: rows that pass the load check and break the unique index, when an
  action's stored key does not carry its content's word order.

Boundary: each case is one concrete input; the general statements are in the specification, or, for the
planned rule, in `Planned.lean`.
-/

import LamboProofs.Statement.Planned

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

/-- The issue's own proposal, the stems `normalize_tokens` gives in order, does not separate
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
number and its negative, because `-` separates words. Each pair is one Logic concept, and stays one
under the planned rule, which compares the same order sequence. -/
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
def noName : Text → Option (Name Nat (List Token)) := fun _ => none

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
def look1 (named : Text → Option (Name Nat (List Token))) (g : List (Concept Nat Text String))
    (a : Item Text String) : Answer Nat :=
  lookup ord1 named none ⟨g, []⟩ a.key a

/-- **Reversed sentences that both arrive as labels still merge.** The commonest case is the
action text of `record_action`, always a sentence and always stored as a Resource: a second action
that differs only in direction is folded into the first, its edges are written on the opposite
action, and the call reports success, as before #375. `produces` and `modifies` texts are Resources too,
`depends_on` text and an undeclared `parent_of` end are Entities, so two reversed sentences given
only there are also one concept. And a content reference to the reverse of a sentence stored as a
label resolves to it, as it does not when the sentence is a Logic. -/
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
def namedAt (i : Nat) (name : String) (k : Text) : Option (Name Nat (List Token)) :=
  if k = keyF stop0 stem1 name.toList then some ⟨i, ord1 name⟩ else none

/-- A registry with one durable name, bound to concept 1. -/
def named1 : String → Text → Option (Name Nat (List Token)) := namedAt 1

/-- What the write path makes of a text that has the synonym row `s` for `target`, with no
retired alias under the row: the text's key is the one the row's target gives. -/
def lookRow (named : Text → Option (Name Nat (List Token))) (g : List (Concept Nat Text String))
    (k : Kind) (s target : String) : Answer Nat :=
  lookup ord1 named (some ⟨target.toList, []⟩) ⟨g, []⟩ (keyF stop0 stem1 s.toList)
    { kind := k, key := keyF stop0 stem1 target.toList, content := s }

/-- **A durable name refuses a sentence in another word order.** With the Logic
`the store depends on the embedder` stored, its reverse is a new concept. Once that Logic is named
`store-depends-embedder`, the reverse reaches the name by its key and is refused, where before #375 it was
folded into the named Logic and the call reports success; declared as an Observation it is refused
the same way. The same holds when the name's target says something else (`embedder ruling`).
What the name still accepts: its own words, a restatement of the target in the target's order,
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
        (item .logic "the store depends on the embedder") = .matched 1 ∧
      look1 own g (item .logic "Store depending on embedders") = .matched 1 ∧
      look1 own g (item .entity "the embedder depends on the store") = .matched 1 := by
  decide

/-- The synonym `register_user` for `create_user`. -/
def syn1 (t : Text) : Option Text :=
  if t = "register_user".toList then some "create_user".toList else none

/-- A text of a given type, keyed through `syn1`. -/
def itemSyn (k : Kind) (s : String) : Item Text String :=
  { kind := k, key := canonicalKeyF stop0 stem1 syn1 s.toList, content := s }

/-- **What the refusal costs.** It also refuses sentences that are not reversals and were matched
before #375; nothing is written for any of them.
* A harmless reordering of a name's words: with `writer-lease` naming a ruling in other words, the
  Logic `lease of the writer` is refused.
* A restatement that differs only in a capital `A` after the first word (`order_rule_splits`),
  when the name's order differs too: with `STORE HOLDS A LEASE` named `lease-store-holds`, the
  Logic `store holds a lease` is refused. It is the target when the name is the statement's words
  in order (`store-holds-lease`).
* A stored statement's own text. The Logic `register_user` was written under the legacy synonym
  row `register_user` for `create_user`, so its key is `create_user`'s, and the name
  `user-register` is bound to another ruling. The text `register_user` reaches the name by its
  synonym-free key in another order, and its row leads to the stored Logic, not to the name's
  target: refused, where with no name it is that Logic and before #375 it was folded into the name's
  target. -/
theorem named_refusal_costs :
    look1 (named1 "writer-lease") [stored 1 .logic "one holder at a time"]
        (item .logic "lease of the writer") = .refused 1 ∧
      look1 (named1 "lease-store-holds") [stored 1 .logic "STORE HOLDS A LEASE"]
        (item .logic "store holds a lease") = .refused 1 ∧
      look1 (named1 "store-holds-lease") [stored 1 .logic "STORE HOLDS A LEASE"]
        (item .logic "store holds a lease") = .matched 1 ∧
      (let g := [stored 1 .logic "signup ruling",
          { toItem := itemSyn .logic "register_user", id := 2 }]
       lookRow noName g .logic "register_user" "create_user" = .matched 2 ∧
         lookRow (named1 "user-register") g .logic "register_user" "create_user"
           = .refused 1) := by
  decide

/-- **The gap the acceptance rules leave.** A name spelled in the reverse order of its own
statement still folds the reversed sentence, because the name's own words are accepted:
`embedder-depends-store` on `the store depends on the embedder`. So does a synonym row whose text
is the reversed sentence and which leads to the statement (rule 3 never reads the row's words).
Nor does it read the words of the row's target, only its key: with `X replaces Y` naming
`the embedder depends on the store` and the row `Y replaces X` for the opposite statement, the
Logic `Y replaces X` is folded into the name's target, whether or not the opposite statement is
stored; before #375 it was too. A row's target text cannot be compared instead, because it may be a
sorted canonical key. The pairs in `order_rule_merges` fold as well, with or without a name. -/
theorem name_in_reverse_order_folds :
    let g := [stored 1 .logic "the store depends on the embedder"]
    let rev := item .logic "the embedder depends on the store"
    look1 (named1 "embedder-depends-store") g rev = .matched 1 ∧
      lookRow (named1 "store-depends-embedder") g .logic "the embedder depends on the store"
        "the store depends on the embedder" = .matched 1 ∧
      lookRow (namedAt 2 "X replaces Y") [stored 2 .logic "the embedder depends on the store"]
        .logic "Y replaces X" "the store depends on the embedder" = .matched 2 ∧
      lookRow (namedAt 2 "X replaces Y") (g ++ [stored 2 .logic "the embedder depends on the store"])
        .logic "Y replaces X" "the store depends on the embedder" = .matched 2 := by
  decide

/-- **A named Observation does not take a reordered Observation**, unless a rule of the name
accepts that order and hybrid runs (`name_in_reverse_order_folds`). The Observation
`retry before failover` is named `retry-before-failover`. Its reverse, declared as an Observation,
is refused by the name under both strategies, where hybrid folded it before #375, and the `Canonical`
pre-pass also refuses it as a repeat, as before #375; with no name it is neither. The name's own words,
when the target says something else, are accepted by the name: `Canonical` refuses them as a
repeat, which is why the repeat check keeps its test on the target's key, and hybrid, which does
not run that check, still folds them. -/
theorem named_observation_repeats :
    let g := [stored 1 .observation "retry before failover"]
    let rev := item .observation "failover before retry"
    let words := item .observation "embedder ruling"
    look1 (named1 "retry-before-failover") g rev = .refused 1 ∧
      repeatsObservation ord1 (named1 "retry-before-failover") g rev.key rev = true ∧
      repeatsObservation ord1 noName g rev.key rev = false ∧
      look1 noName g rev = .unmatched ∧
      repeatsObservation ord1 (named1 "embedder-ruling") g words.key words = true ∧
      look1 (named1 "embedder-ruling") g words = .matched 1 := by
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
with the synonym's key as well, the text reaches the name. Its words are neither the name's nor
the target's, so what accepts it is its row: the names entry under the row's key is the target
(rule 3), and the text is the named Logic, as it was before #375, also when the name's target says
something else and does not hold the row's key. Were the row not counted, the text would be
refused. -/
theorem synonym_onto_name :
    let g := [stored 1 .logic "create_user"]
    let a := itemSyn .logic "register_user"
    named1 "create-user" (item .logic "register_user").key = none ∧
      matchText ord1 [] g a = .unmatched ∧
      (named1 "create-user" a.key).map (·.target) = some 1 ∧
      lookRow (named1 "create-user") g .logic "register_user" "create_user" = .matched 1 ∧
      lookRow (named1 "create-user") [stored 1 .logic "signup ruling"] .logic "register_user"
        "create_user" = .matched 1 ∧
      accepts ord1 g (fun _ => false) a ⟨1, ord1 "create-user"⟩ = false := by
  decide

/-- **A row excuses a text even when its synonym-free key already reached the name, whatever else
holds the row's key.** Two legacy rows, `lease rule` and `RULE LEASE`, lead to the Logic
`the store depends on the embedder`; the import keeps one spelling as the name and removes neither
row. The Logic `RULE LEASE` reaches the name `lease rule` by its own key, in another order than
the name and the target, and is the target because its row leads there, as it was before #375. It still
is once the reversed statement, which the rule lets be stored, or an Observation holds the row's
key as well: the row then has two candidates, which the import would refuse as ambiguous, and
requiring the target to be the only one would refuse the text because of an unrelated write. A
row whose target text is a stored key counts by that key too. A text in that order whose row leads
to another concept, or to one that is gone, is refused. The row's own target text is never
compared: it may be a sorted canonical key or name a concept that is gone. -/
theorem second_row_spelling :
    let target := "the store depends on the embedder"
    let g := [stored 1 .logic target]
    let rev := stored 2 .logic "the embedder depends on the store"
    let obs := stored 2 .observation target
    let look := lookRow (named1 "lease rule")
    look g .logic "RULE LEASE" target = .matched 1 ∧
      (matchText ord1 [] g rev.toItem = .unmatched ∧
        look (g ++ [rev]) .logic "RULE LEASE" target = .matched 1) ∧
      look (g ++ [obs]) .logic "RULE LEASE" target = .matched 1 ∧
      rowCands (g ++ [rev]) ⟨target.toList, []⟩ (item .logic target) = [1, 2] ∧
      look [{ stored 1 .logic target with key := "stored key".toList }] .logic "RULE LEASE"
        "stored key" = .matched 1 ∧
      look (g ++ [stored 2 .logic "signup ruling"]) .logic "RULE LEASE" "signup ruling"
        = .refused 1 ∧
      look g .logic "RULE LEASE" "lost target" = .refused 1 := by
  decide

/-- **A name keeps only its first spelling's word order.** The target is named `lease rule`;
declaring `RULE LEASE` for it afterwards (`Memory::declare_name`, `Memory::declare_synonym`,
`names assign`) succeeds and changes nothing, because the key is taken by the same target, and it
leaves no synonym row. A Logic written in the second spelling is therefore refused, where before #375
it was the target; the first spelling, and the second as a label, still reach it. -/
theorem second_spelling_without_row :
    let g := [stored 1 .logic "the store depends on the embedder"]
    look1 (named1 "lease rule") g (item .logic "RULE LEASE") = .refused 1 ∧
      look1 (named1 "lease rule") g (item .logic "lease rule") = .matched 1 ∧
      look1 (named1 "lease rule") g (item .entity "RULE LEASE") = .matched 1 := by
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
  lookup id (fun _ => (none : Option (Name Nat (List Nat)))) none ⟨g, call⟩ probeAB.key probeAB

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
that keep their key as well (the hypothesis of `rekey_plan_uniq`). -/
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
    let rest := writes (i + 1) (matchOrCreate ord1 noName none ⟨g, []⟩ a.key a i).1.g as
    (look1 noName g a :: rest.1, rest.2)

/-- Texts written in one call to a graph, the new concepts numbered from `i`: the answer to each
text, and the graph at the end. -/
def oneCall (i : Nat) (g : List (Concept Nat Text String)) (as : List (Item Text String)) :
    List (Answer Nat) × List (Concept Nat Text String) :=
  let rec go : Nat → St Nat Text String → List (Item Text String) →
      List (Answer Nat) × List (Concept Nat Text String)
    | _, s, [] => ([], s.g)
    | i, s, a :: as =>
      let rest := go (i + 1) (matchOrCreate ord1 noName none s a.key a i).1 as
      (lookup ord1 noName none s a.key a :: rest.1, rest.2)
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

/-- **A name can still move a text that has a legacy synonym row**, the second case
`match_stays` leaves out. The row gives the Entity text `register_user` the key of
`create_user`, and the text is that Entity. Naming another ruling `register-user` is allowed,
because no concept holds that key, and the name is asked first, with the text's own words: the text
is then the ruling. -/
theorem name_beside_row_moves_label :
    let g := [stored 1 .entity "create_user", stored 2 .logic "signup ruling"]
    let named := namedAt 2 "register-user"
    lookRow noName g .entity "register_user" "create_user" = .matched 1 ∧
      (∀ c ∈ g, named c.key = none) ∧
      lookRow named g .entity "register_user" "create_user" = .matched 2 := by
  decide

/-! ## Planned: two issues under the planned rule (#385, #402)

The Rust does not do this yet; what it does today is above. -/

/-- The planned answer for a text that has no synonym row, in a call of its own. -/
def judge1 (named : Text → Option (Name Nat (List Token))) (g : List (Concept Nat Text String))
    (a : Item Text String) : Answer Nat :=
  judge ord1 named ⟨g, []⟩ a.key a

/-- The planned answer for a text whose synonym row gives it `target`'s key. -/
def judgeRow (named : Text → Option (Name Nat (List Token))) (g : List (Concept Nat Text String))
    (k : Kind) (s target : String) : Answer Nat :=
  judge ord1 named ⟨g, []⟩ (keyF stop0 stem1 s.toList)
    { kind := k, key := keyF stop0 stem1 target.toList, content := s }

/-- `IndexOk` over concrete rows is decidable. -/
instance {ι τ : Type} [DecidableEq ι] [DecidableEq τ] (rows : List (Concept ι Text τ)) :
    Decidable (IndexOk rows) := by
  unfold IndexOk
  infer_instance

/-- **#385 under the planned rule.** No name is involved, so `writes` answers as the planned rule
does (`planned_only_refuses`); what is planned is the kind `action`. The issue's two action texts
are two concepts, so the edges each call writes start at its own action; the first text repeated,
in other case and with other stopwords, is the first action. Their rows have different stored keys, pass the load check and
satisfy the unique index. An action text that spells a ruling's durable name in another order than
the ruling's own words is refused, where today it becomes the ruling. -/
theorem issue385_planned :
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
      judge1 (named1 "embedder-depends-store") [stored 1 .logic "the store depends on the embedder"]
        (item .action "the embedder depends on the store") = .refused 1 := by
  decide +kernel

/-- **Actions stored before the change keep their plain key**, and count as labels. Repeating one in
its own order is still that action. Its reverse is a new action, and the two pass the load check
and the unique index together. Citing the new action by its text then finds both and is refused,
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

/-- **#402 under the planned rule.** With the Logic `the store depends on the embedder` named
`embedder-depends-store`, the reversed statement is refused, as a Constraint and an Observation too,
where today it is folded into that Logic (`name_in_reverse_order_folds`). So is it when a synonym
row that spells the reverse leads to the Logic, and when the name's target says the opposite of
what the text's row leads to, whether or not that opposite statement is stored. The target's own
words are still the target, a label still reaches it in any order, and a name on other words
changes nothing. -/
theorem issue402_planned :
    let g := [stored 1 .logic "the store depends on the embedder"]
    let own := named1 "embedder-depends-store"
    let rev := "the embedder depends on the store"
    judge1 own g (item .logic rev) = .refused 1 ∧
      judge1 own g (item .constraint rev) = .refused 1 ∧
      judge1 own g (item .observation rev) = .refused 1 ∧
      judgeRow (named1 "store-depends-embedder") g .logic rev "the store depends on the embedder"
        = .refused 1 ∧
      judgeRow (namedAt 2 "X replaces Y") [stored 2 .logic rev] .logic "Y replaces X"
        "the store depends on the embedder" = .refused 2 ∧
      judgeRow (namedAt 2 "X replaces Y") (g ++ [stored 2 .logic rev]) .logic "Y replaces X"
        "the store depends on the embedder" = .refused 2 ∧
      judge1 own g (item .logic "Store depending on embedders") = .matched 1 ∧
      judge1 own g (item .entity rev) = .matched 1 ∧
      judge1 (named1 "retry-policy") g (item .logic rev) = .unmatched := by
  decide

/-- **What the strict name rule costs.** Each of these texts is the ruling today and is refused
under the planned rule, with nothing written: the name's own words typed as a Logic, when the ruling
says it in other words; the text of a legacy synonym row (`synonym_onto_name`); and a second row's
spelling of the name (`second_row_spelling`). And the Logic text of `name_beside_row_moves_label`,
which a name declared beside its synonym row takes over today, is refused: a sentence can move that
way only between two concepts in its own word order (`sentence_own_order`). -/
theorem strict_name_costs :
    judge1 (named1 "embedder-ruling") [stored 1 .logic "the store depends on the embedder"]
        (item .logic "embedder ruling") = .refused 1 ∧
      judgeRow (named1 "create-user") [stored 1 .logic "create_user"] .logic "register_user"
        "create_user" = .refused 1 ∧
      judgeRow (named1 "lease rule") [stored 1 .logic "the store depends on the embedder"] .logic
        "RULE LEASE" "the store depends on the embedder" = .refused 1 ∧
      lookRow (namedAt 2 "register-user")
        [stored 1 .entity "create_user", stored 2 .logic "signup ruling"] .logic "register_user"
        "create_user" = .matched 2 ∧
      judgeRow (namedAt 2 "register-user")
        [stored 1 .entity "create_user", stored 2 .logic "signup ruling"] .logic "register_user"
        "create_user" = .refused 2 := by
  decide

/-- **The load check alone does not give the unique index.** Two rows with one action key, whose
contents are the two directions, pass the load check: it reads each word order from the content,
finds two, and takes them for two statements. The index reads the key and refuses the second row.
What is wrong is the second row's key, whose order half is not its content's (`ActionRowsOk`). The
writes of one build make no such row (`toRow_actionRowsOk`); a tokenizer change (#374) can leave one,
whose key was written under the old order. -/
theorem load_check_misses_index :
    let key := actionKey (keyF stop0 stem1 "moved lease from store to graph".toList)
      (ord1 "moved lease from store to graph")
    let row := fun i s => ({ kind := .resource, key := key, content := s, id := i } :
      Concept Nat Text String)
    let rows := [row 1 "moved lease from store to graph", row 2 "moved lease from graph to store"]
    LoadOk ord1 (rows.map ofRow) ∧ ¬ IndexOk rows ∧
      (readKey key).map (·.2) ≠ some (joinSp (ord1 "moved lease from graph to store")) := by
  decide +kernel

end Lambo.Statement

/-
# Statement identity: worked cases and findings (#375)

Concrete cases, checked by `decide`, of the rule in `Statement/Spec.lean`, which #375's Rust
implements. **Every theorem in this file is a finding about the rule**: the issue's pairs
under it, what the order rule still merges or newly splits, and what follows from `same` not
being an equivalence relation across kinds. A docs page may not cite this file.

The stopwords are the real `STOPWORDS` (`Canonical.stop0`). The stemmer is `Canonical.stem0`
with a few more Snowball English stems, written by hand; the cases depend only on which words
share a stem, never on the stem's spelling, and `src/graph/canonical/statement_tests.rs` asserts
`ordered_stems` on the cases' texts.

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
* `same_not_transitive`, `label_has_two_matches`, `label_fallback_not_stable`,
  `reference_ambiguous`: `same` is not transitive across kinds, so a label can match two stored
  concepts, its match can change when a statement is created, and a content reference can be
  ambiguous.
* `call_holds_created_only`: a call may match the Observations it created, not those it matched.
* `rekey_plan_cases`: rows may trade keys, and two statements in different orders may take one
  new key.
* `order_rule_change_breaks_uniq`: `Uniq` depends on the order function, so a tokenizer change
  can break it without any key changing, and no re-key round notices.

Boundary: each case is one concrete input; the general statements are in the specification.
-/

import LamboProofs.Statement.Proofs

namespace Lambo.Statement

open Lambo.Canonical (Text Token stop0 stem0 keyF tokensF canonicalKeyF)

/-! ## The order rule on concrete text -/

def stemTable1 : List (String × String) :=
  [("depends", "depend"), ("depending", "depend"), ("embedder", "embedd"),
   ("embedders", "embedd"), ("stores", "store"), ("replaces", "replac"),
   ("migrate", "migrat"), ("expires", "expir"), ("holds", "hold")]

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
first-word `A` that is a name, not an article; and `a` used as a name in lower case. Each pair is
one Logic concept. -/
theorem order_rule_merges :
    same1 (item .logic "switch on to off") (item .logic "switch off to on") = true ∧
      same1 (item .logic "retry and fail") (item .logic "retry or fail") = true ∧
      same1 (item .logic "copy X to Y") (item .logic "copy X for Y") = true ∧
      same1 (item .logic "A replaces B") (item .logic "replaces B") = true ∧
      same1 (item .logic "migrate a to b") (item .logic "migrate b to a") = true := by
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
the registry has no answer, and `find` has none either; the concept then created would carry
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
      find ord1 [] g a = none ∧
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
      (find ord1 [] g rev.toItem = none ∧ look (g ++ [rev]) .logic "RULE LEASE" target = .matched 1) ∧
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

/-- **A label can match two stored concepts.** A graph holding the Entity `schema user` and the
Logic `user schema` passes the load check, yet the Entity text `user schema` is the same concept
as both; `find` takes the one in its own order. So `Uniq` does not make a label's match unique,
and the Rust must not pick by lowest id. -/
theorem label_has_two_matches :
    LoadOk id [labelBA, stmtAB] ∧
      same id probeAB labelBA.toItem = true ∧ same id probeAB stmtAB.toItem = true ∧
      find id [] [labelBA, stmtAB] probeAB = some stmtAB ∧
      find id [] [stmtAB, labelBA] probeAB = some stmtAB := by
  decide

/-- **A label's match by key alone is not stable.** With only the Entity `schema user` stored,
the Entity text `user schema` matches it; once the Logic `user schema` exists, the same text
matches that instead. A hybrid plan's match must therefore be decided again at the commit,
against the graph as the call has written it. -/
theorem label_fallback_not_stable :
    find id [] [labelBA] probeAB = some labelBA ∧
      find id [] [labelBA, stmtAB] probeAB = some stmtAB := by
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
reached the Observation through its durable name counted it as its own, the invariant would fail
over the call and the match would follow the order in which the concepts are visited. -/
theorem call_holds_created_only :
    LoadOk id [stmtAB, obsAB] ∧
      find id [] [obsAB, stmtAB] probeAB = some stmtAB ∧
      ¬ Uniq id [3] [stmtAB, obsAB] ∧
      find id [3] [stmtAB, obsAB] probeAB = some stmtAB ∧
      find id [3] [obsAB, stmtAB] probeAB = some obsAB := by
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

end Lambo.Statement

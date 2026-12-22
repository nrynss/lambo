/-
# Statement identity: worked cases and findings (#375)

Concrete cases, checked by `decide`, of the rule in `Statement/Spec.lean`, which #375's Rust
will implement. **Every theorem in this file is a finding about the rule**: the issue's pairs
under it, what the order rule still merges or newly splits, and what follows from `same` not
being an equivalence relation across kinds. A docs page may not cite this file.

The stopwords are the real `STOPWORDS` (`Canonical.stop0`). The stemmer is `Canonical.stem0`
with a few more Snowball English stems, written by hand and not yet run against the Rust; the
cases depend only on which words share a stem, never on the stem's spelling.

## Results

* `issue375_pairs`: the issue's four pairs share a key and are not the same Logic concept,
  `migrate A to B` / `migrate B to A` included, which the plain stopword-free sequence merges
  (`plain_order_merges_migrate`).
* `restatements_match`: the same statement in another case, spacing, article or word ending is
  the same concept, `the lease` / `lease`, a first-word `A` and `holds a lease` /
  `holds the lease` included.
* `labels_ignore_order`: two labels match on the key, in any order, as today.
* `order_rule_merges`: what the order rule still merges.
* `order_rule_splits`: what it newly splits, where today's key merges, and what that does to a
  reference and to a repeated Observation.
* `label_text_merges_reversed`: reversed sentences that both arrive as labels still merge, two
  `record_action` action texts among them, and a content reference reaches a reversed sentence
  stored as a label.
* `name_folds_reversed`: a statement whose key is a durable name's is still folded into the name's
  target, in any order; `named_observation_repeats`: a declared Observation is refused instead.
* `synonym_joins_labels_only`, `synonym_order_breaks_uniq`: a synonym no longer joins two
  sentences, nor a label and a sentence, and why the order sequence must not read the synonym
  table; `synonym_onto_name`: why the name registry must be asked with the synonym's key too.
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

/-- **The issue's pairs.** Each pair shares a canonical key, so today the second is folded into
the first; under the rule neither is the same Logic concept as its reverse. -/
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

/-- Two labels match on the key in any order, as today; a label and a sentence in different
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
is one concept today; under the rule it is two Logic concepts, so nothing is lost. But a content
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
    repeatsObservation ord1 (fun _ => none) [stored 1 .observation "It fails. A retry follows"]
      (item .observation "It fails. The retry follows").key
      (item .observation "It fails. The retry follows") = false := by
  decide

/-- What the write path makes of a text that has no synonym, so both its keys are one. -/
def look1 (named : Text → Option Nat) (g : List (Concept Nat Text String))
    (a : Item Text String) : Option Nat :=
  lookup ord1 named ⟨g, []⟩ a.key a

/-- **Reversed sentences that both arrive as labels still merge.** The commonest case is the
action text of `record_action`, always a sentence and always stored as a Resource: a second action
that differs only in direction is folded into the first, its edges are written on the opposite
action, and the call reports success, as today. `produces` and `modifies` texts are Resources too,
`depends_on` text and an undeclared `parent_of` end are Entities, so two reversed sentences given
only there are also one concept. And a content reference to the reverse of a sentence stored as a
label resolves to it, as it does not when the sentence is a Logic. -/
theorem label_text_merges_reversed :
    look1 (fun _ => none) [stored 1 .resource "moved lease from store to graph"]
        (item .resource "moved lease from graph to store") = some 1 ∧
      same1 (item .entity "the store depends on the embedder")
        (item .entity "the embedder depends on the store") = true ∧
      ref1 [stored 1 .entity "the embedder depends on the store"]
        "the store depends on the embedder" = .concept 1 ∧
      ref1 [stored 1 .logic "the embedder depends on the store"]
        "the store depends on the embedder" = .missing := by
  decide

/-- A registry with one durable name, bound to concept 1. -/
def named1 (name : String) (k : Text) : Option Nat :=
  if k = keyF stop0 stem1 name.toList then some 1 else none

/-- **A durable name still folds a reversed statement: a counterexample to keeping names
key-only.** With the Logic `the store depends on the embedder` stored, its reverse is a new
concept; once that Logic is named `store-depends-embedder`, the reverse is the named Logic again,
which is #375's loss: the fact is dropped and the call reports success. The same holds when the
name's target says something else (`embedder ruling`). In the Rust the reverse cannot be stored at
all then (`insert_concept` refuses a key a name holds for another concept), a reversed content
reference reaches the target through the name leg, and deriving the reverse `against` the named
Logic is refused as a self reference. -/
theorem name_folds_reversed :
    look1 (fun _ => none) [stored 1 .logic "the store depends on the embedder"]
        (item .logic "the embedder depends on the store") = none ∧
      look1 (named1 "store-depends-embedder")
        [stored 1 .logic "the store depends on the embedder"]
        (item .logic "the embedder depends on the store") = some 1 ∧
      look1 (named1 "store-depends-embedder") [stored 1 .logic "embedder ruling"]
        (item .logic "the embedder depends on the store") = some 1 := by
  decide

/-- **A named Observation is still refused as a repeat, in any order.** The Observation
`retry before failover` is named `retry-before-failover`; its reverse, declared as an Observation,
is not the same concept, but the name would fold it into the stored one, so the repeat check
refuses it, as today. A check by key and order alone lets it through, and the call then reports
success with the text lost. The same holds for the name's own words when the target says something
else. Only the `Canonical` strategy runs the check: hybrid folds both, today and under the rule. -/
theorem named_observation_repeats :
    let g := [stored 1 .observation "retry before failover"]
    let rev := item .observation "failover before retry"
    let words := item .observation "embedder ruling"
    repeatsObservation ord1 (named1 "retry-before-failover") g rev.key rev = true ∧
      repeatsObservation ord1 (fun _ => none) g rev.key rev = false ∧
      look1 (named1 "retry-before-failover") g rev = some 1 ∧
      repeatsObservation ord1 (named1 "embedder-ruling") g words.key words = true ∧
      look1 (named1 "embedder-ruling") g words = some 1 := by
  decide

/-! ## Synonyms -/

/-- The synonym `register_user` for `create_user`. -/
def syn1 (t : Text) : Option Text :=
  if t = "register_user".toList then some "create_user".toList else none

/-- A text of a given type, keyed through `syn1`. -/
def itemSyn (k : Kind) (s : String) : Item Text String :=
  { kind := k, key := canonicalKeyF stop0 stem1 syn1 s.toList, content := s }

/-- **A synonym still joins two labels, and no longer joins two sentences or a label and a
sentence.** It gives both texts one key, as today, and leaves their order sequences different. So
an action or `depends_on` text that is a synonym of a stored Logic no longer reaches it, nor a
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
`create-user`. Asked with the synonym-free key of `register_user`, as `Graph::name_target` asks
today, the registry has no answer, and `find` has none either; the concept then created would carry
the key the name holds, which `insert_concept` refuses with an error that stops a replay. Asked
with the synonym's key as well, the text is the named Logic, as it is today. -/
theorem synonym_onto_name :
    let g := [stored 1 .logic "create_user"]
    let a := itemSyn .logic "register_user"
    let raw := (item .logic "register_user").key
    named1 "create-user" raw = none ∧
      find ord1 [] g a = none ∧
      named1 "create-user" a.key = some 1 ∧
      lookup ord1 (named1 "create-user") ⟨g, []⟩ raw a = some 1 := by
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

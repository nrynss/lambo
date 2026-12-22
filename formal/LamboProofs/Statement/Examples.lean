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
  the same concept, `the lease` / `lease` and a first-word `A` included.
* `labels_ignore_order`: two labels match on the key, in any order, as today.
* `order_rule_merges`: what the order rule still merges.
* `order_rule_splits`: what it newly splits, where today's key merges.
* `same_not_transitive`, `label_has_two_matches`, `label_fallback_not_stable`,
  `reference_ambiguous`: `same` is not transitive across kinds, so a label can match two stored
  concepts, its match can change when a statement is created, and a content reference can be
  ambiguous.
* `entity_text_merges_reversed`: reversed sentences that both arrive as labels still merge.
* `order_rule_change_breaks_uniq`: `Uniq` depends on the order function, so a tokenizer change
  can break it without any key changing.

Boundary: each case is one concrete input; the general statements are in the specification.
-/

import LamboProofs.Statement.Proofs

namespace Lambo.Statement

open Lambo.Canonical (Text Token stop0 stem0 keyF tokensF)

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
later `a` as a word does. -/
theorem plain_order_merges_migrate :
    tokensF stop0 stem1 "migrate A to B".toList = tokensF stop0 stem1 "migrate B to A".toList ∧
      ord1 "migrate A to B" ≠ ord1 "migrate B to A" := by
  decide

/-- A restatement in the same order is the same concept: case, separators, stopwords other
than a later `a`, word endings, `the lease` / `lease`, and a first-word `A`. -/
theorem restatements_match :
    same1 (item .logic "the store depends on the embedder")
        (item .logic "Store depending on embedders") = true ∧
      same1 (item .constraint "the lease") (item .constraint "lease") = true ∧
      same1 (item .logic "A lease expires") (item .logic "the lease expires") = true ∧
      same1 (item .logic "A lease expires") (item .observation "lease-expires") = true ∧
      same1 (item .logic "store_depends on embedder") (item .entity "store depends embedder")
        = true := by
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
first-word `A` that is a name, not an article. Each pair is one Logic concept. -/
theorem order_rule_merges :
    same1 (item .logic "switch on to off") (item .logic "switch off to on") = true ∧
      same1 (item .logic "retry and fail") (item .logic "retry or fail") = true ∧
      same1 (item .logic "copy X to Y") (item .logic "copy X for Y") = true ∧
      same1 (item .logic "A replaces B") (item .logic "replaces B") = true := by
  decide

/-- **What the order rule newly splits.** An article `a` after the first word counts as a word,
so `store holds a lease` is neither `store holds the lease` nor `store holds lease`, though all
three share a key and are one concept today. No statement is lost; there are two concepts. -/
theorem order_rule_splits :
    (item .logic "store holds a lease").key = (item .logic "store holds the lease").key ∧
      same1 (item .logic "store holds a lease") (item .logic "store holds the lease") = false ∧
      same1 (item .logic "store holds a lease") (item .logic "store holds lease") = false ∧
      same1 (item .logic "store holds the lease") (item .logic "store holds lease") = true := by
  decide

/-- **Reversed sentences that both arrive as labels still merge.** `record_action` creates its
`depends_on` text as an Entity, and derive an undeclared `parent_of` end, so two reversed
sentences given only there are one concept, as today. -/
theorem entity_text_merges_reversed :
    same1 (item .entity "the store depends on the embedder")
      (item .entity "the embedder depends on the store") = true := by
  decide

/-! ## Across kinds

Small graphs over numbers: a key is a number, a content is its list of words, and the order
sequence is the content itself. -/

/-- `Uniq` over a concrete graph is decidable, for the cases below. -/
instance {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq τ] [DecidableEq ω]
    (ord : τ → ω) (call : List ι) (g : List (Concept ι κ τ)) : Decidable (Uniq ord call g) := by
  unfold Uniq
  infer_instance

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

/-- **`Uniq` depends on the order function.** Two Logic concepts with one key and different
order sequences pass the load check; under an order function that gives them the same sequence
they fail it, though no key changed. A tokenizer change (#374) is such a change. -/
theorem order_rule_change_breaks_uniq :
    LoadOk id [mk 1 .logic 7 [1, 2], mk 2 .logic 7 [2, 1]] ∧
      ¬ LoadOk (fun _ : List Nat => ()) [mk 1 .logic 7 [1, 2], mk 2 .logic 7 [2, 1]] := by
  decide

end Lambo.Statement

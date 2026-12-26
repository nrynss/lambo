/-
# Statement identity: when a canonical-key hit is the same concept (#374, #375, #385, #386, #402, #403)

The rule #375's Rust implements. Before #375 every key hit was a match: `canonicalize` returned
the key's holder without reading its content, so a Logic `the embedder depends on the store` was
folded into `the store depends on the embedder`. The canonical key itself (`Canonical.lean`) did
not change. Statements that an earlier build folded are not separated again: the second text is
no concept's content (a folded action's text is still in its interaction's record).

The rule. Entity and Resource are labels; Logic, Constraint and Observation are sentences, and so
is the `action` text of a `record_action` (#385), which is stored as a Resource whose key carries
its word order (`actionKey`). A new
text and a stored concept are the same concept (`same`) when their keys are equal and, if either
is a sentence, their order sequences are equal too. The order sequence (`orderF`) is the stems in
the order written, stopwords dropped, except that a word written exactly `A` counts unless it is
the text's first word. Two labels match on the key alone, as before #375. A text that is the same
concept as two stored concepts is refused, and nothing is written (#403); only a label can be,
between a label in another word order and a sentence in its own. A sentence that reaches a durable
name is the name's target only in the word order of the target's own content, and is refused
otherwise (#402).

Identity reads a text without its outside marks (#374). `outer` trims the whole text before the
key or the order sequence reads it: a final `.`, `,` or `;`, and one pair of quotes, backticks or
round brackets around everything, again and again; marks inside the text stay. One round
(`trimStep`) keeps its candidate only if the order sequence keeps its length (`wordsKept`), the key
is not empty (`keyKept`) and what is left is not a path (`pathLeft`). The key, the order sequence,
the name key and both halves of an action key are `Canonical.keyF` and `orderF` on the trimmed text
(`keyO`, `orderO`, `nameKeyO`), so every result below that takes the order sequence as a parameter
holds for `orderO`, and `orderF_eq_tokensF` and `actionKey_iff` are about the trimmed text.

`demote` (#386) stores the sentences of a chunk as Observations, all of them or none. It plans
every sentence first, reading only (`demotePlan`): a sentence whose key no durable name holds is a
new Observation; a sentence whose key a name holds is the name's target when the name accepts it
(`accepts`: it has the word order of the target's own content), and refuses the whole call
otherwise. The registry is asked with the key the Observation would be stored under, which follows
the sentence's synonym: the insert gate's own question. One id is returned per sentence, in order.

Rust: every place that decides identity by key or by a durable name.
* `outer` with `outer_rounds` and `outer_candidate`, `canonical_key` (`keyO`), and `name_key`
  (`nameKeyO`, `src/graph/graph/names.rs`);
* `ordered_stems` (`orderO`; `untrimmed_ordered_stems` is `orderF`), `TextKind` (`Kind`), `is_label`, `same_concept` (`same`) and
  `canonicalize` with its
  write-step form `canonicalize_in_call` and its name leg `name_leg` (`lookup`), in
  `src/graph/canonical.rs`; `Graph::match_concept` (`matchText`), its answer `ConceptMatch` and
  its two legs `match_exact` and `match_label` (`cands`), in `src/graph/graph/keys.rs`; the
  callers `canonicalize_keyed`, `legacy_non_resource`, which asks as if the graph held no
  Resource but the actions that are sentences (`is_path_hub`), and `infer_identity` with its rule
  `infer_from` (`src/graph/resource.rs`);
* the durable-name rule in the name leg: `Graph::name_for_text` (`nameOf`), `Graph::name_accepts`
  (`accepts`) (`src/graph/graph/names.rs`), and the typed refusals
  `ReferenceRefusalKind::NameOrder`, built by `Graph::name_order_refusal`, and
  `ReferenceRefusalKind::AmbiguousText` (`src/types/reference.rs`);
* `Graph::insert_concept`'s key gate (`same_concept_other_than`), the load check and what a
  hybrid plan treats as changed (`src/graph/graph.rs`, `graph/keys.rs`, `graph/invariants.rs`,
  `graph/txn.rs`). `Graph::concept_by_key` reads the key alone and is kept, crate-private, for
  repository-scoped Resource keys;
* derive: the one dry run `plan_ends` (`src/graph/derive/plan.rs`; one lookup is `plan_one`, whose
  legs `match_in_call` are `match_concept`'s over the graph and the concepts planned so far, and
  `infer_in_call` gives a `parent_of` end its identity under a repository scope; it asks every
  label text again once the whole call is planned), whose `End`s the
  checks that run before a write compare in place of keys: `validate_planned`'s reflexive pair,
  `reject_repeated_observation`, `reject_second_hierarchical_parent` (`src/graph/derive.rs`) and
  `reject_parent_of_cycles` (`src/graph/derive/cycles.rs`); and the write step `resolve_concept`;
* hybrid: the pre-pass (`validate_graph_inputs_scoped`, which runs the same dry run on every
  call, and `validate_pairs`), the plan (`plan_inputs_from`), `merge_guard` and the commit
  (`derive_planned`, `resolve_concept`), in `src/graph/hybrid.rs`;
* `resolve_action`, which asks the action's text as a sentence through `canonicalize_action`
  (`src/graph/resource.rs`), `resolve`, `resolve_dependency`, `unresolved_ids`, `own_action` and
  `Call::refuse_ambiguous` (`src/graph/action.rs`); the name checks of
  a derive over the dry run's ends (`validate_planned`, `src/graph/cite.rs`);
* `resolve_reference_scoped` and its key leg `concepts_by_text` (`src/surface/resolve.rs`), which
  the match of a root goal asks too, and the retract target (`resolve_concept`,
  `src/memory/writes.rs`);
* the cross-layer dedupe (`HitIdentity`, `merge`, `src/recall/layered.rs`), the type guard of
  `canon alias-preview --similar` (`detect_similar`, `src/canon/similar.rs`);
* the re-key of `lambo provision`, `plan_rekey` and `plan_session` with `Held::same` (`same` on
  rows), `placeholder_key` and `NameRow` (`src/store/rekey.rs`): names take the key their spelling
  has now (`planNames`, or the session is blocked, `nameBlocked`), plain rows move by rounds
  (`newlyRefused`), of two rows that stay and are one concept the later is set aside (`setAside`,
  `planRows`), and an action key gets its order half again (`storedAfter`, or is reported,
  `stale`);
* `demote`: the plan (`plan`, which is `demotePlan`; for one sentence `piece`, which is
  `demoteOne`; its `Piece`), the write step `write`, and `demote`, which runs the write in one
  transaction (`src/graph/demote.rs`); `Memory::demote` (`src/memory/writes.rs`), which plans and
  writes under one lock and puts its interaction in the same transaction; and
  `Graph::name_holding` (`src/graph/graph/names.rs`), which asks the registry with a key as the
  insert gate does;
* the stored key of an action (`src/graph/stored_key.rs`): `action_key` (`actionKey`),
  `StoredKey::of` (`readKey`), `Concept::lookup_key` and `Concept::is_action` (`ofRow`),
  `Concept::is_label`, and `action_key_error` (`ActionRowsOk`), which the insert gate and the load
  check both ask.

The stores cannot read a word order, so their unique index on the key covers labels only
(`concepts_key_label_idx` on SQLite and CockroachDB, `concepts_key_digest_label_idx` on
PostgreSQL). `Uniq` for sentences is kept in RAM alone, by the insert gate and the load check. An
action is a Resource to a store, so the index covers it: its stored key carries its word order, and
the index then rejects a second copy of one action and accepts its reverse (`IndexOk`).

Results:
* `same_order`: a match with a sentence on either side has that sentence's word order;
  `label_same_iff`, `label_match_by_key`: labels match by key alone, as before #375, unless a
  sentence holds the same key or the text reaches a durable name.
* `sentence_match_order`: with the durable names counted in, a sentence is matched to a stored
  concept only when that concept has its word order. No name and no synonym row is an exception.
* `matched_iff`: a text that reaches no durable name is matched to a concept exactly when that is
  the only matchable concept it is the same as, so the match is decided by which concepts exist,
  not by their order or ids;
  `restatement_matches`: a restatement in the same order matches; `created_match_iff`: exactly
  which later text of a call is a concept the call has created.
* `label_ambiguous_iff`: only a label is ever ambiguous, between a label in another order and a
  sentence in its own (`Clash`), and the refusal lists those two. `match_stays`: a text that
  is a stored concept stays that concept, or is refused as ambiguous, whatever concepts and names
  are added later, as long as its key does not change, with two exceptions
  (`call_observation_moves`, `name_beside_row_moves_label` in `Examples.lean`).
* `insert_uniq`, `create_uniq`, `uniq_mono`: the invariant `Uniq` (the load check, `LoadOk`) is
  kept by the insert gate, by match-or-create and by removal. `create_names_ok`: match-or-create never makes a concept whose key a durable name
  holds, whether the name's text was matched or refused, so the insert gate's name check never
  refuses one.
* `sentence_match_unique`, `two_matches`: a sentence has at most one match; a label can have
  two, a label in another order and a sentence in its own order, and is then refused.
* `named_match`, `refused_iff`, `refused_writes_nothing`: a durable name is asked before the
  match.
  A label that reaches one is its target in any order, as before. A sentence is its target when
  its order sequence is that of the target's own content. Any other sentence is refused, and a
  refused text writes nothing. So a same-order restatement of the target is never refused, and
  the reverse of a named statement is not folded into it, whatever the name or a synonym row of
  the text spells (`issue402` in `Examples.lean`).
* `named_answer_stable`: what a text that reaches a name is answered depends on the name's target
  and on no other concept. So the ack and the commit agree whatever the call plans or creates in
  between, and no unrelated write turns a text the name accepted into a refused one.
* `repeatsObservation_iff`: the repeat refusal, which for a text a name holds is the one from
  before #375, on the key of the name's target; `resolveRef_iff`, `ref_two_candidates`: what a
  content reference resolves to, and its one ambiguity; `dedupe_same`, `dedupe_joins`: the
  cross-layer key dedupe groups same concepts and only those.
* `orderF_eq_tokensF`: without an `A` after the first word the order sequence is
  `key_tokens`.
* An action is a sentence (`Kind.action`), so every result above about `same` and about a
  sentence holds for it: its reverse is a new concept, and an action text that reaches a durable
  name is the name's target only in the target's word order. `actionKey_iff`, `actionKey_apart`:
  its stored key determines its canonical key and word order, and is no other concept's key.
  `write_keyOk`, `ofRow_toRow`: it reads back as the same action.
* `outer_words`, `outer_key`: the trim drops no word of the order sequence and leaves no key
  empty. `outer_path`, `outer_bare_path`: a trim leaves a path only by taking a final mark off one
  with whitespace in it. `outer_idem`: once is enough. `outer_final_mark`: a text with and without
  one final mark is one text, when the mark may go. `keyO_eq_iff_perm`: two texts share a key
  exactly when the stems of their trimmed texts form one multiset. `nameKeyO_none_iff`: a name
  loses its key only when it trims to an id.
* The re-key. `rekey_plan_load`: the concept rows pass the load check, with nothing asked of the
  rows that stay. `rekey_turn`: a row is refused, or set aside, exactly when at its turn it is the
  same concept as a row already held. `rekey_names_load`, `blocked_never_loads`: the names pass
  when none is blocked, and with a blocked name no keys of the name rows load the session.
  `rekey_action_rows`, `rekey_reads_back`: the action rows pass exactly when none was reported,
  and the stores then read back the plan's rows.
* `demote`. `demote_refused_unchanged`: a refused call returns the graph it was given.
  `demote_refused_iff`: a call is refused exactly when a name holds a sentence's key and its target
  is not in the graph with that sentence's word order. `demote_ids`: one id per sentence, in order,
  each a new Observation with the sentence's own content or the name's target, which has the
  sentence's order. `demote_unnamed_stored`: a chunk no name touches stores one Observation per
  sentence, in order, identical sentences included. `demote_names_ok`, `demote_load_ok`: the names
  keep their keys and the load check is kept.
* `index_of_load`: rows that pass the load check satisfy the stores' unique index. The load check
  has two parts for this: `LoadOk` of the rows as read, and that each action key is on a Resource
  and carries the word order of its row's content (`ActionRowsOk`). Writes make only such rows
  (`toRow_actionRowsOk`). `LoadOk` alone does not give the index (`uniq_alone_misses_index` in
  `Examples.lean`).

`same` is not an equivalence relation across kinds; `Examples.lean` has the counterexample, what
follows from it, and the pairs the order rule still merges or newly splits.

Synonyms change the key and never the order sequence, which is a function of the content alone:
`declare_synonym` is session state that can change after a concept is written, and a sequence
read through it could make two stored statements the same concept with no write to either
(`synonym_order_breaks_uniq`). So a synonym still joins two labels, and since #375 does not join
two sentences or a label and a sentence. A synonym of a durable name still reaches the name,
whatever the types: the registry is asked with the text's synonym-free key, as
`Graph::name_target` asks it, and then, which #375 added, with the key its synonym gives (`nameOf`,
`synonym_onto_name`). A label that reaches the name that way is its target; a sentence is refused
unless it has the target's word order, as any sentence is.

The name rule applies to a text declared Logic, Constraint or Observation, and to the `action` text
of a `record_action`. Labels, undeclared `parent_of` ends, content references and the retract target
stay key-only: each is asked as a label, and so are the `produces`, `modifies` and `depends_on`
texts of a `record_action`.

Boundary: the order sequence is computed from content at compare time and is a parameter
(`ord`) of the graph results, so a change of rule changes it for every stored concept at once;
`Uniq` survives that only through the re-key (`rekey_plan_load`). Of `outer`: ASCII marks only,
where the Rust also trims the final marks of other scripts and curly quotes and guillemets, after
it has erased invisible characters and applied NFC; whitespace alone is trimmed at the ends, so a
`-` or `_` behind a final mark keeps it; the Rust stops after `MAX_OUTER_ROUNDS` (32) rounds and
then reads the text as typed, where `outer` here runs every round, so `outer_final_mark` does not
hold for the Rust past the bound (`x` and 32 `;` is `x`, and with 33 it is not); both path tests
are parameters (`PathTests`), and every result but `outer_bare_path` holds for any two; a scoped
path's key skips `outer`; the search rule of #374 (`normalize_tokens`) only ranks and is not modelled. Of the
re-key: the rows are given in id order; a name's stored key is taken to be the new key or an old
form of its spelling; the list of synonym rows whose text reaches no label, the marker, the attach
gate and the load check that refuses a session with a taken placeholder (`placeholderTaken`) are
not modelled. A text's synonym row is an input: `a.key` is the key the row's target text gives, and
the row itself is not modelled, nor is the import of legacy rows (`upgrade`). Not modelled either: that a refusal of one text refuses its whole call; what a
name's refusal tells the caller besides the target (`stored_as`, `own_words`); the
rule that one text listed under two types in a call is one concept or the call is refused
(`ReferenceRefusalKind::TypedTwice`), and that a call's label texts are asked again once all of it
is planned, which `lookup` applied text by text does not give (`text_twice_in_call` in
`Examples.lean`); a text whose key changes between two writes, as that of a `depends_on` text
under a repository scope does once its path is stored (`infer_from`), and the removal of a
concept, each of which can move a match; repository-scoped Resource
keys (labels, matched on the key), the id and name legs of reference resolution and retired names
(`Names.lean`), the exact-content leg of retract, the vector leg of the cross-layer dedupe and
its one copy per tier, the hybrid similarity merge and its guards, the stores' indexes other than
the labels index (`IndexOk`), that the
re-key's loop ends (its refused set only grows), and concurrency. Of an action: the edges it
writes; how the stores search and order action keys; a build that reads an action key as a plain
key, and can write a plain-key duplicate; and an action text that is a path (`is_path_like`) under a repository scope. With no whitespace in it such a text is no action
but the path, a label under its scoped key. With whitespace it is an action, except that when no
concept is the text it is matched to a Resource stored under the scoped key, if the two have one
word order (`canonicalize_action`). An action stored under a plain key is a `resource` here, a label
(`old_action_rows` in `Examples.lean`). Of `demote`: the interaction, which the transaction also
covers; that the transaction undoes a write that fails halfway (`Graph::transaction`), since the
write of a plan cannot fail here; the re-upsert of a held target and its `Derives` edge (the concept
list does not change); the index mirror and the daemon; the empty group id and the replay check,
which refuse before the plan; how a chunk is cut into sentences. Fresh ids are an input. A name
whose target is gone refuses a sentence as any name that does not accept it does: the model does
not tell `Retired` from `NameOrder`.
-/

import LamboProofs.Canonical

namespace Lambo.Statement

open Lambo.Canonical (Text Token words camel lowerA stemOrKeep dropEmpty joinSp canonicalKeyF isWs
  trim tokensF keyF idShaped)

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

/-- `untrimmed_ordered_stems` (`src/graph/canonical.rs`), which `ordered_stems` asks with the
trimmed text (`orderO`): the kept words in the order written, stemmed as `key_tokens` stems them,
empty stems dropped. Never sorted, and no synonym lookup. -/
def orderF (stop : Token → Bool) (stem : Token → Token) (s : Text) : List Token :=
  dropEmpty ((keepOrder stop (written s)).map (stemOrKeep stem))

/-! ## The outside marks (#374)

Identity reads a text through `outer`. One round takes the candidate (`dropFinal`, else `unwrap`)
and keeps it only if no word is lost, the key is not empty and no path is left. -/

/-- A mark that ends a text (`FINAL_MARKS`, its ASCII part). -/
def finalMark (c : Char) : Bool := c == '.' || c == ',' || c == ';'

/-- A final `.` stays after another `.`, a `/`, a `\` or whitespace: `./...`, `HEAD..`, `docs/.`,
`cd .`. -/
def dotStays (p : Char) : Bool := p == '.' || p == '/' || p == '\\' || isWs p

/-- A quote that opens and closes a pair (`QUOTE_PAIRS`, its ASCII part). -/
def isQuote (c : Char) : Bool := c == '"' || c == '`' || c == '\''

/-- Round brackets balance from depth `d`: never below zero, zero at the end. -/
def balanced : Nat → Text → Bool
  | d, [] => d == 0
  | d, c :: cs =>
    if c == '(' then balanced (d + 1) cs
    else if c == ')' then d != 0 && balanced (d - 1) cs
    else balanced d cs

/-- The text without its final mark, when it has one that may go and a character before it
(`outer_candidate`, first half). -/
def dropFinal (t : Text) : Option Text :=
  match t.getLast?, t.dropLast.getLast? with
  | some c, some p => if finalMark c && !(c == '.' && dotStays p) then some t.dropLast else none
  | _, _ => none

/-- The inside of a text that one pair wraps: quotes with no such quote inside, or round brackets
whose inside balances (`outer_candidate`, second half). -/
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

/-- The two tests `outer_rounds` makes from `is_path_like`, which is `isPath` here. It accepts an
anchored path with spaces in it, and so any sentence that starts with such a path. A sentence must
still lose its final mark, so there the test also asks that no whitespace is left. -/
def pathTests (isPath : Text → Bool) : PathTests where
  inPair := isPath
  beforeMark := fun t => !t.any isWs && isPath t

/-- Whether the round that takes `t` to `cand` leaves a path, by the test of its step. -/
def pathLeft (path : PathTests) (cand t : Text) : Bool :=
  if (dropFinal t).isSome then path.beforeMark (trim cand) else path.inPair (trim cand)

/-- `outer` (`src/graph/canonical.rs`): the text identity reads, for a text of at most
`MAX_OUTER_ROUNDS` rounds. -/
def outer (path : PathTests) (stop : Token → Bool) (stem : Token → Token) : Text → Text :=
  outerWith (fun cand t =>
    wordsKept stop stem cand t && (keyKept stop stem cand && !pathLeft path cand t))

/-- `ordered_stems`: `orderF` on the trimmed text. -/
def orderO (path : PathTests) (stop : Token → Bool) (stem : Token → Token) (s : Text) :
    List Token :=
  orderF stop stem (outer path stop stem s)

/-- `canonical_key(s, |_| None)`: `Canonical.keyF` on the trimmed text. -/
def keyO (path : PathTests) (stop : Token → Bool) (stem : Token → Token) (s : Text) : Text :=
  keyF stop stem (outer path stop stem s)

/-- `name_key` (`src/graph/graph/names.rs`): the size check, the key of the trimmed name, and the
id check on the name as typed and on the trimmed name, so `deadbeef.` is refused as `deadbeef`
is. -/
def nameKeyO (path : PathTests) (sizeOk isUuid : Text → Bool) (stop : Token → Bool)
    (stem : Token → Token) (s : Text) : Option Text :=
  if sizeOk s = false then none
  else
    let k := keyO path stop stem s
    if k.isEmpty || idShaped isUuid (trim s) || idShaped isUuid (outer path stop stem s) then none
    else some k

/-! ## Concepts and the match -/

/-- `ConceptType`, and `action`, which is not one: the kind of the `action` text of a
`record_action` (`TextKind::Action`, #385), and of the concept stored for it, a Resource under an
action key (`toRow`, `ofRow`). -/
inductive Kind where
  | entity | logic | constraint | resource | observation | action
  deriving DecidableEq, Repr

/-- Entity and Resource are labels; Logic, Constraint and Observation are sentences, and so is
`action`. -/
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

/-- The matchable concepts a text is the same concept as: what the two legs of
`Graph::match_concept` find, `match_exact` (the text's key and order) and `match_label` (a label
with a label text's key). Under `Uniq` there are two at most (`two_matches`). -/
def cands (ord : τ → ω) (call : List ι) (g : List (Concept ι κ τ)) (a : Item κ τ) :
    List (Concept ι κ τ) :=
  g.filter (fun c => eligible call c && same ord a c.toItem)

/-- What `canonicalize` answers for a text: no concept (`Unmatched`), a concept (`Matched`), or
one of two refusals, each an `Err`, so no caller can take it for "unmatched" and create the
concept: `refused` names a durable name's target (`ReferenceRefusalKind::NameOrder`), and
`ambiguous` lists the concepts the text cannot be told between (`AmbiguousText`). -/
inductive Answer (ι : Type) where
  | unmatched
  | matched (id : ι)
  | refused (target : ι)
  | ambiguous (ids : List ι)
  deriving DecidableEq

/-- `Graph::match_concept`, the key step of `canonicalize`, and its answer `ConceptMatch`: the one
concept the text is the same as, none, or, with several, `Ambiguous`. The Rust reads the
non-Observations from the key index and the Observations the call created from the call's set.
The two agree under `Uniq`, which the load check and the insert gate keep: without it each leg of
the Rust takes the lowest id, where this lists every candidate. -/
def matchText (ord : τ → ω) (call : List ι) (g : List (Concept ι κ τ)) (a : Item κ τ) :
    Answer ι :=
  match cands ord call g a with
  | [] => .unmatched
  | [c] => .matched c.id
  | cs => .ambiguous (cs.map (·.id))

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

/-- A durable name as the registry holds it under its key: the concept it is bound to. Its
registered spelling (`ConceptName.name`) is not here: since #402 no rule reads it. -/
structure Name (ι : Type) where
  target : ι
  deriving DecidableEq

/-- `Graph::name_for_text`: the durable name a text reaches. `raw` is the text's key read without
synonyms, which is all `Graph::name_target` asks with; `a.key` is read through them and differs
from `raw` only for a text that has a synonym. Asking with `a.key` too came with #375: without it
a synonym of a named statement matches nothing, and `insert_concept` then refuses the concept
created for it with a plain error, because the name holds its key (`synonym_onto_name` in
`Examples.lean`). -/
def nameOf (named : κ → Option (Name ι)) (raw : κ) (a : Item κ τ) : Option (Name ι) :=
  (named raw).or (named a.key)

/-- `Graph::name_accepts`: whether a text that reaches the durable name `n` is its target. A
label always is, as before #375. A sentence is only when its order sequence is that of the
target's own content. Neither the name's spelling nor a synonym row of the text is read (#402). -/
def accepts (ord : τ → ω) (g : List (Concept ι κ τ)) (a : Item κ τ) (n : Name ι) : Bool :=
  a.kind.isLabel ||
    g.any (fun d => decide (d.id = n.target) && decide (ord d.content = ord a.content))

/-- `canonicalize` (`canonicalize_in_call`): a durable name the text reaches decides first
(`name_leg`), and answers its target or a refusal (`accepts`); a text that reaches none is asked
of `matchText`. A name whose target is gone refuses as `Retired` before either, which is
`Names.lean`'s and is not modelled here. -/
def lookup (ord : τ → ω) (named : κ → Option (Name ι)) (s : St ι κ τ) (raw : κ) (a : Item κ τ) :
    Answer ι :=
  match nameOf named raw a with
  | some n => if accepts ord s.g a n then .matched n.target else .refused n.target
  | none => matchText ord s.call s.g a

/-- What `Graph::insert_concept` requires of a durable name and the load check tests: only the
name's target may hold its key. Observations are not exempt. -/
def NamesOk (named : κ → Option (Name ι)) (g : List (Concept ι κ τ)) : Prop :=
  ∀ c ∈ g, ∀ n, named c.key = some n → c.id = n.target

/-- `resolve_concept` (derive's declared concepts, and the `parent_of` ends of derive and hybrid),
the hybrid commit's own step for each declared concept, and `record_action`'s `resolve`: reuse the
match, else create the concept under `fresh` and remember the call made it. The result is the
concept the text is, or `none` for a text refused for either reason, which changes nothing (in the
Rust the whole call is refused, at the ack and again at the commit). Every such step looks among
what the call created: before #375 the hybrid step for a declared concept asked only
`canonicalize`, which never matches an Observation, so an Observation one call declared in two
spellings became two concepts.
The dry run `plan_ends` is the same fold over the texts of a call with nothing written: its
`End::New` is the concept this function would create. -/
def matchOrCreate (ord : τ → ω) (named : κ → Option (Name ι)) (s : St ι κ τ) (raw : κ)
    (a : Item κ τ) (fresh : ι) : St ι κ τ × Option ι :=
  match lookup ord named s raw a with
  | .matched i => (s, some i)
  | .refused _ => (s, none)
  | .ambiguous _ => (s, none)
  | .unmatched =>
    ({ g := s.g ++ [{ toItem := a, id := fresh }], call := fresh :: s.call }, some fresh)

/-- Two stored concepts a label text cannot be told between: `c`, a label with its key in another
word order, and `d`, a sentence with its key in its own. The two sides of `AmbiguousText`. -/
def Clash (ord : τ → ω) (s : St ι κ τ) (a : Item κ τ) (c d : Concept ι κ τ) : Prop :=
  (c ∈ s.g ∧ eligible s.call c = true ∧ c.key = a.key ∧
      c.kind.isLabel = true ∧ ord c.content ≠ ord a.content) ∧
    d ∈ s.g ∧ eligible s.call d = true ∧ d.key = a.key ∧
      d.kind.isLabel = false ∧ ord d.content = ord a.content

/-- `reject_repeated_observation` (the `Canonical` strategy's pre-pass; hybrid does not run it):
a declared Observation is a repeat when a stored Observation is the same concept. A text that
reaches a durable name keeps the check from before #375, on the key of the name's target alone
(`PlannedEnd::named`, whose `key` is then the target's). The dry run refuses a text the name does
not accept before this check runs, so the texts it sees through a name have the target's word
order. -/
def repeatsObservation (ord : τ → ω) (named : κ → Option (Name ι)) (g : List (Concept ι κ τ))
    (raw : κ) (a : Item κ τ) : Bool :=
  decide (a.kind = .observation) &&
    g.any (fun c => decide (c.kind = .observation) &&
      match nameOf named raw a with
      | some n => g.any (fun d => decide (d.id = n.target) && decide (c.key = d.key))
      | none => same ord a c.toItem)

/-! ## Demote (#386) -/

/-- Two lists of one length whose members are related place by place. -/
inductive Paired {α β : Type} (R : α → β → Prop) : List α → List β → Prop where
  | nil : Paired R [] []
  | cons {a : α} {b : β} {as : List α} {bs : List β} :
    R a b → Paired R as bs → Paired R (a :: as) (b :: bs)

/-- One planned sentence (`Piece`, `src/graph/demote.rs`): a new Observation under a fresh id, or
the target of the name that holds the sentence's key. -/
inductive Piece (ι κ τ : Type) where
  | new (a : Item κ τ) (fresh : ι)
  | held (target : ι)
  deriving DecidableEq

/-- The id `demote` returns for a sentence (`Demoted::ids`). -/
def Piece.id : Piece ι κ τ → ι
  | .new _ fresh => fresh
  | .held target => target

/-- The concept a piece stores, if any (`write`). -/
def Piece.stored : Piece ι κ τ → Option (Concept ι κ τ)
  | .new a fresh => some { toItem := a, id := fresh }
  | .held _ => none

/-- The plan for one sentence (`piece`); `none` is a refusal. `named` is asked
with the key the Observation would be stored under (`Graph::name_holding`). -/
def demoteOne (ord : τ → ω) (named : κ → Option (Name ι)) (g : List (Concept ι κ τ))
    (a : Item κ τ) (fresh : ι) : Option (Piece ι κ τ) :=
  match named a.key with
  | none => some (.new a fresh)
  | some n => if accepts ord g a n then some (.held n.target) else none

/-- The plan for a chunk (`plan`), each sentence with its fresh id; `none` if any sentence is
refused. It reads the graph and writes nothing. -/
def demotePlan (ord : τ → ω) (named : κ → Option (Name ι)) (g : List (Concept ι κ τ)) :
    List (Item κ τ × ι) → Option (List (Piece ι κ τ))
  | [] => some []
  | p :: rest =>
    match demoteOne ord named g p.1 p.2, demotePlan ord named g rest with
    | some q, some qs => some (q :: qs)
    | _, _ => none

/-- `demote` and `Memory::demote`: the graph after the call and the ids it returns, or the graph
it was given and `none` for a refusal. -/
def demote (ord : τ → ω) (named : κ → Option (Name ι)) (g : List (Concept ι κ τ))
    (ss : List (Item κ τ × ι)) : List (Concept ι κ τ) × Option (List ι) :=
  match demotePlan ord named g ss with
  | none => (g, none)
  | some qs => (g ++ qs.filterMap Piece.stored, some (qs.map Piece.id))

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

/-- The key leg of `resolve_reference_scoped` (`concepts_by_text`): exactly one candidate resolves; none is missing,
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

/-- The rows a round holds from its start: every non-Observation that does not move. -/
def stayers (new : ι → Option κ) (refused : List ι) (rows : List (Concept ι κ τ)) :
    List (Concept ι κ τ) :=
  (rows.filter (eligible ([] : List ι))).filter (fun c => !moves new refused c)

/-- Step 4: the rows that stay, taken in id order under the new order sequence. One that is the
same concept as an earlier one is set aside. -/
def setAside (ord : τ → ω) (new : ι → Option κ) (refused : List ι)
    (rows : List (Concept ι κ τ)) : List ι :=
  rekeyRound ord [] (stayers new refused rows)

/-- A row after the plan: on its placeholder key if it was set aside, else as step 2 leaves it.
An action that is set aside is still an action, with the placeholder as its canonical key. -/
def planned (ph : ι → κ) (new : ι → Option κ) (refused aside : List ι) (c : Concept ι κ τ) :
    Concept ι κ τ :=
  if c.id ∈ aside then { c with key := ph c.id } else rekeyed new refused c

/-- The key a row may move to in step 2: the one its text has now, when its stored key is another
and is an old form of its text's key (`old`) or the row's own placeholder. So a row an earlier run
set aside is taken up again, and gets its key once no other row is the same concept. -/
def candidate (old : τ → κ → Bool) (now : τ → κ) (ph : ι → κ) (c : Concept ι κ τ) : Option κ :=
  if (old c.content c.key || decide (c.key = ph c.id)) && decide (c.key ≠ now c.content)
  then some (now c.content) else none

/-- The new keys of a session's rows, by id. -/
def newOf (old : τ → κ → Bool) (now : τ → κ) (ph : ι → κ) (rows : List (Concept ι κ τ)) (i : ι) :
    Option κ :=
  (rows.find? (fun c => decide (c.id = i))).bind (candidate old now ph)

/-- Whether a row holds the placeholder of another. A row's own does not count: an earlier run put
it there. -/
def placeholderTaken (ph : ι → κ) (rows : List (Concept ι κ τ)) : Bool :=
  rows.any (fun c => rows.any (fun d => decide (d.id ≠ c.id) && decide (d.key = ph c.id)))

/-- Steps 2 and 4 for one session: the rows the plan writes, or `none` for a session blocked by a
taken placeholder, of which nothing is written. -/
def planRows (ord : τ → ω) (ph : ι → κ) (new : ι → Option κ) (refused : List ι)
    (rows : List (Concept ι κ τ)) : Option (List (Concept ι κ τ)) :=
  if placeholderTaken ph rows then none
  else some (rows.map (planned ph new refused (setAside ord new refused rows)))

/-- What a round holds once it has taken the rows `cs`: what it held, and each row not refused. -/
def heldAfter (ord : τ → ω) : List (Item κ τ) → List (Concept ι κ τ) → List (Item κ τ)
  | held, [] => held
  | held, c :: cs =>
    if held.any (same ord c.toItem) then heldAfter ord held cs
    else heldAfter ord (c.toItem :: held) cs

section Names

variable {ι κ τ σ : Type} [DecidableEq ι] [DecidableEq κ]

/-- A row of `concept_names`: the key, the concept the name is bound to, and the spelling the key
is derived from. A store holds one row per key. -/
structure NameRow (ι κ σ : Type) where
  key : κ
  target : ι
  spelling : σ
  deriving DecidableEq

/-- What `Graph::assert_invariants` asks of the durable names: each key is the one `name_key`
derives from the spelling (`nk`, `none` when it refuses the spelling), no two rows share a key,
and no concept but the target holds a name's key. `g` is the concepts as read, an action under its
canonical key. -/
def NamesLoad (nk : σ → Option κ) (g : List (Concept ι κ τ)) (names : List (NameRow ι κ σ)) :
    Prop :=
  (∀ r ∈ names, nk r.spelling = some r.key) ∧
    (∀ r ∈ names, ∀ r' ∈ names, r.key = r'.key → r = r') ∧
    ∀ r ∈ names, ∀ c ∈ g, c.key = r.key → c.id = r.target

/-- A name the re-key cannot move, the three blocked cases: `name_key` refuses its spelling now,
which happens when the spelling trims to an id (`Spec.nameKeyO_none_iff`); another name, bound to another
concept, has the same new key; or a concept other than its target holds that key after steps 2 to
4. -/
def nameBlocked (nk : σ → Option κ) (g : List (Concept ι κ τ)) (names : List (NameRow ι κ σ))
    (r : NameRow ι κ σ) : Bool :=
  match nk r.spelling with
  | none => true
  | some k =>
    names.any (fun r' => decide (nk r'.spelling = some k) && decide (r'.target ≠ r.target)) ||
      g.any (fun c => decide (c.key = k) && decide (c.id ≠ r.target))

/-- The first row of each key: a second spelling of one name is folded into the first. -/
def foldNames : List (NameRow ι κ σ) → List (NameRow ι κ σ)
  | [] => []
  | r :: rs => r :: (foldNames rs).filter (fun r' => decide (r'.key ≠ r.key))

/-- Step 1, for a session with no blocked name: every name on the key its spelling has now. -/
def planNames (nk : σ → Option κ) (names : List (NameRow ι κ σ)) : List (NameRow ι κ σ) :=
  foldNames (names.map (fun r => { r with key := (nk r.spelling).getD r.key }))

end Names

/-! ## The stored key of an action (#385)

In memory an action is matched as a concept of kind `action` under its canonical key, so every
rule above treats it as a sentence. A store has no such type: it holds a Resource whose key
carries the word order. -/

/-- The start of an action's stored key. -/
def actionPrefix : Text := "Action:v1:".toList

/-- `RESOURCE_KEY_PREFIX` (`src/graph/resource.rs`), the start of a repository-scoped path's key. -/
def scopedPrefix : Text := "RepoResource:v1:".toList

/-- `action_key` (`src/graph/stored_key.rs`): the prefix, the canonical key, a tab, the stems in the
order written. -/
def actionKey (key : Text) (order : List Token) : Text :=
  actionPrefix ++ (key ++ '\t' :: joinSp order)

/-- A text cut at its first tab, or `none` when it has none. -/
def cutTab : Text → Option (Text × Text)
  | [] => none
  | c :: cs => if c = '\t' then some ([], cs) else (cutTab cs).map (fun p => (c :: p.1, p.2))

/-- `StoredKey::of`, its action arm: a stored key read back as an action's, its canonical key and
its order half. `none` for a key of any other form, the prefix with no tab after it included. -/
def readKey (k : Text) : Option (Text × Text) :=
  if actionPrefix.isPrefixOf k then cutTab (k.drop actionPrefix.length) else none

/-- The row a store holds for a concept, and the `Concept` the Rust keeps in RAM: an action is a
Resource under its action key, anything else is itself. -/
def toRow (ord : τ → List Token) (c : Concept ι Text τ) : Concept ι Text τ :=
  if c.kind = .action then
    { c with kind := .resource, key := actionKey c.key (ord c.content) }
  else c

/-- The concept a row is read as (`Concept::lookup_key`, `Concept::is_action`): a Resource under a
key of the action form is an action, under its canonical key. A row of another type under such a
key is left as it is; `ActionRowsOk` refuses it. -/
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

/-- What the load check and the insert gate ask of every row beside `LoadOk` (`action_key_error`,
`src/graph/stored_key.rs`): a stored key of the action form is on a Resource, and its order half is
the word order of the row's own content. The canonical half is not compared with the content, as
no concept's key is: a synonym row that is gone since may have given it. -/
def ActionRowsOk (ord : τ → List Token) (rows : List (Concept ι Text τ)) : Prop :=
  ∀ r ∈ rows, ∀ k o, readKey r.key = some (k, o) →
    r.kind = .resource ∧ o = joinSp (ord r.content)

/-- Step 3's report: a stored key of the action form that is not on a Resource, or whose order
half is neither the old order sequence of the row's content nor the new one. The row is left. -/
def stale (ordOld ordNew : τ → List Token) (r : Concept ι Text τ) : Bool :=
  match readKey r.key with
  | none => false
  | some (_, o) =>
    decide (r.kind ≠ .resource) ||
      (decide (o ≠ joinSp (ordOld r.content)) && decide (o ≠ joinSp (ordNew r.content)))

/-- A stored row after the re-key: read (`ofRow`), given the plan's key, and written back with the
new order sequence (`toRow`), so an action's order half is always the new one. A reported row is
left as it is. -/
def storedAfter (ordOld ordNew : τ → List Token) (plan : Concept ι Text τ → Concept ι Text τ)
    (r : Concept ι Text τ) : Concept ι Text τ :=
  if stale ordOld ordNew r then r else toRow ordNew (plan (ofRow r))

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

/-- A text that reaches no durable name is matched to a concept exactly when that concept is
matchable, the same concept as the text, and the only such one. So the answer does not depend on
the order or ids of the concepts. That ids are distinct, which this and the results below ask for,
holds because the graph stores nodes by id. -/
abbrev Spec.matched_iff : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι)) (s : St ι κ τ) (raw : κ) (a : Item κ τ)
    (i : ι),
    (s.g.map (·.id)).Nodup →
    nameOf named raw a = none →
    (lookup ord named s raw a = .matched i ↔
      ∃ c ∈ s.g, c.id = i ∧ eligible s.call c = true ∧ same ord a c.toItem = true ∧
        ∀ d ∈ s.g, eligible s.call d = true → same ord a d.toItem = true → d = c)

/-- A label that reaches no durable name is matched by its key alone, as `concept_by_key` matched
every text before #375, whenever no matchable sentence holds that key; what the rest of the graph
holds does not matter. -/
abbrev Spec.label_match_by_key : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι)) (s : St ι κ τ) (raw : κ) (a : Item κ τ)
    (c : Concept ι κ τ),
    Uniq ord s.call s.g →
    (s.g.map (·.id)).Nodup →
    nameOf named raw a = none →
    (∀ d ∈ s.g, eligible s.call d = true → d.key = a.key → d.kind.isLabel = true) →
    a.kind.isLabel = true →
    c ∈ s.g → eligible s.call c = true → c.key = a.key →
    lookup ord named s raw a = .matched c.id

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
    (named : κ → Option (Name ι)) (s : St ι κ τ) (raw : κ) (a : Item κ τ)
    (fresh : ι),
    Uniq ord s.call s.g →
    fresh ∉ s.g.map (·.id) →
    Uniq ord (matchOrCreate ord named s raw a fresh).1.call
      (matchOrCreate ord named s raw a fresh).1.g

/-- Match-or-create keeps the durable names' keys to their targets: no concept it creates carries
a key a name holds, a text keyed through a synonym included, because a text that reaches a name
is its target or is refused and is never created. So `insert_concept`'s name check never refuses
what match-or-create creates. -/
abbrev Spec.create_names_ok : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι)) (s : St ι κ τ) (raw : κ) (a : Item κ τ)
    (fresh : ι),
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

/-- What a durable name accepts. A text that reaches a name, by its key read without synonyms or
else through them, is that name's target, and nothing is created, when it is a label (any order,
as before #375: an undeclared `parent_of` end, a content reference and the retract target are
asked as labels), or its order sequence is that of the target's content (a restatement of the
target in the same order). Neither is ever refused. (A repeated Observation is refused apart from
this, `repeatsObservation`.) -/
abbrev Spec.named_match : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι)) (s : St ι κ τ) (raw : κ) (a : Item κ τ)
    (fresh : ι) (n : Name ι),
    nameOf named raw a = some n →
    (a.kind.isLabel = true ∨ ∃ d ∈ s.g, d.id = n.target ∧ ord d.content = ord a.content) →
    matchOrCreate ord named s raw a fresh = (s, some n.target)

/-- What a durable name refuses (`NameOrder`), exactly: a sentence that reaches the name and whose
order sequence is not that of the target's content. The refusal names the target. No label is
refused for this, and no text that reaches no name; the other refusal is `label_ambiguous_iff`.
Whatever the name is spelled as, and whatever synonym row gave the text its key, makes no
difference (#402). -/
abbrev Spec.refused_iff : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι)) (s : St ι κ τ) (raw : κ) (a : Item κ τ)
    (t : ι),
    lookup ord named s raw a = .refused t ↔
      ∃ n, nameOf named raw a = some n ∧ n.target = t ∧ a.kind.isLabel = false ∧
        ∀ d ∈ s.g, d.id = t → ord d.content ≠ ord a.content

/-- A text refused for either reason writes nothing: no concept is created for it, none is
matched, and the call's set does not change. -/
abbrev Spec.refused_writes_nothing : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι)) (s : St ι κ τ) (raw : κ) (a : Item κ τ)
    (fresh : ι),
    ((∃ t, lookup ord named s raw a = .refused t) ∨
      ∃ ids, lookup ord named s raw a = .ambiguous ids) →
    matchOrCreate ord named s raw a fresh = (s, none)

/-- What a text that reaches a durable name is answered depends on the name's target and on
nothing else the graph holds or the call has created. So the dry run at the ack and the commit
answer alike whatever the call plans or creates in between, in either order of its declarations;
and storing the target's reverse, or an Observation with its key, never turns an accepted text
into a refused one. -/
abbrev Spec.named_answer_stable : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι)) (s s' : St ι κ τ) (raw : κ)
    (a : Item κ τ) (n : Name ι),
    nameOf named raw a = some n →
    (∀ c, c.id = n.target → (c ∈ s.g ↔ c ∈ s'.g)) →
    lookup ord named s raw a = lookup ord named s' raw a

/-- A sentence is never folded into a concept in another word order, a named one included (#402).
When `canonicalize` answers a stored concept for a Logic, Constraint, Observation or action text,
that concept has the text's order sequence, whether the text reached it by its key or through a durable
name, and whatever synonym row gave the text its key. -/
abbrev Spec.sentence_match_order : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι)) (s : St ι κ τ) (raw : κ) (a : Item κ τ)
    (i : ι),
    a.kind.isLabel = false →
    lookup ord named s raw a = .matched i →
    ∃ c ∈ s.g, c.id = i ∧ ord c.content = ord a.content

/-- A restatement matches: a text that reaches no durable name and has the key and order sequence
of a matchable concept is that concept, whatever either type, and nothing is created, unless the
text is a label and a label holds its key in another order (`label_ambiguous_iff`). (One that
reaches a name and has the order sequence of the name's target is the target, `named_match`.) -/
abbrev Spec.restatement_matches : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι)) (s : St ι κ τ) (raw : κ) (a : Item κ τ)
    (fresh : ι) (c : Concept ι κ τ),
    Uniq ord s.call s.g →
    (s.g.map (·.id)).Nodup →
    nameOf named raw a = none →
    c ∈ s.g →
    eligible s.call c = true →
    c.key = a.key →
    ord c.content = ord a.content →
    (a.kind.isLabel = true → ∀ d ∈ s.g, eligible s.call d = true → d.key = a.key →
      d.kind.isLabel = true → ord d.content = ord a.content) →
    matchOrCreate ord named s raw a fresh = (s, some c.id)

/-- Within a call, a later text is the concept the call just created exactly when no durable name
holds its synonym-free key, it is the same concept as the created one, and it is the same concept
as no other matchable one (an Observation the call created included, `created_this_call`). So the
checks that run before anything is written (reflexive pairs, cycles, a second parent, one name for
two concepts) identify a planned concept this way, not by its key (`plan_ends`, `End`). A later
text that reaches a name is the name's target or refuses the call; it is never the planned
concept. -/
abbrev Spec.created_match_iff : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι)) (s : St ι κ τ) (rawA rawB : κ)
    (a b : Item κ τ) (fresh : ι),
    (s.g.map (·.id)).Nodup →
    fresh ∉ s.g.map (·.id) →
    (∀ k n, named k = some n → n.target ≠ fresh) →
    lookup ord named s rawA a = .unmatched →
    (lookup ord named (matchOrCreate ord named s rawA a fresh).1 rawB b =
        .matched fresh ↔
      named rawB = none ∧ same ord b a = true ∧
        ∀ d ∈ s.g, eligible s.call d = true → same ord b d.toItem = false)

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
one of the two is a label in another order and the other a sentence in the text's order
(`a_label_between_a_label_and_a_statement_is_ambiguous_whatever_the_ids`). -/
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

/-- When a write is refused as ambiguous, exactly, on a graph that keeps `Uniq` and whose ids are
distinct: the text reaches no durable name and is a label, and beside a label with its key in
another word order there is a sentence with its key in its own (`Clash`). The refusal lists those
two and nothing else. So a Logic, Constraint, Observation or action text is never ambiguous, nor is
a label while only labels hold its key. -/
abbrev Spec.label_ambiguous_iff : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι)) (s : St ι κ τ) (raw : κ)
    (a : Item κ τ),
    Uniq ord s.call s.g →
    (s.g.map (·.id)).Nodup →
    ((∃ ids, lookup ord named s raw a = .ambiguous ids) ↔
        nameOf named raw a = none ∧ a.kind.isLabel = true ∧ ∃ c d, Clash ord s a c d) ∧
      ∀ ids, lookup ord named s raw a = .ambiguous ids → ∀ c d, Clash ord s a c d →
        ids = [c.id, d.id] ∨ ids = [d.id, c.id]

/-- When a write keeps its match. A text that is a stored concept is, after any concepts are
stored and any durable names declared, with none removed, still that concept, or it is refused as
ambiguous and the refusal lists that concept. So no later write redirects the text to another
concept, with two exceptions, each the negation of a hypothesis: the text was matched, by no
name, to an Observation its own call created, which no later call matches; and a name was
declared on the words of a text whose legacy synonym row gives it another key. The text is one
`raw` and one `a` before and after, so this says nothing about a text whose key changes; and the
later graph keeps the load check's rule for names (`NamesOk`). -/
abbrev Spec.match_stays : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named named' : κ → Option (Name ι)) (s s' : St ι κ τ) (raw : κ)
    (a : Item κ τ) (i : ι),
    (∀ c ∈ s.g, c ∈ s'.g) →
    (nameOf named raw a = none → ∀ c ∈ s.g, c.id = i → c.kind = .observation → i ∈ s'.call) →
    (∀ k n, named k = some n → named' k = some n) →
    NamesOk named' s'.g →
    raw = a.key ∨ named' raw = named raw →
    lookup ord named s raw a = .matched i →
    lookup ord named' s' raw a = .matched i ∨
      ∃ ids, lookup ord named' s' raw a = .ambiguous ids ∧ i ∈ ids

/-- A declared Observation that reaches no durable name is refused as a repeat exactly when a
stored Observation has its key and its order sequence; a reordered one is not a repeat. One that
reaches a name is refused, in any order, exactly when a stored Observation, the name's target
itself for one, has the target's key: as before #375. So under `Canonical` an Observation text is
never folded into a named Observation: every such text that reaches the name is a repeat, one the name
accepts (the target's order, `named_match`) and one it refuses as well (`refused_iff`). With no
such Observation the text is the target or is refused, as the name decides. -/
abbrev Spec.repeatsObservation_iff : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι)) (g : List (Concept ι κ τ)) (raw : κ) (a : Item κ τ),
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

/-- For text with no `A` after its first word, the order sequence is `key_tokens`
(`Canonical.tokensF`): the stems the key sorts, before the sort. -/
abbrev Spec.orderF_eq_tokensF : Prop :=
  ∀ (stop : Token → Bool) (stem : Token → Token) (s : Text),
    (∀ t ∈ (written s).tail, t ≠ ['A']) →
    orderF stop stem s = Lambo.Canonical.tokensF stop stem s

/-- Two texts have one action key exactly when their canonical keys and their word orders are both
equal, whatever synonyms either key was read through. -/
abbrev Spec.actionKey_iff : Prop :=
  ∀ (stop : Token → Bool) (stem : Token → Token) (syn syn' : Text → Option Text) (s t : Text),
    NoSepA stop stem →
    (actionKey (canonicalKeyF stop stem syn s) (orderF stop stem s) =
        actionKey (canonicalKeyF stop stem syn' t) (orderF stop stem t) ↔
      canonicalKeyF stop stem syn s = canonicalKeyF stop stem syn' t ∧
        orderF stop stem s = orderF stop stem t)

/-- An action key is never the canonical key of any text, nor a repository-scoped path's key. -/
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

/-- A concept stored and read back is itself. -/
abbrev Spec.ofRow_toRow : Prop :=
  ∀ {ι τ : Type} (ord : τ → List Token) (c : Concept ι Text τ),
    KeyOk c → ofRow (toRow ord c) = c

/-- The rows written for a graph have consistent action keys, which is what `index_of_load` asks
for beside `LoadOk`. -/
abbrev Spec.toRow_actionRowsOk : Prop :=
  ∀ {ι τ : Type} (ord : τ → List Token) (g : List (Concept ι Text τ)),
    (∀ c ∈ g, KeyOk c) →
    ActionRowsOk ord (g.map (toRow ord))

/-- Rows that pass the load check, both parts of it (`LoadOk` of the rows as read, and
`ActionRowsOk`), satisfy the stores' unique index. -/
abbrev Spec.index_of_load : Prop :=
  ∀ {ι τ : Type} [DecidableEq ι] (ord : τ → List Token) (rows : List (Concept ι Text τ)),
    (∀ t, ∀ w ∈ ord t, Lambo.Canonical.Good w) →
    LoadOk ord (rows.map ofRow) →
    ActionRowsOk ord rows →
    IndexOk rows

/-- The trim never drops a word: the order sequence is as long as that of the text as typed, so a
text whose last word would become a stopword (`the flag is on.`) or an empty stem keeps its
mark. -/
abbrev Spec.outer_words : Prop :=
  ∀ (path : PathTests) (stop : Token → Bool) (stem : Token → Token) (s : Text),
    (orderO path stop stem s).length = (orderF stop stem s).length

/-- No key becomes empty: a text that has a key as typed has one after the trim, so
`reject_empty_key` refuses nothing the trim made. -/
abbrev Spec.outer_key : Prop :=
  ∀ {stop : Token → Bool} {stem : Token → Token} (path : PathTests),
    Lambo.Canonical.NoSep stop stem →
    ∀ (s : Text), keyF stop stem s ≠ [] →
    keyO path stop stem s ≠ []

/-- When the trimmed text is a path, the text as typed was that path, or the last round took a
final mark off it and the test of that step let it through. A pair taken off never leaves a
path. -/
abbrev Spec.outer_path : Prop :=
  ∀ (path : PathTests) (stop : Token → Bool) (stem : Token → Token) (s : Text),
    path.inPair (outer path stop stem s) = true →
    outer path stop stem s = trim s ∨
      (path.beforeMark (outer path stop stem s) = false ∧
        ∃ t, (dropFinal t).map trim = some (outer path stop stem s))

/-- With the Rust's two tests no trim leaves a path without whitespace, so the Entity
`src/foo.rs.` is not taken for the file `src/foo.rs`. -/
abbrev Spec.outer_bare_path : Prop :=
  ∀ (isPath : Text → Bool) (stop : Token → Bool) (stem : Token → Token) (s : Text),
    isPath (outer (pathTests isPath) stop stem s) = true →
    (outer (pathTests isPath) stop stem s).any isWs = false →
    outer (pathTests isPath) stop stem s = trim s

/-- Trimming once is enough: every caller may trim a text that was trimmed before. -/
abbrev Spec.outer_idem : Prop :=
  ∀ (path : PathTests) (stop : Token → Bool) (stem : Token → Token) (s : Text),
    outer path stop stem (outer path stop stem s) = outer path stop stem s

/-- A text with and without one final mark is one text to identity, so one key and one order,
when the mark may go: a `.` does not follow a `.`, `/`, `\` or whitespace, no word is lost, the
text has a key and it is no path the test of the final mark keeps. -/
abbrev Spec.outer_final_mark : Prop :=
  ∀ (path : PathTests) (stop : Token → Bool) (stem : Token → Token) {s : Text} {c p : Char},
    finalMark c = true →
    (s.dropWhile isWs).getLast? = some p →
    (c == '.' && dotStays p) = false →
    (orderF stop stem s).length = (orderF stop stem (s ++ [c])).length →
    tokensF stop stem s ≠ [] →
    path.beforeMark (trim s) = false →
    outer path stop stem (s ++ [c]) = outer path stop stem s

/-- Two texts share a key exactly when the nonempty stems of their trimmed texts form the same
multiset. -/
abbrev Spec.keyO_eq_iff_perm : Prop :=
  ∀ {stop : Token → Bool} {stem : Token → Token} (path : PathTests),
    Lambo.Canonical.NoSep stop stem →
    ∀ (a b : Text), (keyO path stop stem a = keyO path stop stem b ↔
      (tokensF stop stem (outer path stop stem a)).Perm
        (tokensF stop stem (outer path stop stem b)))

/-- A name that had a key as typed has none exactly when its trimmed text has the shape of an id
(`deadbeef.`). It never gets an empty key. -/
abbrev Spec.nameKeyO_none_iff : Prop :=
  ∀ {stop : Token → Bool} {stem : Token → Token} (path : PathTests) (sizeOk isUuid : Text → Bool),
    Lambo.Canonical.NoSep stop stem →
    ∀ {s k : Text}, Lambo.Canonical.nameKeyF sizeOk isUuid stop stem s = some k →
    (nameKeyO path sizeOk isUuid stop stem s = none ↔
      idShaped isUuid (outer path stop stem s) = true)

/-- Which row keeps its old key: a round refuses the row `c` exactly when, at its turn, `c` is the
same concept as a row it holds, one held from the start or an earlier one it did not refuse. By
the same test in `setAside`, of two rows that stay and are one concept the later is set aside. -/
abbrev Spec.rekey_turn : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (held : List (Item κ τ)) (pre post : List (Concept ι κ τ)) (c : Concept ι κ τ),
    (∀ d ∈ pre ++ post, d.id ≠ c.id) →
    (c.id ∈ rekeyRound ord held (pre ++ c :: post) ↔
      ∃ x ∈ heldAfter ord held pre, same ord c.toItem x = true)

/-- After the plan the concept rows pass the load check, whatever the rows that stay: when a
round refuses nothing more (`plan_rekey`'s loop exit), two rows have two placeholders and no rule
derives one (`placeholder_key`). `ord` is the order sequence of the current rule. -/
abbrev Spec.rekey_plan_load : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω) (ph : ι → κ)
    (new : ι → Option κ) (refused : List ι) (rows rows' : List (Concept ι κ τ)),
    newlyRefused ord new refused rows = [] →
    (∀ c ∈ rows, ∀ d ∈ rows, c.id = d.id → c = d) →
    (∀ i j, ph i = ph j → i = j) →
    (∀ i k, new i = some k → ∀ j, k ≠ ph j) →
    planRows ord ph new refused rows = some rows' →
    LoadOk ord rows'

/-- With no name blocked, the names pass the load check and no name loses its target: the only
rows that go are second spellings of one name on one concept. `g` is the concept rows after the
plan. -/
abbrev Spec.rekey_names_load : Prop :=
  ∀ {ι κ τ σ : Type} [DecidableEq ι] [DecidableEq κ] (nk : σ → Option κ)
    (g : List (Concept ι κ τ)) (names : List (NameRow ι κ σ)),
    (∀ r ∈ names, nameBlocked nk g names r = false) →
    NamesLoad nk g (planNames nk names) ∧
      ∀ r ∈ names, ∃ r' ∈ planNames nk names, nk r.spelling = some r'.key ∧
        r'.target = r.target

/-- With a blocked name, no keys of the name rows load the session while the concepts are as the
plan leaves them and every name keeps its spelling and its target. The way out is to remove one
name row and provision again. -/
abbrev Spec.blocked_never_loads : Prop :=
  ∀ {ι κ τ σ : Type} [DecidableEq ι] [DecidableEq κ] (nk : σ → Option κ)
    (g : List (Concept ι κ τ)) (names names' : List (NameRow ι κ σ)) (r : NameRow ι κ σ),
    r ∈ names →
    nameBlocked nk g names r = true →
    (∀ x ∈ names, ∃ x' ∈ names', x'.spelling = x.spelling ∧ x'.target = x.target) →
    ¬ NamesLoad nk g names'

/-- The action rows pass the load check exactly when step 3 reported none: after the re-key every
action key carries the current order sequence of its row's content, which `action_key_error`
asks at a load. The keys the plan gives must be keys a write makes (`KeyOk`). -/
abbrev Spec.rekey_action_rows : Prop :=
  ∀ {ι τ : Type} (ordOld ordNew : τ → List Token) (plan : Concept ι Text τ → Concept ι Text τ)
    (rows : List (Concept ι Text τ)),
    (∀ r ∈ rows, stale ordOld ordNew r = false → KeyOk (plan (ofRow r))) →
    (ActionRowsOk ordNew (rows.map (storedAfter ordOld ordNew plan)) ↔
      ∀ r ∈ rows, stale ordOld ordNew r = false)

/-- The stores read back the rows the plan made: with no row reported, what a load reads after
the re-key is the plan applied to what it read before. -/
abbrev Spec.rekey_reads_back : Prop :=
  ∀ {ι τ : Type} (ordOld ordNew : τ → List Token) (plan : Concept ι Text τ → Concept ι Text τ)
    (rows : List (Concept ι Text τ)),
    (∀ r ∈ rows, KeyOk (plan (ofRow r))) →
    (∀ r ∈ rows, stale ordOld ordNew r = false) →
    (rows.map (storedAfter ordOld ordNew plan)).map ofRow = (rows.map ofRow).map plan

/-- A refused `demote` returns the graph it was given: no sentence of the chunk is stored
(`a_refused_sentence_anywhere_in_the_chunk_stores_nothing` in `src/memory/tests/demote.rs`). -/
abbrev Spec.demote_refused_unchanged : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι)) (g : List (Concept ι κ τ)) (ss : List (Item κ τ × ι)),
    (demote ord named g ss).2 = none → (demote ord named g ss).1 = g

/-- A `demote` is refused exactly when some sentence's key is held by a durable name whose target
is not in the graph with that sentence's word order; a chunk no name touches, and one that states
a named ruling in its own order, are never refused. -/
abbrev Spec.demote_refused_iff : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι)) (g : List (Concept ι κ τ)) (ss : List (Item κ τ × ι)),
    (∀ p ∈ ss, p.1.kind = .observation) →
    ((demote ord named g ss).2 = none ↔
      ∃ p ∈ ss, ∃ n, named p.1.key = some n ∧
        ∀ d ∈ g, d.id = n.target → ord d.content ≠ ord p.1.content)

/-- A `demote` that succeeds returns one id per sentence, in order: the fresh id of a stored
Observation with that sentence's own content when no name holds its key, or else the target of
the name that holds it, a concept that was in the graph and has the sentence's word order
(`a_sentence_in_the_rulings_own_order_is_the_ruling`). -/
abbrev Spec.demote_ids : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι)) (g g' : List (Concept ι κ τ)) (ss : List (Item κ τ × ι))
    (ids : List ι),
    (∀ p ∈ ss, p.1.kind = .observation) →
    demote ord named g ss = (g', some ids) →
    Paired (fun (p : Item κ τ × ι) (i : ι) =>
      (named p.1.key = none ∧ i = p.2 ∧ ({ toItem := p.1, id := p.2 } : Concept ι κ τ) ∈ g') ∨
        ∃ n, named p.1.key = some n ∧ i = n.target ∧
          ∃ d ∈ g, d.id = i ∧ ord d.content = ord p.1.content) ss ids

/-- A chunk no durable name touches stores one new Observation per sentence, in order and after
what the graph held, two identical sentences as two concepts, and returns their ids
(`a_chunk_no_name_touches_is_stored_as_before` in `src/graph/demote.rs`). -/
abbrev Spec.demote_unnamed_stored : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι)) (g : List (Concept ι κ τ)) (ss : List (Item κ τ × ι)),
    (∀ p ∈ ss, named p.1.key = none) →
    demote ord named g ss =
      (g ++ ss.map (fun p => ({ toItem := p.1, id := p.2 } : Concept ι κ τ)),
        some (ss.map (fun p => p.2)))

/-- After a `demote` no stored concept but a name's target holds the name's key, so the name gate
of `insert_concept` refuses nothing of a planned chunk and the load check accepts the result. -/
abbrev Spec.demote_names_ok : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι)) (g : List (Concept ι κ τ)) (ss : List (Item κ τ × ι)),
    NamesOk named g → NamesOk named (demote ord named g ss).1

/-- A graph that passes the load check still does after a `demote`: what it stores is
Observations, which the uniqueness rule does not count, identical sentences included. -/
abbrev Spec.demote_load_ok : Prop :=
  ∀ {ι κ τ ω : Type} [DecidableEq ι] [DecidableEq κ] [DecidableEq ω] (ord : τ → ω)
    (named : κ → Option (Name ι)) (g : List (Concept ι κ τ)) (ss : List (Item κ τ × ι)),
    (∀ p ∈ ss, p.1.kind = .observation) →
    LoadOk ord g → LoadOk ord (demote ord named g ss).1

end Lambo.Statement

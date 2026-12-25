/-
# Oracle vectors for `Statement/Spec.lean`

The order sequence, the same-concept test, the acceptance rule of a
durable name, the stored key of an action and the trim of the outside marks
(#375, #385, #402, #374), with the
concrete tables of the `Canonical` oracle:
`Canonical.stop0` (the real `STOPWORDS`) and `Canonical.stem0` (a lookup table
that agrees with Snowball English on its words, identity elsewhere). As
there, the stemmer is Rust logic the model leaves abstract, so every input
stems only words of `Canonical.stemTable`, function words of that oracle's
vocabulary and `a` (the Rust test first checks the real stemmer against
`stem0` on each). The inputs are that oracle's ASCII vocabulary and
separators, with `a` and `A` drawn often, first and later, because a word
written exactly `A` after the first word is the one place the order
sequence differs from `key_tokens`.

* `orderF` against `ordered_stems`;
* `same` against `same_concept`, each text keyed by `Canonical.keyF` (no
  synonym), the order sequence `orderF` of the content;
* `accepts` against `Graph::name_accepts`: a graph holding the name's target
  as a Logic with id 1. The model reads nothing else of the name, so a case
  has no spelling for it, and no synonym row. The Rust side binds the text
  itself as the name, and for the cases marked `row` declares a synonym row
  from the text to the target's content: each was accepted until #402 and
  must change nothing;
* `actionKey` against `action_key`, on a text's canonical key and order
  sequence, and `readKey` against `StoredKey::of`, on action keys, plain
  keys, the action prefix with no tab after it and a scoped key;
* `outer` against `outer`: words of the vocabulary that are not identifiers,
  with final marks, quotes, backticks and round brackets put on from the
  inside out, and some marks inside. Both path tests are constantly false
  here, because `is_path_like` is Rust logic the model takes as a parameter;
  the Rust test first checks that no piece of an input that a round could
  reach is a path. The trim reads stems only to count words, so these
  inputs need no known stems, but none has an apostrophe, whose stem can be
  empty in Snowball and is not in `stem0`.

The kind `action` is `TextKind::Action` for a text, and for a stored
concept a Resource under its action key (`toRow`).

Not covered: `matchText` (`Graph::match_concept`), `nameOf`
(`Graph::name_for_text`), the load check and the re-key round, which the unit
tests in `src/graph/canonical/statement_tests.rs`,
`src/graph/graph/names/tests.rs` and `src/store/rekey.rs` exercise on the
model's examples.
-/
import LamboProofs.Statement.Spec
import OracleExport.Canonical

namespace Lambo.Oracle.Statement

open Lean Lambo.Canonical Lambo.Statement Lambo.Oracle

/-- One word of a text: `a` or `A` a quarter of the time, else a word of the
`Canonical` oracle's vocabulary in one of its spellings. -/
def genPiece : Gen String := do
  match ← below 8 with
  | 0 => return "A"
  | 1 => return "a"
  | _ => Canonical.genPiece

def genPieces : Gen (List String) := do many (← range 0 5) genPiece

/-- At least two words, so that two orders of them can differ. -/
def genSeveral : Gen (List String) := do many (← range 2 5) genPiece

/-- Pieces joined by separator runs, or with no separator where the
camelCase split will cut, sometimes padded. -/
def join (ps : List String) : Gen String := do
  let mut out := ""
  let mut first := true
  for p in ps do
    if first then
      out := p
      first := false
    else if Canonical.isLowerS out && Canonical.isUpperFirst p && (← chance 1 3) then
      out := out ++ p
    else
      out := out ++ (← pick (Canonical.seps false)) ++ p
  if ← chance 1 5 then return " " ++ out ++ "\t" else return out

/-- A word in another case, half of the time. -/
def respell (w : String) : Gen String := do
  match ← below 6 with
  | 0 => return w.toLower
  | 1 => return w.capitalize
  | 2 => return w.toUpper
  | _ => return w

/-- A text related to the pieces `ps`: the same words rejoined, respelled,
shuffled, with a function word added, or unrelated. -/
def genRelated (ps : List String) : Gen String := do
  match ← below 9 with
  | 0 => join ps
  | 1 => join (← ps.mapM respell)
  | 2 | 3 | 4 => join (← shuffle ps)
  | 5 => join (← shuffle (← ps.mapM respell))
  | 6 => join ((← pick Canonical.functionWords) :: ps)
  | _ => join (← genSeveral)

/-- Redraw until every stemmed word is known (`Canonical.stemsKnown`). -/
def known (g : Gen String) : Gen String := do
  for _ in [0:100] do
    let s ← g
    if Canonical.stemsKnown s then return s
  return ""

def kinds : List (String × Kind) :=
  [("entity", .entity), ("logic", .logic), ("constraint", .constraint),
   ("resource", .resource), ("observation", .observation), ("action", .action)]

instance : Inhabited (String × Kind) := ⟨("entity", .entity)⟩

/-- The order sequence of a string, as strings. -/
def order (s : String) : List String := (orderF stop0 stem0 s.toList).map String.ofList

/-- A typed text keyed by the canonical key, with no synonym. -/
def item (k : Kind) (s : String) : Item Text String :=
  { kind := k, key := keyF stop0 stem0 s.toList, content := s }

def ord (s : String) : List Token := orderF stop0 stem0 s.toList

structure SameCase where
  aKind : String × Kind
  a : String
  bKind : String × Kind
  b : String

def genSame : Gen SameCase := do
  let ps ← if ← chance 1 6 then genPieces else genSeveral
  return { aKind := ← pick kinds, a := ← known (join ps),
           bKind := ← pick kinds, b := ← known (genRelated ps) }

def SameCase.json (c : SameCase) : Json :=
  case
    (Json.mkObj [("a", toJson c.a), ("a_kind", toJson c.aKind.1),
      ("b", toJson c.b), ("b_kind", toJson c.bKind.1)])
    (toJson (same ord (item c.aKind.2 c.a) (item c.bKind.2 c.b)))

structure AcceptCase where
  kind : String × Kind
  text : String
  target : String
  row : Bool

def genAccept : Gen AcceptCase := do
  let ps ← if ← chance 1 8 then genPieces else genSeveral
  return { kind := ← pick kinds, text := ← known (join ps),
           target := ← known (genRelated ps), row := ← chance 1 2 }

def AcceptCase.json (c : AcceptCase) : Json :=
  let g : List (Concept Nat Text String) := [{ toItem := item .logic c.target, id := 1 }]
  case
    (Json.mkObj [("kind", toJson c.kind.1), ("row", toJson c.row), ("target", toJson c.target),
      ("text", toJson c.text)])
    (toJson (accepts ord g (item c.kind.2 c.text) ⟨1⟩))

/-- The stored key of an action whose text is `s`. -/
def actionKeyOf (s : String) : String :=
  String.ofList (actionKey (keyF stop0 stem0 s.toList) (orderF stop0 stem0 s.toList))

/-- A stored key to read back: an action key, a canonical key, the action
prefix before a canonical key (no tab, so no action key), or a scoped key. -/
def genStoredKey : Gen String := do
  let s ← known (do join (← genPieces))
  let key := String.ofList (keyF stop0 stem0 s.toList)
  match ← below 6 with
  | 0 | 1 | 2 => return actionKeyOf s
  | 3 => return key
  | 4 => return String.ofList actionPrefix ++ key
  | _ => return String.ofList scopedPrefix ++ key

def readKeyJson (k : String) : Json :=
  match readKey k.toList with
  | some (key, order) => toJson [String.ofList key, String.ofList order]
  | none => Json.null

/-- A word of a text for `outer`: no identifier, so no path. -/
def genOuterWord : Gen String := do
  match ← below 6 with
  | 0 => return "A"
  | 1 | 2 => Canonical.spell (← pick Canonical.functionWords)
  | _ => Canonical.spell (← pick (Canonical.stemWords.filter fun w => !w.contains '\''))

/-- One mark or pair around `s`, or padding, or a mark that is no pair. -/
def wrapOnce (s : String) : Gen String := do
  match ← below 12 with
  | 0 | 1 | 2 => return s ++ "."
  | 3 => return s ++ ","
  | 4 => return s ++ ";"
  | 5 => return "\"" ++ s ++ "\""
  | 6 => return "`" ++ s ++ "`"
  | 7 | 8 => return "(" ++ s ++ ")"
  | 9 => return " " ++ s ++ "\t"
  | 10 => return s ++ " ."
  | _ => return s ++ (← pick [")", "(", "\"", "..", "-", "_", "`"])

/-- A text for `outer`: up to four words, sometimes a comma or a bracketed
word inside, then up to five marks from the inside out. -/
def genOuter : Gen String := do
  let ws ← many (← range 0 4) genOuterWord
  let mut s := " ".intercalate ws
  if ← chance 1 4 then s := s ++ ", " ++ (← genOuterWord)
  if ← chance 1 6 then s := "(" ++ s ++ ") (" ++ (← genOuterWord) ++ ")"
  let n ← range 0 5
  for _ in [0:n] do
    s ← wrapOnce s
  return s

/-- `outer` with both path tests constantly false. -/
def outerOf (s : String) : String :=
  String.ofList (outer { inPair := fun _ => false, beforeMark := fun _ => false } stop0 stem0
    s.toList)

/-- Every vocabulary word the model stems here: the `Canonical` oracle's, and
`a`, which the order sequence keeps when it is written `A` after the first
word. -/
def stemmed : List String := Canonical.stemmed ++ ["a"]

def seed : UInt64 := 0x53544D54 -- "STMT"

def vectors : Vectors := run seed do
  let fixed := ["the store depends on the embedder", "migrate A to B", "migrate B to A",
    "A lease expires", "STORE HOLDS A LEASE", "store holds a lease", "the A", "A", "a", "",
    "planA wins", "A-a_A a", "the", "''s ''s A"].filter Canonical.stemsKnown
  let texts ← many 300 (known (do join (← genPieces)))
  let sames ← many 300 genSame
  let accepts ← many 300 genAccept
  let keyed ← many 200 (known (do join (← genPieces)))
  let storedKeys ← many 200 genStoredKey
  let outers ← many 400 genOuter
  let fixedOuter := ["Renew the writer lease.", "the flag is on.", "the A.", "\"the lease\"",
    "(Renew the lease).", "((lease))", "(a) (b)", "lease..", "cd .", "x = 1,", ";;", "(())",
    "No, changes are allowed.", " `lease`; ", ".", "\"\"", "()", "lease.-", "(lease", "lease)"]
  let fixedKeys := ["Action:v1:", "Action:v1:\t", "Action:v1:a\tb\tc", "action:v1:a\tb",
    "RepoResource:v1:[\"r\",\"a\\tb\"]", "a\tb", ""]
  return {
    model := "Statement", file := some "Statement/Spec.lean", seed
    notes := [
      "stop: Canonical.stop0 (STOPWORDS). stem: Canonical.stem0 (Canonical.stemTable, identity elsewhere). Every non-identifier token of every input is a stemTable word, a function word of the Canonical oracle's vocabulary or `a`, so stem0 is the real stemmer on these inputs (the Rust test checks rust-stemmers against tables.stem0).",
      "Inputs are ASCII plus U+00A0, U+2003, U+3000 and U+0085, which the invisible strip and NFC leave alone and which ASCII lowercasing covers.",
      "same: each text is keyed by Canonical.keyF with no synonym; ord is orderF of the content. Kinds are entity, logic, constraint, resource, observation, and action: for a text TextKind::Action, for a stored concept a Resource under its action key.",
      "actionKey: the action key of a text, from its Canonical.keyF key (no synonym) and its orderF sequence. readKey: null, or the canonical half and the order half of a key of the action form.",
      "accepts: g holds the target as a Logic with id 1, keyed by Canonical.keyF, and the name is bound to id 1. The model reads neither the name's spelling nor a synonym row. `row` is an instruction to the Rust test and no input of the model: the test binds the text itself as the name, and where `row` is true it declares a synonym row from the text to the target's content.",
      "outer: both path tests are constantly false; the Rust test checks that is_path_like refuses every piece of an input left by taking characters off its two ends. No input has an apostrophe."
    ]
    tables := [
      ("stem0", toJson (stemmed.map fun w => #[w, String.ofList (stem0 w.toList)]))
    ]
    fns := [
      { lean := "Lambo.Statement.orderF", rust := "graph::canonical::ordered_stems",
        cases := (fixed ++ texts).map fun s => case (toJson s) (toJson (order s)) },
      { lean := "Lambo.Statement.same", rust := "graph::canonical::same_concept",
        cases := sames.map SameCase.json },
      { lean := "Lambo.Statement.accepts", rust := "graph::graph::names::Graph::name_accepts",
        cases := accepts.map AcceptCase.json },
      { lean := "Lambo.Statement.actionKey", rust := "graph::stored_key::action_key",
        cases := (fixed ++ keyed).map fun s => case (toJson s) (toJson (actionKeyOf s)) },
      { lean := "Lambo.Statement.readKey", rust := "graph::stored_key::StoredKey::of",
        cases := (fixedKeys ++ storedKeys).map fun k => case (toJson k) (readKeyJson k) },
      { lean := "Lambo.Statement.outer", rust := "graph::canonical::outer",
        cases := (fixedOuter ++ outers).map fun s => case (toJson s) (toJson (outerOf s)) }
    ]
  }

end Lambo.Oracle.Statement

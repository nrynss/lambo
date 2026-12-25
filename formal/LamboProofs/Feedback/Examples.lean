/-
# Recall feedback: worked cases (#380)

Concrete cases, checked by `decide`, of the table in `Feedback/Spec.lean`,
which `src/feedback.rs` implements: each answer of `judge`, a restart, and what a handle that is drawn again after its eviction
does, which is why `one_accepted_per_handle` has its hypothesis. A docs page
may not cite this file.
-/

import LamboProofs.Feedback.Spec

namespace Lambo.Feedback

/-! ## The cases

A pick names a shown id in full or by its last digit, which stands for the 8
hex characters; the lifetime is 100. Agent `1` in session `1` recalls at time
`0` and is shown the ids `11`, `21` and `12`. -/

/-- A pick names an id: in full, or by its short form. -/
def exM (p i : Nat) : Bool := i == p || i % 10 == p

def exIssue : Op := .issue 7 1 1 0 [11, 21, 12]

/-- Each answer: a handle never issued; another
agent's, and another session's, answered as unknown; an id not shown; a short
pick two shown ids share; too late; and then the corrected feedback, which
the refusals did not use up. After it, the same again is a duplicate and
anything else is refused. -/
example :
    let st := run exM 100 [exIssue]
    (judge exM 100 st ⟨8, some 12, 0⟩ 1 1 5).1 = .unknownRecall ∧
    (judge exM 100 st ⟨7, some 12, 0⟩ 2 1 5).1 = .unknownRecall ∧
    (judge exM 100 st ⟨7, some 12, 0⟩ 1 2 5).1 = .unknownRecall ∧
    (judge exM 100 st ⟨7, some 13, 0⟩ 1 1 5).1 = .notShown ∧
    (judge exM 100 st ⟨7, some 1, 0⟩ 1 1 5).1 = .ambiguousPick ∧
    (judge exM 100 st ⟨7, some 12, 0⟩ 1 1 100).1 = .expired ∧
    (judge exM 100 st ⟨7, some 21, 0⟩ 1 1 5).1 = .accepted ∧
    (let st' := (judge exM 100 st ⟨7, some 21, 0⟩ 1 1 5).2
     st'.log = [⟨7, 1, 1, some 21, 0⟩] ∧
     (judge exM 100 st' ⟨7, some 21, 0⟩ 1 1 6).1 = .duplicate ∧
     (judge exM 100 st' ⟨7, some 12, 0⟩ 1 1 6).1 = .alreadyAnswered) := by decide

/-- After a restart every handle is unknown. -/
example : (judge exM 100 (run exM 100 [exIssue, .restart]) ⟨7, some 12, 0⟩ 1 1 5).1 =
    .unknownRecall := by decide

/-- `one_accepted_per_handle` needs its hypothesis. Handle `7` is answered and
evicted, then drawn again for a later recall of the same agent; a retry of the
old message is accepted on the wrong recall, and the log has two records for
one handle. So a handle is random bits and not a counter that starts again. -/
example :
    let old : Op := .judge ⟨7, some 12, 0⟩ 1 1 5
    (run exM 100 [exIssue, old, .evict 7, .issue 7 1 1 50 [12, 30], old]).log =
      [⟨7, 1, 1, some 12, 0⟩, ⟨7, 1, 1, some 12, 0⟩] := by decide

end Lambo.Feedback

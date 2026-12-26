# Reads of the evaluation side

Every read of the evaluation side is logged here, as section 11 of `PROTOCOL.md` asks: the date, the revision of the code, the claim it was read for and what was changed afterwards. The calibration side may be read freely, and its runs are not numbered here. Two had been made before the evaluation side was first scored (entry 2): one with the fixture embedder, whose vectors are a hash of the text, to see that the files load, and one with BGE-M3 on 2026-12-26, which set the bars of entry 2 (`evidence/issue-190-blind/runs/calibration.json`).

## 1. Which questions do not stand alone (2026-12-25)

- **Code:** none was measured. The files were those of commit `d53392e1`, whose questions, labels, corpus and groups are the frozen ones.
- **Read for:** the claim in section 11 of `PROTOCOL.md` that 20 of the 602 questions cannot be understood without the issue they came from.
- **What was read:** the id and the text of all 602 questions, both sides mixed, by one model (`claude-opus-5-6`). The criterion was written down before the read and the list was fixed before any side or kind was looked up. One thing was known beforehand: the review comment that started this had named five of the questions, and had said that three of them count as agreed `no_answer`.
- **Changed afterwards:** the list, the criterion and the counts were added to `PROTOCOL.md` (revision 4) and to `../README.md`. No question, label or kind changed, and no constant or engine code was chosen or changed with knowledge of this read.

## 2. Three rules for "nothing stored answers this" (2026-12-26)

- **Code:** commit `b3cad8c1`, with the program built from `6d7b387a`, whose sources are the same; its SHA-256 is `7d44242e19603911afe4a351791c4434fe8580950241ded12fa11c2cec5693d4`. One run, started at 21:24:32 +0530, after `evidence/issue-190-blind/PLAN.md` had closed. No run failed before it. The report is `evidence/issue-190-blind/runs/evaluation.json`.
- **Read for:** the claims of #174 that a split-conformal bar, set on the agreed `no_answer` questions of the calibration side, tells "nothing stored answers this" on questions nobody tuned on, for three rules fixed beforehand and measured in this one read: a bar on recall's best BM25 and one on its best cosine at α = 0.05 each, answered when either is passed; a bar on recall's `noisy-or-v0` confidence at α = 0.10; and a bar on the best cosine alone at α = 0.10; all under candle BGE-M3, with the false and the lost answers in four counts and the retrieval of the answerable questions.
- **What was read:** the 96 concepts of the side and its 196 agreed `no_answer`, agreed `answerable` and `disputed` questions, by the program. The report holds counts, rates, quantiles and sorted group pairs, and no text, no id of a question and no question's score by name.
- **Result:** "cannot say" for each of the three rules. The numbers are in `evidence/issue-190-blind/README.md`; they are labelled by two models of one family (Claude); model labels, not audited.
- **Changed afterwards:** nothing in the engine and no constant. From here on this side has been seen for all three rules. A rule, a bar, an α or a score that is chosen with knowledge of this result has this side as development data, and the entry of that choice must say so.

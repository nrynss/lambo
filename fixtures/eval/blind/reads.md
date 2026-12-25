# Reads of the evaluation side

Every read of the evaluation side is logged here, as section 11 of `PROTOCOL.md` asks: the date, the revision of the code, the claim it was read for and what was changed afterwards. No embedding, score or recall result has been computed on the slice yet.

## 1. Which questions do not stand alone (2026-12-25)

- **Code:** none was measured. The files were those of commit `d53392e1`, whose questions, labels, corpus and groups are the frozen ones.
- **Read for:** the claim in section 11 of `PROTOCOL.md` that 20 of the 602 questions cannot be understood without the issue they came from.
- **What was read:** the id and the text of all 602 questions, both sides mixed, by one model (`claude-opus-5-6`). The criterion was written down before the read and the list was fixed before any side or kind was looked up. One thing was known beforehand: the review comment that started this had named five of the questions, and had said that three of them count as agreed `no_answer`.
- **Changed afterwards:** the list, the criterion and the counts were added to `PROTOCOL.md` (revision 4) and to `../README.md`. No question, label or kind changed, and no constant or engine code was chosen or changed with knowledge of this read.

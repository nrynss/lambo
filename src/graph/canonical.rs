//! Canonicalization pipeline — spec §7.1 steps 1–5.
//!
//! Steps, in order:
//! 1. Normalize — erase invisible codepoints, Unicode **NFC** (composed and
//!    decomposed spellings of the same word must not become two concepts),
//!    trim the outside marks of the whole text ([`outer`], #374), split
//!    camelCase boundaries, split `[-_ ]` + whitespace, lowercase, strip
//!    stopwords (`STOPWORDS`, pinned to the fixture convention
//!    `scripts/gen-fixtures.py`). See [`key_tokens`] for why NFC and not
//!    NFKC.
//! 2. Stem — Snowball English (Porter2, not the original Porter algorithm)
//!    via `rust-stemmers` (`Algorithm::English`), the only stemmer. Spec
//!    §7.1's "Porter only" cut the configurable `snowball` option and custom
//!    `stem_fn`s, not this algorithm.
//!    Identifier tokens are not stemmed (#148), and empty stems are dropped
//!    (#301).
//! 3. Token-sort → canonical key (sorted stems joined with single spaces).
//! 4. Synonym resolution — **direct lookup only**: no transitivity, no chains,
//!    no merge token. Pinned ordering (fixtures.rs + `gen-fixtures.py`): the RAW
//!    input string (trimmed, as-is) is looked up BEFORE normalization —
//!    `"register_user"` → synonym `"create_user"` → key `"creat user"`.
//! 5. Match against existing `canonical_key` — [`canonicalize`] returns
//!    [`CanonicalizeResult::Matched`] when a concept in the graph carries the
//!    key, else [`CanonicalizeResult::Unmatched`]. Step 6 (hybrid/vector match,
//!    `Semantic` edges) is not this module's — the caller decides on `Unmatched`.
//!
//! Ordering note: the camelCase split must see the ORIGINAL case. Lowercasing
//! first would destroy the boundary (`"UserSchema"` → `"userschema"`, one token),
//! contradicting the fixture row `camelcase` → `"schema user"`. `gen-fixtures.py`
//! currently lowercases before splitting (a latent drift in that script); the
//! checked-in cases table is the frozen truth and this module matches it.
//!
//! Pure by design (the graph owns no lock, spec §6.4): [`key_tokens`] and
//! [`canonical_key`] have no `Graph` dependency, and [`canonicalize`] only reads
//! through `Graph::synonym` (the graph's own storage — no new synonym storage
//! here).

use std::collections::HashSet;
use std::sync::LazyLock;

use rust_stemmers::{Algorithm, Stemmer};
use unicode_normalization::UnicodeNormalization;

use crate::graph::{ConceptMatch, Graph};
use crate::types::{Concept, ConceptType, LamboError, NodeId};

/// Stopwords stripped during normalization — pinned to the fixture convention
/// (`scripts/gen-fixtures.py` `STOPWORDS`).
const STOPWORDS: [&str; 13] = [
    "the", "a", "an", "for", "of", "at", "in", "to", "on", "and", "or", "is", "are",
];

/// Test-only alias of [`STOPWORDS`], for `crate::formal_constants_tests`
/// (#291): `formal/LamboProofs/Canonical.lean` hard-codes the list.
#[cfg(test)]
pub(crate) mod formal_pins {
    pub(crate) const STOPWORDS: [&str; 13] = super::STOPWORDS;
}

/// Shared Snowball English (Porter2) stemmer — created once, reused for every
/// call.
static STEMMER: LazyLock<Stemmer> = LazyLock::new(|| Stemmer::create(Algorithm::English));

/// Codepoints that render as nothing, or as an empty cell — the single authority
/// on "invisible" for the whole codebase.
///
/// # Why one table with two consumers
///
/// An invisible codepoint is dangerous in two unrelated ways, and the two need
/// opposite treatments:
///
/// * **Concealment / reordering.** A `U+202E` RIGHT-TO-LEFT OVERRIDE in a
///   concept's `content` survives human review of a recall context block while
///   changing what the model reads. Nothing legitimate needs it, so
///   [`crate::surface::validate::check_size`] **refuses** it at the surface.
/// * **Key forking.** An invisible codepoint that a *human cannot see* still
///   sits inside a token, defeats the stemmer, and yields an unrelated canonical
///   key. `"billing retries change"` and `"billing\u{200D} retries change"`
///   render identically and used to produce `"bill chang retri"` and
///   `"billing\u{200d} chang retri"` — two concepts that canonization can never
///   merge, and that the partial unique index never sees collide. That is a
///   duplicate/shadow-concept vector, and refusing the character is not the only
///   cure: erasing it *before tokenizing* makes the key invariant under it.
///
/// So this table is the **strip** set — [`key_tokens`] removes every
/// codepoint in it, so no invisible character can ever fork a key — and
/// [`crate::surface::validate`] refuses the whole table **except**
/// [`TEXT_REQUIRED_INVISIBLE`]. The two rules compose: whatever a caller is
/// allowed to store cannot affect a key, and whatever could affect a key cannot
/// be stored. One table means the two cannot drift apart.
///
/// # Scope
///
/// Unicode general category *Cf* as of Unicode 16 (bidi controls, the zero-width
/// family, the BOM, the deprecated format controls, the whole `U+E0000–U+E007F`
/// TAGS block including its unassigned holes — a superset costs nothing and
/// survives future assignments), **plus** two classes that are not *Cf* and were
/// therefore missed entirely by the first pass:
///
/// * the *filler* codepoints, which are category `Lo`/`Mn` but render blank:
///   `U+115F`, `U+1160`, `U+3164`, `U+FFA0` (`U+3164` HANGUL FILLER is the
///   canonical real-world invisible-smuggling codepoint) and `U+17B4`/`U+17B5`;
/// * `U+2800` BRAILLE PATTERN BLANK, which occupies width but paints nothing.
///
/// It also covers every **unassigned** `Default_Ignorable_Code_Point`
/// (`U+2065`, `U+FFF0–U+FFF8`, `U+E0080–U+E00FF`, `U+E01F0–U+E0FFF`): Unicode
/// requires renderers to show nothing for them, so they meet the same
/// invisibility criterion, and a superset survives future assignments. The
/// Mongolian free variation selectors (`U+180B–U+180D`, `U+180F`) are listed
/// too, as text-required (below). This is finding V1 of the t8.2-t8.3 review:
/// fixed on 2026-08-15 (`c95a014`, `aac5cd5`), silently reverted the same day
/// by `9686b40`, and re-landed in #25.
///
/// Arabic number-formatting signs (`U+0600–U+0605`, `U+06DD`, `U+070F`,
/// `U+0890–U+0891`, `U+08E2`) are *Cf* but deliberately **absent**: they prefix
/// digits in ordinary Arabic text, carry no direction or concealment capability,
/// and are not invisible — they render as a mark over the digits they govern.
/// `U+061C` ARABIC LETTER MARK *is* listed; it is a bidi control.
///
/// Refusing the fillers costs archaic Hangul jamo-filler sequences and braille
/// written with explicit blank cells. Both are outside what a concept's content
/// is for, and the alternative — leaving the one codepoint most used for
/// invisible smuggling accepted — is worse.
///
/// Ascending and non-overlapping; `invisible_table_is_ordered_and_disjoint`
/// pins that so a future edit cannot make a range unreachable.
pub const INVISIBLE_RANGES: &[(char, char)] = &[
    ('\u{00AD}', '\u{00AD}'),   // SOFT HYPHEN
    ('\u{034F}', '\u{034F}'),   // COMBINING GRAPHEME JOINER (blocks composition)
    ('\u{061C}', '\u{061C}'),   // ARABIC LETTER MARK (bidi)
    ('\u{115F}', '\u{1160}'),   // HANGUL CHOSEONG / JUNGSEONG FILLER — blank
    ('\u{17B4}', '\u{17B5}'),   // KHMER VOWEL INHERENT AQ / AA — blank
    ('\u{180B}', '\u{180F}'),   // MONGOLIAN FREE VARIATION SELECTORS 1–4 + VOWEL SEPARATOR
    ('\u{200B}', '\u{200D}'),   // ZERO WIDTH SPACE, ZWNJ, ZWJ
    ('\u{200E}', '\u{200F}'),   // LEFT-TO-RIGHT / RIGHT-TO-LEFT MARK
    ('\u{202A}', '\u{202E}'),   // LRE, RLE, PDF, LRO, RLO — the U+202E family
    ('\u{2060}', '\u{206F}'),   // WORD JOINER, invisible operators, U+2065, isolates, deprecated
    ('\u{2800}', '\u{2800}'),   // BRAILLE PATTERN BLANK
    ('\u{3164}', '\u{3164}'),   // HANGUL FILLER — the classic smuggling codepoint
    ('\u{FE00}', '\u{FE0F}'),   // VARIATION SELECTORS 1–16 (VS16 = emoji presentation)
    ('\u{FEFF}', '\u{FEFF}'),   // ZERO WIDTH NO-BREAK SPACE / BOM
    ('\u{FFA0}', '\u{FFA0}'),   // HALFWIDTH HANGUL FILLER
    ('\u{FFF0}', '\u{FFFB}'),   // unassigned (Default_Ignorable) + interlinear annotation
    ('\u{110BD}', '\u{110BD}'), // KAITHI NUMBER SIGN
    ('\u{110CD}', '\u{110CD}'), // KAITHI NUMBER SIGN ABOVE
    ('\u{13430}', '\u{1343F}'), // Egyptian Hieroglyph format controls
    ('\u{1BCA0}', '\u{1BCA3}'), // shorthand format controls
    ('\u{1D173}', '\u{1D17A}'), // musical format controls
    ('\u{E0000}', '\u{E00FF}'), // TAGS block (invisible ASCII smuggling) + unassigned
    ('\u{E0100}', '\u{E01EF}'), // VARIATION SELECTORS SUPPLEMENT
    ('\u{E01F0}', '\u{E0FFF}'), // unassigned (Default_Ignorable) to the end of the plane-14 block
];

/// The subset of [`INVISIBLE_RANGES`] that legitimate text genuinely needs, and
/// which the surface therefore still **accepts** into stored content.
///
/// * `U+200C` ZERO WIDTH NON-JOINER and `U+200D` ZERO WIDTH JOINER are
///   orthographically required in Persian and several Indic scripts and are the
///   glue in emoji ZWJ sequences (`👨‍👩‍👧`).
/// * `U+FE00–U+FE0F` and `U+E0100–U+E01EF` variation selectors pick a glyph
///   form; `U+FE0F` is what makes `❤️` render as an emoji rather than a dingbat.
/// * `U+034F` COMBINING GRAPHEME JOINER separates grapheme clusters in a handful
///   of orthographies and collation contexts.
/// * `U+180B–U+180D` and `U+180F` MONGOLIAN FREE VARIATION SELECTORS pick a
///   Mongolian glyph form, as the variation selectors do elsewhere.
///
/// None of them can reorder or conceal a visible character — they only join,
/// separate or restyle adjacent glyphs — so the concealment half of the threat
/// does not apply. The key-forking half does, and is handled by the fact that
/// [`key_tokens`] strips them like everything else in the table: they are
/// preserved in `content` and erased from `canonical_key`.
pub const TEXT_REQUIRED_INVISIBLE: &[(char, char)] = &[
    ('\u{034F}', '\u{034F}'),
    ('\u{180B}', '\u{180D}'),
    ('\u{180F}', '\u{180F}'),
    ('\u{200C}', '\u{200D}'),
    ('\u{FE00}', '\u{FE0F}'),
    ('\u{E0100}', '\u{E01EF}'),
];

fn in_ranges(c: char, ranges: &[(char, char)]) -> bool {
    ranges.iter().any(|&(lo, hi)| c >= lo && c <= hi)
}

/// Is `c` invisible — see [`INVISIBLE_RANGES`]? Stripped by
/// [`key_tokens`]; refused by the surface unless
/// [`is_text_required_invisible`].
pub fn is_invisible(c: char) -> bool {
    in_ranges(c, INVISIBLE_RANGES)
}

/// Is `c` one of the invisible codepoints legitimate text needs — see
/// [`TEXT_REQUIRED_INVISIBLE`]?
pub fn is_text_required_invisible(c: char) -> bool {
    in_ranges(c, TEXT_REQUIRED_INVISIBLE)
}

/// Insert a space at every lower→upper (camelCase) boundary, on the ORIGINAL
/// case. Matches the fixture convention `([a-z])([A-Z]) -> \1 \2`, applied before
/// lowercasing so the boundary survives (`"UserSchema"` → `"User Schema"`).
fn split_camel_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    let mut prev_lower = false;
    for c in s.chars() {
        if prev_lower && c.is_ascii_uppercase() {
            out.push(' ');
        }
        prev_lower = c.is_ascii_lowercase();
        out.push(c);
    }
    out
}

/// Spec §7.1 steps 1–2 — normalize + stem: the words that decide identity.
/// The canonical key ([`canonical_key`], `canonicalize`), and so the name
/// key and the key half of an action key, are these words sorted. Whatever
/// changes them changes stored keys and needs a re-key in `lambo provision`.
/// Recall's keyword index reads [`normalize_tokens`] instead (#374).
///
/// **Invisible codepoints stripped and Unicode NFC first**, then trim the
/// outside marks of the whole text ([`outer`]), split
/// camelCase boundaries on the original case, split on `-`, `_` and
/// whitespace, lowercase, drop stopwords, stem with Snowball
/// English (Porter2) except identifier tokens, and drop empty stems. The
/// camelCase split comes before lowercasing, which would erase the boundary
/// (module docs, ordering note). NO sort, NO synonym
/// lookup, NO join (those are [`canonical_key`]'s job). Pure — no `Graph`
/// dependency.
///
/// ## Why NFC
///
/// `"café"` composed (NFC, `é` = U+00E9) and decomposed (NFD, `e` + U+0301) are
/// different byte strings and were therefore different canonical keys — so the
/// same word typed by two agents on two platforms produced two concepts that
/// canonicalization could never merge. macOS filesystems hand back NFD while
/// most editors and HTTP clients emit NFC, so both reach the same session.
/// Normalizing at the head of the tokenizer (`written`) fixes **both**
/// `canonical_key` paths, [`canonicalize`] included, and recall's keyword
/// index with them: [`normalize_tokens`] starts from the same head, so a
/// composed and a decomposed spelling are one key and one search term. Key
/// and search term are not the same words otherwise (#374): the index trims
/// punctuation at the edges of every word, and the key only the outside
/// marks of the whole text ([`outer`]).
///
/// NFC, not NFKC: NFKC folds compatibility characters (`ﬁ` → `fi`, `²` → `2`,
/// full-width forms to ASCII), which changes what the content *says*. Canonical
/// equivalence is the property we need — same character, same bytes — and it is
/// the only one that is lossless.
///
/// Pure ASCII is a fixed point of NFC, so every committed fixture and every
/// pinned canonicalization case is byte-identical through this change.
///
/// The raw synonym lookup in [`canonical_key`] / [`canonicalize`] stays
/// byte-exact on the trimmed input (the pinned contract: synonym
/// keys must match the raw call-site spelling, case included). A synonym key and
/// a call site that disagree about composition therefore miss each other — the
/// same shape as the existing case-sensitivity, and not widened here. A synonym
/// miss is harmless: the raw text falls through to this function and is
/// normalized anyway.
///
/// ## Why invisible characters are stripped first
///
/// [`INVISIBLE_RANGES`] is erased **before** NFC, so the key is invariant under
/// every codepoint a reviewer cannot see. Two texts that render identically
/// therefore always produce the same key, which is what stops an invisible
/// character from forking one concept into two permanently unmergeable ones.
///
/// Before NFC rather than after, because `U+034F` COMBINING GRAPHEME JOINER
/// exists precisely to *block* composition: stripping it first lets the
/// surrounding sequence compose normally, where stripping afterwards would leave
/// an already-blocked decomposition behind.
///
/// Pure ASCII contains none of these, so every committed fixture and every
/// pinned canonicalization case is byte-identical through this change — the same
/// argument the NFC change above rests on.
///
/// ## Identifier tokens are not stemmed (#148)
///
/// A token containing an ASCII digit, `/` or `.` is an identifier (a hash, a
/// short id, a version, a path, a file name), not an English word, and is
/// kept as it is after lowercasing. Stemming it merged distinct identifiers:
/// the stemmer drops a trailing `e`, so `2122de39e47e` and
/// `2122de39e47` were one key and one concept. This is a deliberate, approved
/// change to spec section 7.1 step 2; `lambo provision` re-keys stored
/// concepts written under the old rule (see [`legacy_canonical_key`]).
///
/// ## Empty stems are dropped (#301)
///
/// The stemmer can return the empty string (`''s` stems to `""`: the
/// prelude drops the leading apostrophe and the possessive step removes
/// `'s`). Such a stem is dropped, so a key never has a leading, trailing or
/// doubled space: `''s-lease` keys as `leas` (the key of `lease`), not
/// `" leas"`, and an input whose stems are all empty keys as the empty key,
/// which `name_key`, `derive` and `record_action` refuse. Text without an
/// empty stem keys exactly as before (Lean `Canonical.keyF_eq_key`,
/// `Canonical.keyF_tidy`).
///
/// ## The outside marks are trimmed first (#374)
///
/// The words are read from [`outer`] of the text: without a final `.`, `,`
/// or `;` and without one pair of quotes, backticks or round brackets around
/// everything. So `renew the lease.` and `renew the lease` have one key.
/// Marks inside the text stay on their words, and so does an outside mark
/// that [`outer`] leaves.
pub fn key_tokens(content: &str) -> Vec<String> {
    untrimmed_key_tokens(&outer(content))
}

/// [`key_tokens`] of a text as written, without [`outer`]: the rule from
/// #301 up to #374.
fn untrimmed_key_tokens(content: &str) -> Vec<String> {
    let mut out = tokens(content, true);
    out.retain(|t| !t.is_empty());
    out
}

/// A mark that ends a text, which [`outer`] takes off: `.`, `,`, `;` and
/// the marks of other scripts that do the same work. Not `?`, `!` or `:`:
/// a question is not its assertion, `vec!` is not `vec`, and `C:` is not `C`.
/// Not an ellipsis either, which can mark a text that was cut short.
const FINAL_MARKS: &[char] = &['.', ',', ';', '。', '，', '；', '、', '।', '۔', '،', '؛'];

/// The quote pairs [`outer`] takes off, opening and closing character.
/// Round brackets are the seventh pair; they may nest, so they are tested
/// for balance instead.
const QUOTE_PAIRS: &[(char, char)] = &[
    ('"', '"'),
    ('`', '`'),
    ('\'', '\''),
    ('“', '”'),
    ('‘', '’'),
    ('«', '»'),
];

/// The most rounds [`outer`] takes. A text with more outside marks than
/// this is read as typed, so the work on a text of marks alone is bounded
/// by this many passes over it and never grows with the square of its
/// length.
pub const MAX_OUTER_ROUNDS: usize = 32;

/// Which step of [`outer`] made a candidate.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OuterStep {
    /// A final mark came off.
    Mark,
    /// A pair of quotes or brackets came off.
    Pair,
}

/// The text identity reads (#374): `content` without invisible codepoints,
/// in NFC, trimmed of whitespace, and without its outside marks. The
/// canonical key ([`key_tokens`]), the order sequence ([`ordered_stems`]),
/// a durable name's key and both halves of an action key are all read from
/// this text. Lean: `Statement.outer`
/// (`formal/LamboProofs/Statement/Spec.lean`).
///
/// One round takes off either
///
/// * a final mark (`FINAL_MARKS`: `.`, `,`, `;`, and `。 ， ； 、 । ۔ ، ؛`)
///   that has a character before it; a `.` stays after another `.`, a `/`,
///   a `\` or whitespace (`./...`, `HEAD..`, `docs/.`, `cd .`); or
/// * one pair around everything: quotes (`"…"`, `` `…` ``, `'…'`, `“…”`,
///   `‘…’`, `«…»`) with no such quote inside, or round brackets whose inside
///   balances.
///
/// Rounds repeat until none applies. A round is undone, and the trim stops,
/// when
///
/// * **a word would be lost**: the order sequence would get shorter, because
///   the word at the edge becomes a stopword or an empty stem. So
///   `the flag is on.`, `` `or` `` and `a.` stay as typed, and so do quotes
///   around a text that starts or ends with a stopword
///   (`"the lease is safe"`). A mark that stands alone is a word too, so a
///   mark with whitespace, `-` or `_` between it and the text never comes
///   off, and neither does a pair with one just inside it: `renew lease ;`,
///   `( renew lease )`, `« Renouveler le bail »`;
/// * **the key would become empty** (`the A.`); so a text that has a key
///   keeps one;
/// * **a path would be left**: a pair never comes off anything
///   [`is_path_like`](crate::graph::resource::is_path_like) accepts, and a
///   final mark never comes off such a text that holds no whitespace. So
///   `src/foo.rs.` and a path in backticks are not the file's label, while
///   `the lease is in src/foo.rs.` loses its full stop.
///
/// Marks inside the text are never touched, so `No, changes are allowed`
/// and `No changes are allowed` stay two texts.
///
/// **Known limits.** A final mark or a pair that is part of a literal comes
/// off too: `x = 1.` is `x = 1`, `"null"` is `null`, `(1,)` is `1`,
/// `example.com.` is `example.com`, `pytest --rootdir=.` is
/// `pytest --rootdir=`. `./my notes.md.` is the path
/// `./my notes.md`, because a sentence that starts with a path must lose its
/// full stop. `TCP/IP.` keeps its full stop, because slash prose without
/// whitespace is path-like. Quotes and brackets stay around a text that
/// starts or ends with a stopword, or that starts with an anchored path
/// (`"./run.sh starts the tests"`). A spaced mark or pair stays, as above,
/// and so does every pair that is not in the list: `„…“`, `»…«`, the
/// full-width `（…）`.
///
/// **Bound.** At most [`MAX_OUTER_ROUNDS`] rounds. A text that would take
/// more is read as typed (trimmed of whitespace only), so the function is
/// still idempotent, and `x` followed by 33 semicolons is not `x`.
///
/// Whatever changes this changes stored keys and needs a re-key in
/// `lambo provision`.
pub fn outer(content: &str) -> String {
    outer_rounds(&normal_form(content)).0.to_string()
}

/// [`outer`] on text that is already without invisible codepoints and in
/// NFC, and the number of rounds it tried: at most [`MAX_OUTER_ROUNDS`]
/// plus one.
fn outer_rounds(text: &str) -> (&str, usize) {
    let typed = text.trim();
    let mut t = typed;
    let mut rounds = 0;
    // Every accepted round keeps the number of words, so each candidate is
    // compared with the text as typed.
    let mut words = None;
    while let Some((cand, step)) = outer_candidate(t) {
        rounds += 1;
        let words = *words.get_or_insert_with(|| word_stats(typed).0);
        let (cand_words, keyed) = word_stats(cand);
        let cand = cand.trim();
        let path = crate::graph::resource::is_path_like(cand)
            && (step == OuterStep::Pair || !cand.contains(char::is_whitespace));
        if cand_words != words || !keyed || path {
            break;
        }
        if rounds > MAX_OUTER_ROUNDS {
            return (typed, rounds);
        }
        t = cand;
    }
    (t, rounds)
}

/// The candidate of one round of [`outer`] on trimmed text: the text
/// without its final mark, else the inside of the pair around it. Lean:
/// `Statement.dropFinal`, `Statement.unwrap`.
fn outer_candidate(t: &str) -> Option<(&str, OuterStep)> {
    let mut chars = t.chars();
    let last = chars.next_back()?;
    let before = chars.next_back()?;
    let body = &t[..t.len() - last.len_utf8()];
    if FINAL_MARKS.contains(&last) {
        let stays = last == '.' && (matches!(before, '.' | '/' | '\\') || before.is_whitespace());
        return (!stays).then_some((body, OuterStep::Mark));
    }
    let first = t.chars().next()?;
    let inner = &body[first.len_utf8()..];
    let quoted = QUOTE_PAIRS
        .iter()
        .any(|&(open, close)| first == open && last == close && !inner.contains([open, close]));
    let bracketed = first == '(' && last == ')' && {
        let mut depth = 0usize;
        inner.chars().all(|c| match c {
            '(' => {
                depth += 1;
                true
            }
            ')' => depth.checked_sub(1).map(|d| depth = d).is_some(),
            _ => true,
        }) && depth == 0
    };
    (quoted || bracketed).then_some((inner, OuterStep::Pair))
}

/// What [`outer`] asks of a candidate: how many words its order sequence
/// has ([`untrimmed_ordered_stems`]), and whether it has a key token
/// ([`untrimmed_key_tokens`]). `text` is without invisible codepoints and
/// in NFC.
fn word_stats(text: &str) -> (usize, bool) {
    let mut ordered = 0;
    let mut keyed = false;
    for (i, word) in split_camel_case(text)
        .split(is_separator)
        .filter(|t| !t.is_empty())
        .enumerate()
    {
        let lower = word.to_lowercase();
        let stop = STOPWORDS.contains(&lower.as_str());
        if stop && !(i > 0 && word == "A") {
            continue;
        }
        if !is_identifier_token(&lower) && STEMMER.stem(&lower).is_empty() {
            continue;
        }
        ordered += 1;
        keyed |= !stop;
    }
    (ordered, keyed)
}

/// Characters dropped from the start of a word by [`normalize_tokens`]:
/// quotes, opening brackets, dashes, and the marks that end the clause
/// before the word. A leading `.`, `:`, `!` and `?` stay (`.env`, `./x`,
/// `::1`, `!enabled`), and so do `# + $ % @ ~ < > * / =`.
const SEARCH_LEAD: &[char] = &[
    '"', '\'', '`', '“', '”', '„', '‘', '’', '‚', '«', '»', '‹', '›', '(', '[', '{', '¿', '¡', '…',
    '—', '–', '―', ',', ';',
];

/// Characters dropped from the end of a word by [`normalize_tokens`]:
/// sentence and clause marks, quotes, closing brackets and dashes.
/// `# + $ % @ ~ < > * / =` stay (`C#`, `50%`).
const SEARCH_TRAIL: &[char] = &[
    '.', ',', ';', ':', '!', '?', '"', '\'', '`', '“', '”', '„', '‘', '’', '‚', '«', '»', '‹', '›',
    ')', ']', '}', '…', '—', '–', '―', '。', '，', '、', '；', '：', '！', '？',
];

/// The terms recall's keyword index reads from a text, for stored content
/// and for a query alike (`src/graph/index.rs`). Never an input to a
/// canonical key, an order sequence, an action key or a name key: those read
/// [`key_tokens`] and [`ordered_stems`] (#374).
///
/// The text is split as [`key_tokens`] splits it (invisible codepoints
/// stripped, NFC, camelCase split, split on `-`, `_` and whitespace), but
/// without the trim of the whole text ([`outer`]); instead each word
/// loses the punctuation at its edges (`SEARCH_LEAD`, `SEARCH_TRAIL`)
/// before it is lowercased, tested as a stopword, tested as an identifier
/// and stemmed. So `lease.`, `(lease)` and `"leases",` are all the term
/// `leas`, which the query `lease` or `leases` matches; without the trim a
/// final full stop made the last word of a sentence an identifier
/// ([`is_identifier_token`]), stored unstemmed with the stop attached, and
/// no query word matched it.
///
/// Only edges are trimmed, so `v0.5.0`, `src/main.rs` and `2001:db8::/32`
/// stay whole, and `main.rs.` is `main.rs`. A word that is only marks
/// (`—`, `...`) gives no term. An opening bracket at the end of a word and a
/// closing one at its start stay: `foo()` is the term `foo(` on both sides.
/// A mark in neither list stays too, so the query `lease` does not match
/// Markdown's `**lease**`, the full-width `（lease）` and `lease．`, or
/// `「lease」`.
///
/// Pure, with no `Graph` dependency, so the index can tokenize without one.
///
/// This rule only ranks. It may be loose where the key may not: two texts
/// with the same terms are still two concepts unless their keys and word
/// orders are equal.
pub fn normalize_tokens(content: &str) -> Vec<String> {
    written(content)
        .split(is_separator)
        .map(|w| {
            w.trim_start_matches(SEARCH_LEAD)
                .trim_end_matches(SEARCH_TRAIL)
        })
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .filter(|t| !STOPWORDS.contains(&t.as_str()))
        .map(|t| {
            if is_identifier_token(&t) {
                t
            } else {
                STEMMER.stem(&t).into_owned()
            }
        })
        .filter(|t| !t.is_empty())
        .collect()
}

/// Whether `token` is identifier-like and therefore not stemmed (#148).
pub fn is_identifier_token(token: &str) -> bool {
    token
        .chars()
        .any(|c| c.is_ascii_digit() || c == '/' || c == '.')
}

/// NFC, lowercase, fold every run of `_`, `-` and whitespace to one space,
/// trim. NFC first, so a composed and a decomposed accent fold alike, as
/// they do in the canonical key. The text the identifier guards compare
/// (`canon alias-preview --similar`, #178; hybrid merge, #193).
pub fn fold(content: &str) -> String {
    let mut out = String::with_capacity(content.len());
    let mut gap = false;
    for c in content.nfc() {
        if c == '_' || c == '-' || c.is_whitespace() {
            gap = true;
            continue;
        }
        if gap && !out.is_empty() {
            out.push(' ');
        }
        gap = false;
        out.extend(c.to_lowercase());
    }
    out
}

/// The maximal runs of ASCII digits, in order.
pub fn digit_runs(s: &str) -> Vec<&str> {
    s.split(|c: char| !c.is_ascii_digit())
        .filter(|r| !r.is_empty())
        .collect()
}

/// The identifier-shaped tokens of folded text ([`fold`]), in order. Splits
/// on spaces only, so `v0.5.0` and `src/main.rs` stay whole.
pub fn identifier_tokens(folded: &str) -> Vec<&str> {
    folded
        .split(' ')
        .map(|t| t.trim_matches(|c: char| !c.is_alphanumeric() && c != '/' && c != '.'))
        .map(|t| t.trim_end_matches('.'))
        .filter(|t| !t.is_empty() && is_identifier_token(t))
        .collect()
}

/// The comparisons written before a number, in order (#374): for each number
/// with a `<`, `>`, `<=`, `>=`, `≤` or `≥` before it, with or without
/// whitespace between, that comparison and the number. `<=` is `≤` and `>=`
/// is `≥`. The number is a run of ASCII digits as written, with one `.`, a
/// `-` or both directly before it (`.05`, `-5`, `-.5`). Read from the text
/// itself, not from [`fold`]ed text, which turns a `-` into a space.
///
/// [`identifier_tokens`] trims the operator off, so without this `limit <5`
/// and `limit >5` name the same identifiers. A comparison only ever makes
/// [`same_identifiers`] refuse; where there is none, the guard answers as it
/// did before.
///
/// * Only those six are comparisons. An arrow (`->`, `<-`) and every other
///   run of `<`, `>`, `=`, `≤` and `≥` (`=>`, `<<`, `>>`, `=`, `==`, `<=>`)
///   is none, so `raised from 512 -> 1024` and `raised from 512 to 1024` name
///   the same identifiers. `=>5` and `>=5` do not: one side has a comparison.
/// * `<-5` is read as the arrow, so it has no comparison. `< -5`, `>-5` and
///   `<=-5` compare with `-5`.
/// * What stands before the operator is not looked at, except for the `-` of
///   an arrow: `a<5`, `Vec<5>` and `<5e3` all give `<` with `5`. So a `>`
///   that closes a type or a tag (`Vec<u8> 16 deep`, `<id> 5`), marks a quoted
///   line (`> 5`), is part of `~> 1.2` or ends an arrow made with a dash
///   (`—> 1024`) counts as a comparison too, which can only make the guard
///   refuse more.
/// * Invisible characters ([`is_invisible`]) between the operator and the
///   number count as whitespace.
///
/// **Not covered**, and answered as before #374:
///
/// * Anything else between the operator and the number hides the comparison:
///   `<$5`, `<~5`, `<+5`, `>=v18`, and `<−5` with the minus sign U+2212. So
///   `node >=v18` and `node <v18` name the same identifiers.
/// * Another sign is no comparison: `≦5`, `＜5`.
/// * A comparison in words is not read. `at most 5` and `at least 5` name the
///   same identifiers, and `<= 5` and `at most 5` do not, because only one
///   side has a comparison.
pub fn number_comparisons(content: &str) -> Vec<(String, String)> {
    let chars: Vec<char> = content.nfc().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let mut start = i;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        for mark in ['.', '-'] {
            if start > 0 && chars[start - 1] == mark {
                start -= 1;
            }
        }
        let mut end = start;
        while end > 0 && (chars[end - 1].is_whitespace() || is_invisible(chars[end - 1])) {
            end -= 1;
        }
        let mut op = end;
        while op > 0 && matches!(chars[op - 1], '<' | '>' | '=' | '≤' | '≥') {
            op -= 1;
        }
        let comparison = match &chars[op..end] {
            ['<'] => "<",
            ['>'] => ">",
            ['≤'] | ['<', '='] => "≤",
            ['≥'] | ['>', '='] => "≥",
            _ => continue,
        };
        let arrow = (chars[op] == '>' && op > 0 && chars[op - 1] == '-')
            || (comparison == "<" && end == start && chars[start] == '-');
        if !arrow {
            out.push((comparison.to_string(), chars[start..i].iter().collect()));
        }
    }
    out
}

/// Whether two texts name the same identifiers: once [`fold`]ed, their
/// [`digit_runs`] and their [`identifier_tokens`] are equal lists, and
/// their [`number_comparisons`] are equal too (#374). Two texts that differ
/// in a version, hash, path, port or issue number, or in the comparison
/// before a number (`<5` against `>5`), are different facts however close
/// their vectors (#148, #178, #193). [`number_comparisons`] says which
/// comparisons it does not read (`<$5`, `>=v18`, `at most 5`).
pub fn same_identifiers(a: &str, b: &str) -> bool {
    if number_comparisons(a) != number_comparisons(b) {
        return false;
    }
    let (a, b) = (fold(a), fold(b));
    digit_runs(&a) == digit_runs(&b) && identifier_tokens(&a) == identifier_tokens(&b)
}

/// The head of the tokenizer, shared by [`tokens`] and [`ordered_stems`]:
/// invisible codepoints stripped, NFC, and a space at every camelCase
/// boundary. The words are this text split on `-`, `_` and whitespace
/// ([`is_separator`]), empty pieces dropped.
fn written(content: &str) -> String {
    split_camel_case(&normal_form(content))
}

/// `content` without invisible codepoints ([`is_invisible`]), in NFC: the
/// text [`outer`] trims and [`written`] splits.
fn normal_form(content: &str) -> String {
    content
        .chars()
        .filter(|c| !is_invisible(*c))
        .nfc()
        .collect()
}

fn is_separator(c: char) -> bool {
    c == '-' || c == '_' || c.is_whitespace()
}

fn tokens(content: &str, keep_identifiers: bool) -> Vec<String> {
    written(content)
        .split(is_separator)
        .filter(|t| !t.is_empty())
        .map(str::to_lowercase)
        .filter(|t| !STOPWORDS.contains(&t.as_str()))
        .map(|t| {
            if keep_identifiers && is_identifier_token(&t) {
                t
            } else {
                STEMMER.stem(&t).into_owned()
            }
        })
        .collect()
}

/// A text's order sequence (#375): its stems in the order written, which
/// decides whether two statements with one canonical key are one concept
/// ([`same_concept`]).
///
/// The same pipeline as [`key_tokens`] (invisible codepoints stripped,
/// NFC, outside marks trimmed, camelCase split, split on `-`, `_` and
/// whitespace, lowercase,
/// stopwords dropped, Snowball English stems except for identifier tokens,
/// empty stems dropped) with one change: a word written exactly `A` that is
/// not the text's first word is kept, as the stem `a`. The case is read
/// before the lowercasing, and "first" counts the words after the split,
/// stopwords included. So `migrate A to B` (`migrat a b`) and
/// `migrate B to A` (`migrat b a`) differ, where [`key_tokens`] gives
/// `migrat b` for both; a lowercase article (`store holds a lease`) and a
/// first-word `A` (`A lease expires`) are still dropped.
///
/// Never sorted, and it takes no synonym callback: it reads the content
/// only. A synonym is session state that can change after a concept is
/// written, so a sequence read through one could make two stored statements
/// the same concept with no write to either. Lean: `Statement.orderF`
/// (`formal/LamboProofs/Statement/Spec.lean`); `Statement.orderF_eq_tokensF`
/// says it is [`key_tokens`] for text with no `A` after its first
/// word.
pub fn ordered_stems(content: &str) -> Vec<String> {
    untrimmed_ordered_stems(&outer(content))
}

/// The order sequence as builds before #374 derived it: every character of
/// the text is read, the outside marks too. Used only by the
/// `lambo provision` re-key, to recognise the order half of an action key
/// such a build wrote; nothing derives a new sequence with it.
pub fn untrimmed_ordered_stems(content: &str) -> Vec<String> {
    written(content)
        .split(is_separator)
        .filter(|t| !t.is_empty())
        .enumerate()
        .filter_map(|(i, word)| {
            let lower = word.to_lowercase();
            if STOPWORDS.contains(&lower.as_str()) && !(i > 0 && word == "A") {
                return None;
            }
            let stem = if is_identifier_token(&lower) {
                lower
            } else {
                STEMMER.stem(&lower).into_owned()
            };
            (!stem.is_empty()).then_some(stem)
        })
        .collect()
}

/// What a text a write matches is declared as (#385): a concept type, or
/// the `action` text of a `record_action`, which is a sentence stored as a
/// `Resource`. Every lookup that takes a `ConceptType` takes this, so a
/// caller with a type passes it as before. Lean: `Statement.Kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextKind {
    /// A text declared with a concept type, or one whose type is inferred.
    Concept(ConceptType),
    /// The `action` text of a `record_action`.
    Action,
}

impl From<ConceptType> for TextKind {
    fn from(t: ConceptType) -> Self {
        TextKind::Concept(t)
    }
}

impl TextKind {
    /// The type a concept created for the text is stored with.
    pub fn concept_type(self) -> ConceptType {
        match self {
            TextKind::Concept(t) => t,
            TextKind::Action => ConceptType::Resource,
        }
    }
}

/// Whether a text of this kind is a label (#375): `Entity` and `Resource`
/// name a thing, and two labels are one concept on the canonical key alone.
/// `Logic`, `Constraint` and `Observation` are sentences, which also need
/// equal word order ([`same_concept`]), and so is an action's text
/// ([`TextKind::Action`], #385). This is about a text being written; whether
/// a **stored** concept is a label also depends on its key
/// ([`Concept::is_label`]). Lean: `Statement.Kind.isLabel`.
pub fn is_label(kind: impl Into<TextKind>) -> bool {
    match kind.into() {
        TextKind::Concept(ConceptType::Entity | ConceptType::Resource) => true,
        TextKind::Concept(
            ConceptType::Logic | ConceptType::Constraint | ConceptType::Observation,
        )
        | TextKind::Action => false,
    }
}

/// Whether a text of kind `kind`, with canonical key `key` and order
/// sequence `order` ([`ordered_stems`] of the text), is the same concept as
/// `stored` (#375): `key` is the key `stored` is looked up under
/// ([`Concept::lookup_key`]) and, unless both are labels ([`is_label`],
/// [`Concept::is_label`]), the order sequences are equal too. The stored
/// concept's sequence is computed from its content here.
///
/// Not an equivalence relation across types: a label is the same concept as
/// a label in another order and as a sentence in its own order, and those
/// two are not the same concept as each other. Lean: `Statement.same`,
/// `Statement.same_order`, `Statement.label_same_iff`.
pub fn same_concept(
    kind: impl Into<TextKind>,
    key: &str,
    order: &[String],
    stored: &Concept,
) -> bool {
    key == stored.lookup_key()
        && ((is_label(kind) && stored.is_label())
            || order == ordered_stems(&stored.content).as_slice())
}

/// The canonical key as builds before #148 derived it, stemming every token
/// and keeping empty stems (as builds before #301 did). Used only by the
/// `lambo provision` re-key to recognise a stored key the old rule wrote;
/// nothing derives new keys with it.
pub fn legacy_canonical_key(content: &str, synonyms: impl Fn(&str) -> Option<&str>) -> String {
    let raw = content.trim();
    let effective = synonyms(raw).unwrap_or(raw);
    tokens_to_key(&mut tokens(effective, false))
}

/// The canonical key as builds from #148 up to #301 derived it: identifier
/// tokens unstemmed, empty stems kept. Used only by the `lambo provision`
/// re-key to recognise a stored key such a build wrote; nothing derives new
/// keys with it. It differs from [`canonical_key`] only for text with an
/// empty stem.
pub fn unfiltered_canonical_key(content: &str, synonyms: impl Fn(&str) -> Option<&str>) -> String {
    let raw = content.trim();
    let effective = synonyms(raw).unwrap_or(raw);
    tokens_to_key(&mut tokens(effective, true))
}

/// The canonical key as builds from #301 up to #374 derived it: every
/// character of the text is read, the outside marks too ([`outer`] is not
/// applied). Used only by the `lambo provision` re-key to recognise a stored
/// key such a build wrote; nothing derives new keys with it.
pub fn untrimmed_canonical_key(content: &str, synonyms: impl Fn(&str) -> Option<&str>) -> String {
    let raw = content.trim();
    let effective = synonyms(raw).unwrap_or(raw);
    tokens_to_key(&mut untrimmed_key_tokens(effective))
}

/// Step 3 — sort stems and join with single spaces.
fn tokens_to_key(stems: &mut [String]) -> String {
    stems.sort();
    stems.join(" ")
}

/// Spec §7.1 steps 1–4 — full canonical-key derivation.
///
/// RAW-input synonym lookup FIRST (trimmed, as-is, per the pinned fixture
/// convention), then [`key_tokens`], token-sort, join with single spaces.
///
/// Synonym keys are matched EXACTLY on the trimmed input: case-sensitive, no
/// case folding, no whitespace collapsing beyond the leading/trailing trim.
/// `declare_synonym` keys must match the raw call-site spelling.
pub fn canonical_key(content: &str, synonyms: impl Fn(&str) -> Option<&str>) -> String {
    let raw = content.trim();
    let effective = synonyms(raw).unwrap_or(raw);
    tokens_to_key(&mut key_tokens(effective))
}

/// Outcome of step 5 — matching a derived key against the graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CanonicalizeResult {
    /// The text is this stored concept. `key` is the key the concept is
    /// looked up under ([`Concept::lookup_key`]): the text's canonical key,
    /// or the key of the durable name's target.
    Matched { key: String, node: NodeId },
    /// The text is no stored concept; the caller decides hybrid step 6.
    /// `key` is the `canonical_key` a concept created for it is stored
    /// with: the text's canonical key, or for an action's text
    /// ([`TextKind::Action`]) its action key
    /// ([`crate::graph::stored_key::action_key`], #385).
    Unmatched { key: String },
}

/// Spec §7.1 step 5 — which stored concept a text of type `kind` is.
///
/// Four answers (#375, #402, #403; Lean `Statement.lookup`, `Statement.Answer`):
///
/// * **Matched through a durable name.** The name registry is asked first
///   ([`Graph::name_for_text`]: the text's synonym-free key, then the key its
///   legacy synonym gives). A label (`Entity`, `Resource`) is the name's
///   target on the key alone. A sentence (`Logic`, `Constraint`,
///   `Observation`) is the target only when [`Graph::name_accepts`] holds:
///   it has the word order of the target's own content (#402). The name's
///   spelling and a synonym row of the text do not count.
/// * **Refused.** Any other sentence that reaches a name is an `Err`, a
///   typed [`crate::types::ReferenceRefusalKind::NameOrder`] that names the
///   target, never `Unmatched`: it is not folded into a concept in another
///   word order, and it cannot be created while the name holds its key. A
///   name whose target is gone refuses with `Retired`.
/// * **Matched or unmatched by text** ([`Graph::match_concept`]): the
///   concept with the text's canonical key and word order; otherwise, for a
///   label, the label with that key. Two statements with the same words in
///   another order are two concepts. A graph that passes
///   [`Graph::assert_invariants`] holds at most one candidate per leg, so no
///   tie-break decides.
/// * **Refused as ambiguous** (#403): a label text that has both, a
///   statement in its own word order and a label with its key in another
///   order, is an `Err`, a typed
///   [`crate::types::ReferenceRefusalKind::AmbiguousText`] that names both.
///   Neither is chosen, so storing a concept never moves a later write
///   from one concept to another.
///
/// The key is read through [`Graph::synonym`] (raw lookup before
/// normalization, as [`canonical_key`]); the word order never is
/// ([`ordered_stems`]).
///
/// **A stored Observation is never matched by its text**: demoted
/// context-overflow records skip the match step per spec §7 demote
/// semantics, so `derive`/`record_action` must not attach agent-declared
/// content to one, even when it carries the same canonical key. It is
/// reached only through a durable name bound to it. This form looks at the
/// graph alone; a write step that has created concepts in the same call
/// asks through `canonicalize_in_call`, which also finds an Observation the
/// call itself created.
pub fn canonicalize(
    content: &str,
    kind: impl Into<TextKind>,
    graph: &Graph,
) -> Result<CanonicalizeResult, LamboError> {
    canonicalize_in_call(content, kind, &HashSet::new(), graph)
}

/// [`canonicalize`] for a write step, which passes the concepts this call
/// has **created** so far (`created_this_call`), so an `Observation` the
/// call created is matched by its key and word order like any other
/// concept (the key index leaves Observations out). The set must never hold
/// a node the call only matched: see [`Graph::match_concept`]. Acks, plans,
/// references and retract have created nothing and use [`canonicalize`].
pub(crate) fn canonicalize_in_call(
    content: &str,
    kind: impl Into<TextKind>,
    created_this_call: &HashSet<NodeId>,
    graph: &Graph,
) -> Result<CanonicalizeResult, LamboError> {
    let kind = kind.into();
    if let Some(named) = name_leg(content, kind, graph)? {
        return Ok(named);
    }
    let key = text_key(content, graph);
    let order = ordered_stems(content);
    match graph.match_concept(kind, &key, &order, created_this_call) {
        ConceptMatch::One(node) => Ok(CanonicalizeResult::Matched { key, node }),
        // #385: a new action is stored under a key that carries its order.
        ConceptMatch::None if kind == TextKind::Action => Ok(CanonicalizeResult::Unmatched {
            key: crate::graph::stored_key::action_key(&key, &order),
        }),
        ConceptMatch::None => Ok(CanonicalizeResult::Unmatched { key }),
        ConceptMatch::Ambiguous { label, statement } => {
            let side = |node| {
                crate::surface::resolve::text_match(graph, node, created_this_call.contains(&node))
            };
            Err(crate::surface::resolve::ambiguous_text(
                content,
                side(label),
                side(statement),
            ))
        }
    }
}

/// The durable-name leg of [`canonicalize`]: `Some(Matched)` when `content`
/// reaches a name that takes it, `None` when it reaches no name, and the
/// typed refusal otherwise. The matched key is the **target's** lookup key
/// ([`Concept::lookup_key`]). Reads the graph alone and depends only on the name's target, so an
/// ack and its commit agree whatever the call creates (Lean
/// `Statement.named_answer_stable`).
pub(crate) fn name_leg(
    content: &str,
    kind: impl Into<TextKind>,
    graph: &Graph,
) -> Result<Option<CanonicalizeResult>, LamboError> {
    let kind = kind.into();
    let Some(entry) = graph.name_for_text(content) else {
        return Ok(None);
    };
    let Some(crate::types::Node::Concept(target)) = graph.node(entry.node_id) else {
        return Err(crate::surface::resolve::refusal(
            crate::types::ReferenceField::Name,
            None,
            content,
            crate::types::ReferenceRefusalKind::Retired { target: None },
        ));
    };
    // A label never reads the word order; a sentence must have the target's.
    if !is_label(kind) && !graph.name_accepts(kind, &ordered_stems(content), entry) {
        return Err(graph.name_order_refusal(kind, content, entry));
    }
    Ok(Some(CanonicalizeResult::Matched {
        key: target.lookup_key().to_string(),
        node: entry.node_id,
    }))
}

/// The canonical key of `content` as the write path reads it: through the
/// graph's synonym table, raw lookup before normalization, identical to
/// [`canonical_key`]'s pinned ordering but reading the graph's storage
/// directly (the public synonym callback cannot borrow from the graph).
pub(crate) fn text_key(content: &str, graph: &Graph) -> String {
    let raw = content.trim();
    match graph.synonym(raw) {
        Some(mapped) => tokens_to_key(&mut key_tokens(mapped)),
        None => tokens_to_key(&mut key_tokens(raw)),
    }
}
#[cfg(test)]
mod proptests;

#[cfg(test)]
mod guard_tests;

#[cfg(test)]
mod outer_tests;

#[cfg(test)]
mod statement_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::GraphSnapshot;

    /// Fixture STEM table (`scripts/gen-fixtures.py`, probe-verified against this
    /// module's stemmer — Snowball English, Porter2). `(word, expected stem)`.
    const STEM: &[(&str, &str)] = &[
        ("registering", "regist"),
        ("register", "regist"),
        ("registered", "regist"),
        ("users", "user"),
        ("user", "user"),
        ("systems", "system"),
        ("system", "system"),
        ("connecting", "connect"),
        ("connect", "connect"),
        ("schema", "schema"),
        ("schemas", "schema"),
        ("authentication", "authent"),
        ("authorization", "author"),
        ("validating", "valid"),
        ("validated", "valid"),
        ("validation", "valid"),
        ("rules", "rule"),
        ("creating", "creat"),
        ("created", "creat"),
        ("creat", "creat"),
        ("create", "creat"),
        ("pagination", "pagin"),
        ("paginate", "pagin"),
        ("rate", "rate"),
        ("limits", "limit"),
        ("limiter", "limit"),
        ("limit", "limit"),
        ("caching", "cach"),
        ("cache", "cach"),
        ("documentation", "document"),
        ("docs", "doc"),
        ("doc", "doc"),
        ("password", "password"),
        ("passwords", "password"),
        ("reset", "reset"),
        ("resetting", "reset"),
        ("logging", "log"),
        ("loadtesting", "loadtest"),
        ("testing", "test"),
        ("load", "load"),
        ("id", "id"),
        ("ratelimit", "ratelimit"),
        ("registration", "registr"),
        ("time", "time"),
        ("birth", "birth"),
        ("join", "join"),
        ("updated", "updat"),
        ("update", "updat"),
        ("profile", "profil"),
        ("middleware", "middlewar"),
        ("response", "respons"),
        ("responses", "respons"),
        ("launch", "launch"),
        ("product", "product"),
        ("path", "path"),
        ("step", "step"),
        ("far", "far"),
        ("budget", "budget"),
        ("concept", "concept"),
        ("isolated", "isol"),
        ("widget", "widget"),
        ("sibling", "sibl"),
        ("web", "web"),
        ("framework", "framework"),
        ("database", "databas"),
        ("layer", "layer"),
        ("authenticate", "authent"),
        ("auth", "auth"),
        ("role", "role"),
        ("email", "email"),
        ("hash", "hash"),
        ("status", "status"),
        ("error", "error"),
        ("api", "api"),
        ("account", "account"),
        ("one", "one"),
        ("two", "two"),
        ("three", "three"),
        ("four", "four"),
        ("five", "five"),
    ];

    /// No-op synonym table. A fn item (not a closure): the pinned
    /// `impl Fn(&str) -> Option<&str>` callback is higher-ranked, and fn items —
    /// unlike closures — bind the elided output lifetime to the input.
    fn no_synonym(_: &str) -> Option<&str> {
        None
    }

    /// Synonym table mirroring the fixture snapshot (`register_user` ->
    /// `create_user`, direct lookup only).
    fn fixture_synonyms(src: &str) -> Option<&str> {
        match src {
            "register_user" => Some("create_user"),
            _ => None,
        }
    }

    /// Minimal graph with a single concept carrying `canonical_key` (built via
    /// snapshot round-trip so the test avoids the write-path mutation log).
    fn graph_with_concept(canonical_key: &str) -> Graph {
        graph_with_concept_typed(canonical_key, "Entity")
    }

    /// Like [`graph_with_concept`], but with an arbitrary JSON concept type —
    /// the never-match-Observations regression needs an Observation-carrying
    /// graph.
    fn graph_with_concept_typed(canonical_key: &str, concept_type: &str) -> Graph {
        let snap: GraphSnapshot = serde_json::from_value(serde_json::json!({
            "session_id": "test-session",
            "root_goal": null,
            "created_at": "2026-08-10T09:00:00Z",
            "closed_at": null,
            "interactions": [{
                "id": "f0000000-0000-4000-8000-000000000001",
                "session_id": "test-session",
                "agent_id": "agent-a",
                "prompt_text": "seed",
                "previous_id": null,
                "created_at": "2026-08-10T09:00:00Z"
            }],
            "concepts": [{
                "id": "f0000000-0000-4000-8000-000000000002",
                "session_id": "test-session",
                "content": "user schema",
                "canonical_key": canonical_key,
                "concept_type": concept_type,
                "origin_interaction": "f0000000-0000-4000-8000-000000000001",
                "origin_agent": "agent-a",
                "created_at": "2026-08-10T09:00:00Z",
                "access_count": 0,
                "last_accessed": null,
                "gc_survived": 0,
                "canonization_status": "None",
                "blast_radius": null,
                "last_demotion_time": null,
                "embedding": null
            }],
            "edges": [{
                "id": "f0000000-0000-4000-8000-000000000003",
                "session_id": "test-session",
                "source": "f0000000-0000-4000-8000-000000000001",
                "target": "f0000000-0000-4000-8000-000000000002",
                "edge_type": "Derives",
                "weight": 0.9,
                "reinforcements": 1,
                "created_at": "2026-08-10T09:00:00Z",
                "last_reinforced": "2026-08-10T09:00:00Z"
            }],
            "synonyms": [],
            "reservations": [],
            "canonization_events": [],
            "embedding": null
        }))
        .unwrap();
        Graph::from_snapshot(snap).unwrap()
    }

    #[test]
    fn normalize_splits_camel_case_on_original_case() {
        // Boundary must be seen before lowercasing ("UserSchema" -> user + schema).
        assert_eq!(key_tokens("UserSchema"), vec!["user", "schema"]);
        assert_eq!(key_tokens("registerUser"), vec!["regist", "user"]);
    }

    #[test]
    fn normalize_splits_hyphen_underscore_mix() {
        assert_eq!(key_tokens("user-schema"), vec!["user", "schema"]);
        assert_eq!(key_tokens("user_schema"), vec!["user", "schema"]);
        assert_eq!(key_tokens("user-_schema"), vec!["user", "schema"]);
        // '.' is not a split char — "v1.2" stays one token.
        assert_eq!(
            key_tokens("auth-middleware_v1.2"),
            vec!["auth", "middlewar", "v1.2"]
        );
    }

    #[test]
    fn normalize_strips_stopwords_and_lowercases() {
        assert_eq!(
            key_tokens("THE user schema api"),
            vec!["user", "schema", "api"]
        );
        // Stopword-only input -> empty (sort/join downstream yields "").
        assert!(key_tokens("the and of").is_empty());
    }

    #[test]
    fn normalize_empty_input_yields_empty_vec() {
        assert!(key_tokens("").is_empty());
        assert!(key_tokens("   ").is_empty());
        assert!(key_tokens("-_").is_empty());
    }

    #[test]
    fn normalize_keeps_input_order_no_sort() {
        assert_eq!(key_tokens("schema user"), vec!["schema", "user"]);
    }

    #[test]
    fn snowball_stems_match_fixture_stem_table() {
        for (word, expected) in STEM {
            assert_eq!(STEMMER.stem(word), *expected, "stem of {word:?}");
        }
    }

    #[test]
    fn canonical_key_sorts_and_joins() {
        assert_eq!(canonical_key("User Schema", no_synonym), "schema user");
        assert_eq!(canonical_key("user-schema", no_synonym), "schema user");
        assert_eq!(canonical_key("user_schema", no_synonym), "schema user");
        assert_eq!(canonical_key("UserSchema", no_synonym), "schema user");
        assert_eq!(
            canonical_key("the user schema api", no_synonym),
            "api schema user"
        );
        assert_eq!(
            canonical_key("registering users", no_synonym),
            "regist user"
        );
        assert_eq!(
            canonical_key("creating cached systems", no_synonym),
            "cach creat system"
        );
        assert_eq!(canonical_key("schema the user", no_synonym), "schema user");
        // Semantic near-pair stays distinct (hybrid step 6 is out of scope).
        assert_eq!(canonical_key("register user", no_synonym), "regist user");
        assert_eq!(canonical_key("create account", no_synonym), "account creat");
    }

    #[test]
    fn canonical_key_raw_synonym_lookup_before_normalization() {
        // RAW "register_user" maps to "create_user" BEFORE normalization; the
        // normalized "register user" must NOT map (direct lookup, no chain).
        assert_eq!(
            canonical_key("register_user", fixture_synonyms),
            "creat user"
        );
        assert_eq!(
            canonical_key("register user", fixture_synonyms),
            "regist user"
        );
        // Trimmed raw lookup: surrounding whitespace does not defeat the synonym.
        assert_eq!(
            canonical_key("  register_user  ", fixture_synonyms),
            "creat user"
        );
    }

    // ------------------------------------------------------------------
    // Unicode NFC
    // ------------------------------------------------------------------

    /// Composed (NFC) and decomposed (NFD) spellings of the same word
    /// must produce the same canonical key — and therefore resolve to the same
    /// concept — instead of two concepts canonicalization can never merge.
    #[test]
    fn nfc_and_nfd_spellings_share_one_canonical_key() {
        // "café server": é as U+00E9 (composed) vs e + U+0301 (decomposed).
        let nfc = "caf\u{e9} server";
        let nfd = "cafe\u{301} server";
        assert_ne!(nfc, nfd, "the two inputs must differ byte-wise");
        assert_eq!(
            canonical_key(nfc, no_synonym),
            canonical_key(nfd, no_synonym),
            "canonical equivalence must collapse to one key"
        );
        assert_eq!(key_tokens(nfc), key_tokens(nfd));

        // Step 5 follows: the decomposed spelling matches the concept created
        // from the composed one. Pre-fix this was Unmatched — a duplicate.
        let g = graph_with_concept(&canonical_key(nfc, no_synonym));
        let expected = g.concepts().next().unwrap().id;
        match canonicalize(nfd, ConceptType::Entity, &g).unwrap() {
            CanonicalizeResult::Matched { node, .. } => assert_eq!(node, expected),
            other => panic!("decomposed spelling must match the composed concept: {other:?}"),
        }

        // NFC, not NFKC: compatibility folding would change what the content
        // says, so distinct characters stay distinct.
        assert_ne!(
            canonical_key("\u{fb01}le", no_synonym),
            canonical_key("file", no_synonym),
            "the ﬁ ligature is compatibility-equivalent, not canonically equal"
        );
    }

    /// **The pin.** The reviewer's reproduction: a ZWJ inside a token
    /// used to survive NFC, defeat the stemmer and yield an unrelated key —
    /// `"billing retries change"` → `"bill chang retri"` but
    /// `"billing\u{200D} retries change"` → `"billing\u{200d} chang retri"`.
    /// Both were accepted by the surface, so a caller could mint a second
    /// concept that renders identically to the first and that canonization could
    /// never merge, with the partial unique index never seeing a collision.
    ///
    /// Every invisible codepoint gets the same treatment, whether the surface
    /// refuses it (defence in depth — content loaded from a store written before
    /// the refusal existed still tokenizes cleanly) or allows it.
    #[test]
    fn invisible_characters_cannot_fork_a_canonical_key() {
        let plain = "billing retries change";
        let expected = canonical_key(plain, no_synonym);
        assert_eq!(expected, "bill chang retri", "the pinned key must not move");

        for (label, spoof) in [
            ("zwj (allowed in content)", "billing\u{200D} retries change"),
            (
                "zwnj (allowed in content)",
                "billing\u{200C} retries change",
            ),
            (
                "vs16 (allowed in content)",
                "billing\u{FE0F} retries change",
            ),
            ("cgj (allowed in content)", "billing\u{034F} retries change"),
            ("zero width space", "billing\u{200B} retries change"),
            ("rtl override", "billing\u{202E} retries change"),
            ("bom", "\u{FEFF}billing retries change"),
            ("soft hyphen", "bil\u{00AD}ling retries change"),
            ("hangul filler", "billing\u{3164} retries change"),
            ("braille blank", "billing\u{2800} retries change"),
            ("tag character", "billing\u{E0062} retries change"),
            // V1, the pin: the verifier's repro verbatim. A Mongolian free
            // variation selector forked this key exactly as U+200D once did.
            (
                "mongolian fvs1 (allowed in content)",
                "billing\u{180B} retries change",
            ),
            (
                "mongolian fvs4 (allowed in content)",
                "billing\u{180F} retries change",
            ),
            (
                "mongolian vowel separator",
                "billing\u{180E} retries change",
            ),
            ("reserved u+2065", "billing\u{2065} retries change"),
            ("reserved specials", "billing\u{FFF0} retries change"),
            (
                "plane 14, reserved after TAGS",
                "billing\u{E0080} retries change",
            ),
            (
                "plane 14, reserved after the selectors supplement",
                "billing\u{E01F0} retries change",
            ),
        ] {
            assert_ne!(spoof, plain, "{label}: the inputs must differ byte-wise");
            assert_eq!(
                canonical_key(spoof, no_synonym),
                expected,
                "{label}: text that renders identically must collapse to one key"
            );
        }

        // Step 5 follows: the spoofed spelling matches the concept created from
        // the plain one, so it reinforces rather than forking a duplicate.
        let g = graph_with_concept(&expected);
        let target = g.concepts().next().unwrap().id;
        match canonicalize("billing\u{200D} retries change", ConceptType::Entity, &g).unwrap() {
            CanonicalizeResult::Matched { node, .. } => assert_eq!(node, target),
            other => panic!("the joiner spelling must match the plain concept: {other:?}"),
        }
    }

    /// Stripping happens **before** NFC so a composition blocker cannot be used
    /// to fork a key that canonical equivalence would otherwise collapse.
    #[test]
    fn a_composition_blocker_cannot_fork_a_key() {
        // "café": e + CGJ + combining acute does not compose under NFC, so
        // stripping afterwards would leave "cafe" + U+0301 behind.
        assert_eq!(
            canonical_key("cafe\u{034F}\u{301} server", no_synonym),
            canonical_key("caf\u{e9} server", no_synonym),
            "CGJ must be removed before NFC runs"
        );
    }

    /// Every `Default_Ignorable_Code_Point` renders as nothing, which is the
    /// table's own criterion, but the table skipped the unassigned ones
    /// (`U+2065`, `U+FFF0..U+FFF8`, `U+E0080..U+E00FF`, `U+E01F0..U+E0FFF`)
    /// and the Mongolian free variation selectors (`U+180B..U+180D`, `U+180F`)
    /// while `9686b40` had reverted V1. The unassigned ones passed the surface
    /// while rendering as nothing; the variation selectors are legitimate
    /// text, but forked the key of text that renders identically. Both halves
    /// of the policy now hold for every one: refused or text-required at the
    /// surface, stripped from keys.
    #[test]
    fn default_ignorable_gaps_are_stripped_and_unassigned_ones_refused() {
        let plain = "billing retries change";
        let expected = canonical_key(plain, no_synonym);
        for c in [
            '\u{2065}',
            '\u{FFF0}',
            '\u{FFF8}',
            '\u{E0080}',
            '\u{E00FF}',
            '\u{E01F0}',
            '\u{E0FFF}',
        ] {
            assert!(
                is_invisible(c),
                "U+{:04X} must be in the strip set",
                c as u32
            );
            assert!(
                !is_text_required_invisible(c),
                "unassigned U+{:04X} must be refused at the surface",
                c as u32
            );
            assert_eq!(
                canonical_key(&format!("billing{c} retries change"), no_synonym),
                expected,
                "U+{:04X} must not fork a key",
                c as u32
            );
        }
        for c in ['\u{180B}', '\u{180C}', '\u{180D}', '\u{180F}'] {
            assert!(
                is_invisible(c),
                "U+{:04X} must be in the strip set",
                c as u32
            );
            assert!(
                is_text_required_invisible(c),
                "Mongolian FVS U+{:04X} is text and stays allowed in content",
                c as u32
            );
            assert_eq!(
                canonical_key(&format!("billing{c} retries change"), no_synonym),
                expected,
                "U+{:04X} must not fork a key",
                c as u32
            );
        }
        // U+180E MONGOLIAN VOWEL SEPARATOR stays refused, as before.
        assert!(is_invisible('\u{180E}') && !is_text_required_invisible('\u{180E}'));
    }

    /// The table is searched linearly and documented as ascending; an edit that
    /// broke either would be silent.
    #[test]
    fn invisible_table_is_ordered_and_disjoint() {
        let mut previous: Option<char> = None;
        for &(lo, hi) in INVISIBLE_RANGES {
            assert!(
                lo <= hi,
                "range U+{:04X}..U+{:04X} is inverted",
                lo as u32,
                hi as u32
            );
            if let Some(prev_hi) = previous {
                assert!(
                    prev_hi < lo,
                    "ranges must ascend and not overlap: U+{:04X} then U+{:04X}",
                    prev_hi as u32,
                    lo as u32
                );
            }
            previous = Some(hi);
        }
        // The exceptions are a strict subset — a codepoint the surface allows
        // but the tokenizer does not strip would be a key-forking hole.
        for &(lo, hi) in TEXT_REQUIRED_INVISIBLE {
            for c in (lo as u32)..=(hi as u32) {
                let c = char::from_u32(c).expect("exception ranges hold no surrogates");
                assert!(
                    is_invisible(c),
                    "U+{:04X} is allowed in content but not stripped from keys",
                    c as u32
                );
            }
        }
    }

    /// Pure ASCII is a fixed point of NFC, so no pinned key moves.
    #[test]
    fn ascii_canonical_keys_are_unchanged_by_nfc() {
        for input in [
            "UserSchema",
            "create_user",
            "auth-middleware",
            "  schema the user  ",
            "creating cached systems",
            "",
        ] {
            let nfc: String = input.nfc().collect();
            assert_eq!(nfc, input, "ASCII must be a fixed point: {input:?}");
            assert_eq!(
                canonical_key(input, no_synonym),
                canonical_key(&nfc, no_synonym)
            );
        }
    }

    #[cfg(feature = "fixtures")]
    #[test]
    fn nfc_leaves_every_pinned_canonicalization_case_unchanged() {
        // The frozen cases table is the contract (module docs); NFC must be
        // invisible to it. `canonicalization_cases` is ASCII throughout.
        let cases = crate::fixtures::load_canonicalization_cases().unwrap();
        let cases = cases.as_array().expect("cases table is a JSON array");
        assert!(!cases.is_empty());
        for case in cases {
            let input = case["input"].as_str().expect("every case has an input");
            let nfc: String = input.nfc().collect();
            assert_eq!(nfc, input, "fixture case must be ASCII: {input:?}");
            // And the derived key is unchanged by the normalization step.
            assert_eq!(
                canonical_key(input, no_synonym),
                canonical_key(&nfc, no_synonym)
            );
        }
    }

    #[test]
    fn canonicalize_matches_existing_concept() {
        let g = graph_with_concept("schema user");
        let expected = g.concepts().next().unwrap().id;
        match canonicalize("UserSchema", ConceptType::Entity, &g).unwrap() {
            CanonicalizeResult::Matched { key, node } => {
                assert_eq!(key, "schema user");
                assert_eq!(node, expected);
            }
            CanonicalizeResult::Unmatched { .. } => panic!("expected Matched"),
        }
    }

    #[test]
    fn canonicalize_returns_unmatched_for_unknown_key() {
        let g = graph_with_concept("schema user");
        let res = canonicalize("create account", ConceptType::Entity, &g).unwrap();
        assert_eq!(
            res,
            CanonicalizeResult::Unmatched {
                key: "account creat".to_string()
            }
        );
    }

    #[test]
    fn canonicalize_applies_graph_synonyms() {
        // Concept carries the mapped key -> Matched with the mapped key.
        let mut g = graph_with_concept("creat user");
        g.declare_synonym("register_user", "create_user");
        match canonicalize("register_user", ConceptType::Entity, &g).unwrap() {
            CanonicalizeResult::Matched { key, .. } => assert_eq!(key, "creat user"),
            CanonicalizeResult::Unmatched { .. } => panic!("expected Matched"),
        }
        // No concept carries the mapped key -> Unmatched, but the key reflects
        // the direct mapping (raw lookup before normalization).
        let mut g = graph_with_concept("schema user");
        g.declare_synonym("register_user", "create_user");
        let res = canonicalize("register_user", ConceptType::Entity, &g).unwrap();
        assert_eq!(
            res,
            CanonicalizeResult::Unmatched {
                key: "creat user".to_string()
            }
        );
    }

    /// Acceptance contract: every row of `fixtures/canonicalization-cases.json`
    /// passes through [`canonical_key`] with a synonym table mirroring the fixture
    /// snapshot (`register_user` -> `create_user`).

    #[test]
    fn canonicalize_never_matches_observations() {
        // Demote creates Observations that may legally carry the same
        // canonical key as agent-declared content (partial-UNIQUE errata).
        // The step-5 matcher must skip them — new agent content must never
        // attach to a context-overflow record (spec §7 demote semantics).
        let g = graph_with_concept_typed("schema user", "Observation");
        match canonicalize("UserSchema", ConceptType::Entity, &g).unwrap() {
            CanonicalizeResult::Matched { .. } => panic!("Observation must not match"),
            CanonicalizeResult::Unmatched { key } => assert_eq!(key, "schema user"),
        }

        // An Entity carrying the key still matches (the filter is type-based).
        let g = graph_with_concept("schema user");
        assert!(matches!(
            canonicalize("UserSchema", ConceptType::Entity, &g).unwrap(),
            CanonicalizeResult::Matched { .. }
        ));

        // An Observation that shadows an Entity's key never wins: the Entity is
        // the only candidate. (Two same-key non-Observation concepts are
        // impossible — schema UNIQUE + insert_concept's collision check.)
        let snap: GraphSnapshot = serde_json::from_value(serde_json::json!({
            "session_id": "test-session",
            "root_goal": null,
            "created_at": "2026-08-10T09:00:00Z",
            "closed_at": null,
            "interactions": [{
                "id": "f0000000-0000-4000-8000-000000000001",
                "session_id": "test-session",
                "agent_id": "agent-a",
                "prompt_text": "seed",
                "previous_id": null,
                "created_at": "2026-08-10T09:00:00Z"
            }],
            "concepts": [
                {
                    "id": "f0000000-0000-4000-8000-000000000002",
                    "session_id": "test-session",
                    "content": "drift note",
                    "canonical_key": "schema user",
                    "concept_type": "Observation",
                    "origin_interaction": "f0000000-0000-4000-8000-000000000001",
                    "origin_agent": "agent-a",
                    "created_at": "2026-08-10T09:00:00Z",
                    "access_count": 0,
                    "last_accessed": null,
                    "gc_survived": 0,
                    "canonization_status": "None",
                    "blast_radius": null,
                    "last_demotion_time": null,
                    "embedding": null
                },
                {
                    "id": "f0000000-0000-4000-8000-000000000004",
                    "session_id": "test-session",
                    "content": "user schema",
                    "canonical_key": "schema user",
                    "concept_type": "Entity",
                    "origin_interaction": "f0000000-0000-4000-8000-000000000001",
                    "origin_agent": "agent-a",
                    "created_at": "2026-08-10T09:00:00Z",
                    "access_count": 0,
                    "last_accessed": null,
                    "gc_survived": 0,
                    "canonization_status": "None",
                    "blast_radius": null,
                    "last_demotion_time": null,
                    "embedding": null
                }
            ],
            "edges": [
                {
                    "id": "f0000000-0000-4000-8000-000000000003",
                    "session_id": "test-session",
                    "source": "f0000000-0000-4000-8000-000000000001",
                    "target": "f0000000-0000-4000-8000-000000000002",
                    "edge_type": "Derives",
                    "weight": 0.9,
                    "reinforcements": 1,
                    "created_at": "2026-08-10T09:00:00Z",
                    "last_reinforced": "2026-08-10T09:00:00Z"
                },
                {
                    "id": "f0000000-0000-4000-8000-000000000005",
                    "session_id": "test-session",
                    "source": "f0000000-0000-4000-8000-000000000001",
                    "target": "f0000000-0000-4000-8000-000000000004",
                    "edge_type": "Derives",
                    "weight": 0.9,
                    "reinforcements": 1,
                    "created_at": "2026-08-10T09:00:00Z",
                    "last_reinforced": "2026-08-10T09:00:00Z"
                }
            ],
            "synonyms": [],
            "reservations": [],
            "canonization_events": [],
            "embedding": null
        }))
        .unwrap();
        let g = Graph::from_snapshot(snap).unwrap();
        match canonicalize("UserSchema", ConceptType::Entity, &g).unwrap() {
            CanonicalizeResult::Matched { node, .. } => {
                assert_eq!(node.0.to_string(), "f0000000-0000-4000-8000-000000000004")
            }
            CanonicalizeResult::Unmatched { .. } => panic!("Entity must match"),
        }
    }

    #[cfg(feature = "fixtures")]
    #[test]
    fn fixture_canonicalization_cases_all_pass() {
        let cases = crate::fixtures::load_canonicalization_cases().unwrap();
        let cases = cases.as_array().expect("cases file is an array");
        assert_eq!(cases.len(), 21, "fixture row count is part of the contract");
        for case in cases {
            let input = case["input"].as_str().expect("case input");
            let expected = case["expected_key"].as_str().expect("case expected_key");
            let category = case["category"].as_str().unwrap_or("?");
            assert_eq!(
                canonical_key(input, fixture_synonyms),
                expected,
                "category {category}, input {input:?}"
            );
        }
    }

    /// #148: a token holding a digit, `/` or `.` is an identifier and is not
    /// stemmed; plain words still are, in the same text.
    #[test]
    fn identifier_tokens_are_not_stemmed() {
        assert!(is_identifier_token("2122de39e47e"));
        assert!(is_identifier_token("src/main.rs"));
        assert!(is_identifier_token("v2"));
        assert!(!is_identifier_token("schemas"));
        assert_eq!(
            key_tokens("Release 2122de39e47e schemas"),
            vec!["releas", "2122de39e47e", "schema"]
        );
        assert_eq!(
            key_tokens("configs/release.yaml"),
            vec!["configs/release.yaml"]
        );
        assert_ne!(
            canonical_key("2122de39e47e", no_synonym),
            canonical_key("2122de39e47", no_synonym)
        );
        assert_ne!(
            canonical_key("data.base", no_synonym),
            canonical_key("data.bas", no_synonym)
        );
        // The pre-#148 rule, kept for the provision re-key, still stems them.
        assert_eq!(
            legacy_canonical_key("2122de39e47e", no_synonym),
            legacy_canonical_key("2122de39e47", no_synonym)
        );
        // No word-only text changes key, so the pinned fixture cases hold.
        assert_eq!(
            canonical_key("registering users", no_synonym),
            legacy_canonical_key("registering users", no_synonym)
        );
    }

    /// #301, item 1: Snowball English stems `''s` to the empty string, and an
    /// empty stem must not reach the key. Mirrors the Lean theorems
    /// `Canonical.issue301_fixed` (`''s-lease` keys as `leas`, the name
    /// `''s ''s` keys as the empty key and is refused), `Canonical.keyF_tidy`
    /// (a key never has a leading, trailing or doubled space) and
    /// `Canonical.keyF_eq_key` (a key without an empty stem is unchanged);
    /// `Canonical.empty_stem_key` pins the previous behaviour.
    #[test]
    fn empty_stems_are_dropped_from_keys() {
        assert_eq!(
            STEMMER.stem("''s"),
            "",
            "the stemmer still yields an empty stem"
        );
        assert_eq!(key_tokens("''s-lease"), vec!["leas"]);
        assert_eq!(canonical_key("''s-lease", no_synonym), "leas");
        assert_eq!(
            canonical_key("''s-lease", no_synonym),
            canonical_key("lease", no_synonym)
        );
        assert_eq!(canonical_key("''s ''s", no_synonym), "");
        assert_eq!(crate::graph::names::name_key("''s-lease").unwrap(), "leas");
        assert!(crate::graph::names::name_key("''s ''s").is_err());
        for text in ["''s-lease", "lease ''s writer", "''s ''s", "writer-''s"] {
            let key = canonical_key(text, no_synonym);
            assert!(
                !key.starts_with(' ') && !key.ends_with(' ') && !key.contains("  "),
                "{text:?} keys as {key:?}"
            );
        }
        // A key without an empty stem is unchanged.
        assert_eq!(
            canonical_key("single-writer-lease", no_synonym),
            "leas singl writer"
        );
        // The pre-#148 rule describes what earlier builds wrote, empty stems
        // included, so the provision re-key still recognises such a row.
        assert_eq!(legacy_canonical_key("''s-lease", no_synonym), " leas");
    }
}

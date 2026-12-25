//! #374, the identity half: [`outer`] and the keys read through it. Each
//! case is one of `formal/LamboProofs/Statement/Examples.lean`, or a duty
//! the model leaves to the Rust (invisible characters, other scripts, the
//! real path test, the bound on rounds).

use super::*;

fn key(s: &str) -> String {
    canonical_key(s, |_| None)
}

/// Whether two texts have one key and one order sequence.
fn one(a: &str, b: &str) -> bool {
    key(a) == key(b) && ordered_stems(a) == ordered_stems(b)
}

/// The same under the rule before #374.
fn one_before(a: &str, b: &str) -> bool {
    untrimmed_canonical_key(a, |_| None) == untrimmed_canonical_key(b, |_| None)
        && untrimmed_ordered_stems(a) == untrimmed_ordered_stems(b)
}

#[test]
fn a_text_with_and_without_its_final_mark_is_one_text() {
    for mark in [".", ",", ";", "。", "，", "；", "、", "।", "۔", "،", "؛"] {
        let with = format!("renew the writer lease{mark}");
        assert!(one(&with, "renew the writer lease"), "{with:?}");
        assert!(!one_before(&with, "renew the writer lease"), "{with:?}");
        assert_eq!(outer(&with), "renew the writer lease");
    }
    assert_eq!(key("renew the writer lease."), "leas renew writer");
    // Whitespace around the mark changes nothing.
    assert_eq!(outer("  renew the lease . "), "renew the lease .");
    assert_eq!(outer("  renew the lease ; "), "renew the lease ;");
    assert_eq!(outer("  renew the lease.\n"), "renew the lease");
}

#[test]
fn one_pair_around_the_whole_text_comes_off() {
    for (open, close) in [
        ("\"", "\""),
        ("`", "`"),
        ("'", "'"),
        ("“", "”"),
        ("‘", "’"),
        ("«", "»"),
        ("(", ")"),
    ] {
        let wrapped = format!("{open}renew lease{close}");
        assert_eq!(outer(&wrapped), "renew lease", "{wrapped:?}");
        assert!(one(&wrapped, "renew lease"), "{wrapped:?}");
    }
    // Rounds repeat: a quoted sentence in brackets, with its full stop.
    assert_eq!(outer("(\"renew lease.\")."), "renew lease");
    assert_eq!(outer("((renew lease))"), "renew lease");
    // A pair that does not wrap everything stays.
    for stays in [
        "\"renew\" and \"lease\"",
        "(renew) (lease)",
        "'renew' the 'lease'",
        "(renew lease",
        "renew lease)",
        "“renew” lease “again”",
        "\"renew lease”",
    ] {
        assert_eq!(outer(stays), stays);
    }
}

/// Section 1 of the design: every pair a trim of each word would join.
#[test]
fn marks_inside_a_text_stay() {
    for (a, b) in [
        ("No, changes are allowed", "No changes are allowed"),
        (
            "we do not deploy. on failure we roll back",
            "we do not deploy on failure. we roll back",
        ),
        ("is the lease safe?", "the lease is safe"),
        ("(x + y) * z", "x + (y * z)"),
        ("index columns a, b", "index columns b"),
        ("the `or` operator", "the `and` operator"),
        ("x is in [0, 1)", "x is in (0, 1]"),
        ("go test ./...", "go test ./"),
        ("red [image:abc]", "red image:abc"),
        ("C#", "C"),
        ("is it safe?", "is it safe"),
        ("vec!", "vec"),
        ("C:", "C"),
    ] {
        assert!(!one(a, b), "{a:?} / {b:?}");
    }
}

#[test]
fn a_final_full_stop_that_is_part_of_the_text_stays() {
    for stays in [
        "./...", "HEAD..", "docs/.", "cd .", "a\\.", ".", "..", "wait…", "wait...",
    ] {
        assert_eq!(outer(stays), stays);
    }
    assert_eq!(outer("C#."), "C#");
    assert!(!one("./..", "./..."));
}

/// No trim that loses a word of the order sequence.
#[test]
fn a_trim_never_loses_a_word() {
    for stays in [
        "the flag is on.",
        "`or`",
        "a.",
        "combine with or.",
        "plan a.",
        "\"the lease is safe\"",
        "(in the store)",
        "\"leave it on\"",
        "(turn the flag on)",
        "end with ;",
        "''",
    ] {
        assert_eq!(outer(stays), stays);
        assert_eq!(key(stays), untrimmed_canonical_key(stays, |_| None));
        assert_eq!(ordered_stems(stays), untrimmed_ordered_stems(stays));
    }
    // An `A` after the first word counts, so the mark may go.
    assert_eq!(outer("plan A."), "plan A");
    assert!(one("migrate plan A.", "migrate plan A"));
    assert_eq!(outer("\"lease is safe\""), "lease is safe");
    assert!(!one("\"the lease is safe\"", "the lease is safe"));
    assert!(!one("the flag is on", "the flag is on."));
}

/// A mark that whitespace (or `-`, `_`) parts from the text counts as a word
/// of its own, and no trim loses a word. French quotes are written that way.
#[test]
fn a_mark_apart_from_the_text_is_a_word_and_stays() {
    for (spaced, plain) in [
        ("renew lease ;", "renew lease"),
        ("renew lease .", "renew lease"),
        ("renew lease-;", "renew lease"),
        ("( renew lease )", "renew lease"),
        ("(renew lease )", "renew lease"),
        ("` renew lease `", "renew lease"),
        ("« Renouveler le bail »", "Renouveler le bail"),
        ("«\u{a0}Renouveler le bail\u{a0}»", "Renouveler le bail"),
    ] {
        assert_eq!(outer(spaced), spaced);
        assert!(!one(spaced, plain), "{spaced:?}");
    }
    assert!(one("«Renouveler le bail»", "Renouveler le bail"));
}

/// The word test alone would leave `the A.` without a key.
#[test]
fn a_trim_never_empties_the_key() {
    for stays in ["the A.", "is A.", "isA.", "the-A."] {
        assert_eq!(outer(stays), stays);
        assert!(!key(stays).is_empty(), "{stays:?}");
        assert_eq!(key(stays), untrimmed_canonical_key(stays, |_| None));
    }
    assert!(untrimmed_key_tokens("the A").is_empty());
    assert_eq!(untrimmed_ordered_stems("the A"), ["a"]);
}

#[test]
fn a_trim_never_leaves_a_path() {
    // A final mark stays on a path without whitespace, in every round.
    for stays in [
        "src/foo.rs.",
        "`src/foo.rs`",
        "`src/foo.rs.`",
        "( src/foo.rs )",
        "`README.md`",
        "README.md.",
        "\"docs/.\"",
        "\"./my notes.md\"",
        "`./my notes.md`",
        "(~/my notes.md)",
        "'C:\\Users\\me'",
        ".env.",
    ] {
        assert_eq!(outer(stays), stays);
    }
    assert!(!one("src/foo.rs.", "src/foo.rs"));
    assert!(!one("`src/foo.rs`", "src/foo.rs"));
    assert!(!one("\"./my notes.md\"", "./my notes.md"));
    // A sentence that ends in a path, or starts with one, is trimmed.
    assert_eq!(
        outer("the lease is in src/foo.rs."),
        "the lease is in src/foo.rs"
    );
    assert_eq!(
        outer("./run.sh starts the tests."),
        "./run.sh starts the tests"
    );
    assert_eq!(outer("/etc/hosts maps names."), "/etc/hosts maps names");
    assert_eq!(outer("(see src/foo.rs)"), "see src/foo.rs");
}

/// What the rule joins or keeps apart against a reader's wish.
#[test]
fn the_known_limits() {
    // A final mark or a pair that is part of a literal comes off.
    assert!(one("x = 1.", "x = 1"));
    assert!(one("x = 1,", "x = 1"));
    assert!(one("\"null\"", "null"));
    assert!(one("(1,)", "1"));
    assert!(one("example.com.", "example.com"));
    assert!(one("pytest --rootdir=.", "pytest --rootdir="));
    assert!(one(";;", ";") && one("end with ;;", "end with ;") && one("(())", "()"));
    // A path with spaces and a final mark is the path.
    assert!(one("./my notes.md.", "./my notes.md"));
    // Slash prose without whitespace is path-like, so its mark stays.
    assert!(!one("TCP/IP.", "TCP/IP"));
    assert!(one("use TCP/IP.", "use TCP/IP"));
    // A pair stays around a sentence that starts with an anchored path.
    assert_eq!(
        outer("\"./run.sh starts the tests\""),
        "\"./run.sh starts the tests\""
    );
    // Quote pairs of other scripts that are not in the list.
    for stays in [
        "„Renew the lease“",
        "»Renew the lease«",
        "（Renew the lease）",
    ] {
        assert_eq!(outer(stays), stays);
        assert!(!one(stays, "Renew the lease"));
    }
    // The key of a key is not the key.
    assert_eq!(key("b (x y)"), "(x b y)");
    assert_eq!(key(&key("b (x y)")), "b x y");
}

/// With the full stops trimmed a reversed pair has one key and two orders,
/// so the word-order guard of #375 sees it; before, the keys differed.
#[test]
fn a_reversed_pair_with_full_stops_has_one_key_and_two_orders() {
    for (a, b) in [
        ("migrate A to B.", "migrate B to A."),
        (
            "the store depends on the embedder.",
            "the embedder depends on the store.",
        ),
    ] {
        assert_eq!(key(a), key(b), "{a:?}");
        assert_ne!(ordered_stems(a), ordered_stems(b), "{a:?}");
        assert_ne!(
            untrimmed_canonical_key(a, |_| None),
            untrimmed_canonical_key(b, |_| None)
        );
    }
}

/// Duty 1: `outer` runs after the invisible characters are erased and after
/// NFC. Read before, a zero-width joiner behind the full stop hides it.
#[test]
fn outer_reads_the_text_without_invisible_characters_and_in_nfc() {
    assert_eq!(key("lease.\u{200D}"), "leas");
    assert!(one("renew the lease.\u{200D}", "renew the lease"));
    assert!(one(
        "\u{FEFF}\"renew the lease\"\u{200B}",
        "renew the lease"
    ));
    // A decomposed accent before the mark, and composed.
    assert!(one("cafe\u{301}.", "caf\u{e9}"));
    assert_eq!(outer("cafe\u{301}."), "caf\u{e9}");
    // A combining mark on the full stop is another character: nothing ends
    // the text.
    assert_eq!(outer("lease.\u{301}"), "lease.\u{301}");
}

/// Duty 3: the work is bounded. A text of marks as long as the size limit
/// allows takes at most `MAX_OUTER_ROUNDS + 1` rounds, each one pass over
/// the text, where a round per mark would be 16 384 passes.
#[test]
fn the_rounds_are_bounded() {
    let cap = crate::surface::limits::MAX_CONTENT_BYTES;
    for text in [
        ";".repeat(cap),
        format!("x{}", ".,".repeat(cap / 2 - 1)),
        format!("{}x{}", "(".repeat(cap / 2 - 1), ")".repeat(cap / 2 - 1)),
    ] {
        let (out, rounds) = outer_rounds(&text);
        assert!(rounds <= MAX_OUTER_ROUNDS + 1, "{rounds} rounds");
        // More marks than the bound: read as typed.
        assert_eq!(out, text);
        assert_eq!(outer(&outer(&text)), outer(&text));
    }
    let x = |n: usize| format!("x{}", ";".repeat(n));
    assert_eq!(outer(&x(MAX_OUTER_ROUNDS)), "x");
    assert_eq!(outer(&x(MAX_OUTER_ROUNDS + 1)), x(MAX_OUTER_ROUNDS + 1));
    let nested = |n: usize| format!("{}x{}", "(".repeat(n), ")".repeat(n));
    assert_eq!(outer(&nested(MAX_OUTER_ROUNDS)), "x");
    assert_eq!(
        outer(&nested(MAX_OUTER_ROUNDS + 1)),
        nested(MAX_OUTER_ROUNDS + 1)
    );
    // A quote comes off once only: inside it there is no such quote.
    assert_eq!(outer("(\"(\"x\")\")"), "\"(\"x\")\"");
}

/// `word_stats` is the length of the order sequence and whether the key has
/// a token, by the functions the re-key freezes.
#[test]
fn word_stats_agree_with_the_frozen_functions() {
    for text in [
        "",
        "the A",
        "A lease",
        "plan A",
        "''s",
        "''s lease",
        "the of",
        "renew the lease.",
        "UserSchema v2",
        "on",
        "(the",
        "x - y _ z",
    ] {
        assert_eq!(
            word_stats(&normal_form(text)),
            (
                untrimmed_ordered_stems(text).len(),
                !untrimmed_key_tokens(text).is_empty()
            ),
            "{text:?}"
        );
    }
}

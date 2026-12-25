//! #374: the identifier guard ([`same_identifiers`]) also compares the
//! comparison written before a number, so `limit <5` and `limit >5` are
//! different facts however close their vectors. Before, the guard trimmed
//! the operator off the number and the two could merge.

use super::{number_comparisons, same_identifiers};

fn marks(text: &str) -> Vec<(String, String)> {
    number_comparisons(text)
}

fn one(mark: &str, digits: &str) -> Vec<(String, String)> {
    vec![(mark.to_string(), digits.to_string())]
}

/// The pairs of the ruling: a different comparison before the same number,
/// with or without a space, is a different fact.
#[test]
fn a_different_comparison_before_a_number_is_a_different_fact() {
    for (a, b) in [
        ("limit <5", "limit >5"),
        ("limit < 5", "limit > 5"),
        ("limit <5", "limit > 5"),
        ("limit <=5", "limit >=5"),
        ("limit ≤ 5", "limit ≥ 5"),
        ("limit <5", "limit <=5"),
        ("limit >5", "limit ≥5"),
        ("retry when latency >512 ms", "retry when latency <512 ms"),
        // A comparison against none: `<5` is not `5`.
        ("limit <5", "limit 5"),
        ("limit of 5", "limit of > 5"),
        ("about ~512 entries", "about >512 entries"),
        // The comparison belongs to its number.
        ("keep <5 of 10", "keep 5 of <10"),
        // A negative bound is another bound.
        ("offset < -5", "offset < 5"),
        ("offset < -5", "offset > -5"),
        ("offset <-5", "offset >-5"),
        // A number written with no digit before the point.
        ("p < .05", "p > .05"),
        ("p <.05", "p >= .05"),
    ] {
        assert!(!same_identifiers(a, b), "{a:?} / {b:?}");
        assert!(!same_identifiers(b, a), "{b:?} / {a:?}");
    }
}

/// One comparison in two spellings is the same comparison, and a space
/// before the number does not matter.
#[test]
fn spellings_of_one_comparison_are_the_same() {
    for (a, b) in [
        ("limit <5", "limit < 5"),
        ("limit <5", "the limit is  <\t5"),
        ("limit <=5", "limit ≤5"),
        ("limit <= 5", "limit ≤ 5"),
        ("limit >=5", "limit ≥ 5"),
        ("LIMIT >5", "limit > 5"),
        ("p < .05", "p <.05"),
        ("offset > -5", "offset >-5"),
        ("fewer than <5 retries", "retries: <5, fewer"),
    ] {
        assert!(same_identifiers(a, b), "{a:?} / {b:?}");
        assert!(same_identifiers(b, a), "{b:?} / {a:?}");
    }
    assert_eq!(marks("limit <= 5"), one("≤", "5"));
    assert_eq!(marks("limit ≥5"), one("≥", "5"));
    assert_eq!(marks("limit >=5"), one("≥", "5"));
    assert_eq!(marks("p < .05"), one("<", ".05"));
    assert_eq!(marks("offset < -5"), one("<", "-5"));
    assert_eq!(marks("offset <= -.5"), one("≤", "-.5"));
}

/// Only the six comparisons count. An arrow, a shift or an equals sign
/// before a number is no comparison, so a rewording without it can still
/// merge, as before #374.
#[test]
fn an_arrow_a_shift_or_an_equals_sign_is_no_comparison() {
    for text in [
        "retries ->5",
        "retries -> 5",
        "retries --> 5",
        "retries ->-5",
        "maps x =>5",
        "maps x => 5",
        "x << 5",
        "x >> 5",
        "x >>> 5",
        "x = 5",
        "x == 5",
        "x <-5",
        "x <- 5",
        "x <=> 5",
        "x =< 5",
        "x <> 5",
    ] {
        assert_eq!(marks(text), Vec::new(), "{text:?}");
    }
    for (a, b) in [
        ("raised from 512 -> 1024", "raised from 512 to 1024"),
        ("a dedup rate => 0.077", "a dedup rate of 0.077"),
        ("x << 5", "x shifted by 5"),
    ] {
        assert!(same_identifiers(a, b), "{a:?} / {b:?}");
        assert!(same_identifiers(b, a), "{b:?} / {a:?}");
    }
    // It is not the comparison it looks like either: one side has a
    // comparison and the other has none.
    for (a, b) in [
        ("retries ->5", "retries >5"),
        ("maps x =>5", "maps x >=5"),
        ("x << 5", "x < 5"),
        ("x <-5", "x < -5"),
    ] {
        assert!(!same_identifiers(a, b), "{a:?} / {b:?}");
        assert!(!same_identifiers(b, a), "{b:?} / {a:?}");
    }
}

/// What the guard does not read, as its documentation says: each pair is
/// answered as before #374, and only the vector keeps it apart.
#[test]
fn a_comparison_the_guard_does_not_read() {
    for (a, b) in [
        // Something else between the operator and the number.
        ("cost <$5", "cost >$5"),
        ("limit <~5", "limit >~5"),
        ("requires node >=v18", "requires node <v18"),
        // In words.
        ("a limit of at most 5", "a limit of at least 5"),
    ] {
        assert!(same_identifiers(a, b), "{a:?} / {b:?}");
    }
    // A sign against words is refused, though the two say the same.
    assert!(!same_identifiers(
        "the retry limit is <= 5",
        "the retry limit is at most 5"
    ));
}

/// Where the operator is glued to other characters the token already
/// differed, and still does; the comparison is read there too.
#[test]
fn a_comparison_inside_a_token_is_read_too() {
    assert_eq!(marks("a<5"), one("<", "5"));
    assert_eq!(marks("Vec<5>"), one("<", "5"));
    assert_eq!(marks("under <5e3 rows"), one("<", "5"));
    assert_eq!(marks("under <1.5 s"), one("<", "1"));
    assert_eq!(marks("p<.05"), one("<", ".05"));
    assert!(!same_identifiers("a<5", "a>5"));
    assert!(!same_identifiers("under <5e3 rows", "under >5e3 rows"));
    assert!(!same_identifiers("under <1.5 s", "under >1.5 s"));
    assert!(same_identifiers("Vec<5> holds it", "it is held in Vec<5>"));
}

/// No number after it, no comparison: prose, generics and tags are left
/// alone, and so is a number with no operator.
#[test]
fn an_operator_with_no_number_after_it_is_nothing() {
    for text in [
        "a < b",
        "Vec<T>",
        "<h1>title</h1>",
        "x != 5",
        "3 - 5",
        "range 3-5",
        "see <v5",
        "v0.5.0",
        "from <..5",
    ] {
        assert_eq!(marks(text), Vec::new(), "{text:?}");
    }
}

/// An invisible character between the operator and the number hides
/// nothing.
#[test]
fn an_invisible_character_does_not_hide_a_comparison() {
    assert_eq!(marks("limit <\u{200B}5"), one("<", "5"));
    assert!(!same_identifiers("limit <\u{200B}5", "limit >\u{200B}5"));
}

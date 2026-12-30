#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;

fn params() -> Vec<String> {
    vec!["a".to_owned(), "b".to_owned()]
}

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

#[test]
fn reads_only_a_strictness_swap_between_two_parameters() {
    let params = params();
    assert!(StrictnessPair::read("a == b", "a === b", &params).is_some());
    assert!(StrictnessPair::read("a === b", "a == b", &params).is_some());
    assert!(StrictnessPair::read("a != b", "a !== b", &params).is_some());
    // Not a strictness swap.
    assert!(StrictnessPair::read("a == b", "a != b", &params).is_none());
    assert!(StrictnessPair::read("a == b", "a == b", &params).is_none());
    assert!(StrictnessPair::read("a == b", "b === a", &params).is_none());
    // A constant operand is the #20481 reader's.
    assert!(StrictnessPair::read("a == null", "a === null", &params).is_none());
    assert!(StrictnessPair::read("a == 1", "a === 1", &params).is_none());
    // Not a parameter, a member, or more than one comparison.
    assert!(StrictnessPair::read("a == c", "a === c", &params).is_none());
    assert!(StrictnessPair::read("a.x == b", "a.x === b", &params).is_none());
    assert!(StrictnessPair::read("a == b && a", "a === b && a", &params).is_none());
    assert!(StrictnessPair::read("a == a", "a === a", &params).is_none());
    // An operator inside a string literal is not one.
    assert!(StrictnessPair::read("a == \"==\"", "a === \"==\"", &params).is_none());
}

#[test]
fn credits_only_a_loosely_but_not_strictly_equal_literal_pair() -> Result<(), String> {
    let params = params();
    let pair = StrictnessPair::read("a == b", "a === b", &params).ok_or("the swap reads")?;
    for separating in [
        &["1", "'1'"][..],
        &["\"1\"", "1"],
        &["null", "undefined"],
        &["0", "''"],
        &["0", "\" \""],
        &["true", "1"],
        &["false", "'0'"],
        &["1.5", "'1.5'"],
        &["100", "'1e2'"],
    ] {
        assert!(
            pair.call_separates(&params, &args(separating)),
            "{separating:?}"
        );
    }
    for alike in [
        &["1", "1"][..],
        &["1", "2"],
        &["'x'", "'x'"],
        &["null", "null"],
        &["null", "0"],
        &["undefined", "''"],
        &["1", "'2'"],
        &["1", "'one'"],
        &["true", "'true'"],
        &["false", "true"],
    ] {
        assert!(!pair.call_separates(&params, &args(alike)), "{alike:?}");
    }
    // A cast or parentheses leave the literal's value alone.
    for cast in [
        &["1", "'1' as any"][..],
        &["1", "('1' as unknown) as string"],
        &["(1)", "<any>'1'"],
        &["null as any", "undefined!"],
        &["1", "'1' satisfies unknown"],
    ] {
        assert!(pair.call_separates(&params, &args(cast)), "{cast:?}");
    }
    assert!(!pair.call_separates(&params, &args(&["1 as any", "1 as any"])));
    // Unread values are no witness.
    for unread in [
        &["n", "'1'"][..],
        &["1"],
        &["16", "'0x10'"],
        &["7", "'007'"],
        &["1", "'1\\u0030'"],
        &["...xs"],
        &["Infinity", "'Infinity'"],
        &["1", "<() => void>'1'"],
        &["1", "('1'"],
    ] {
        assert!(!pair.call_separates(&params, &args(unread)), "{unread:?}");
    }
    Ok(())
}

#[test]
fn the_finding_names_both_versions_and_a_separating_pair() -> Result<(), String> {
    let params = params();
    let pair = StrictnessPair::read("a == b", "a === b", &params).ok_or("the swap reads")?;
    let line = pair.limitation("ser");
    assert!(line.contains("`a == b` into `a === b`"), "{line}");
    assert!(line.contains("`1` and `\"1\"`"), "{line}");
    let pair = StrictnessPair::read("a !== b", "a != b", &params).ok_or("the swap reads")?;
    assert!(pair.limitation("ser").contains("`a !== b` into `a != b`"));
    Ok(())
}

#[test]
fn reads_a_one_statement_return_line() {
    assert_eq!(returned_expression("  return a == b;"), Some("a == b"));
    assert_eq!(returned_expression("return a === b"), Some("a === b"));
    assert_eq!(returned_expression("returned = a == b;"), None);
    assert_eq!(returned_expression("return a == b; }"), None);
    assert_eq!(returned_expression("return;"), None);
}

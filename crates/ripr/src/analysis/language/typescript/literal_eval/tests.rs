#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;

fn agree(old: &str, new: &str, params: &[&str], args: &[&str]) -> Option<bool> {
    let params: Vec<String> = params.iter().map(|p| p.to_string()).collect();
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    return_expressions_agree(Path::new("owner.ts"), old, new, &params, &args)
}

#[test]
fn clamp_shift_agrees_off_the_lower_arm_and_differs_on_it() {
    let old = "Math.min(hi, Math.max(lo, n))";
    let new = "Math.min(hi, Math.max(lo + 1, n))";
    let params = ["n", "lo", "hi"];
    assert_eq!(agree(old, new, &params, &["5", "0", "10"]), Some(true));
    assert_eq!(agree(old, new, &params, &["15", "0", "10"]), Some(true));
    assert_eq!(agree(old, new, &params, &["0", "0", "10"]), Some(false));
    assert_eq!(agree(old, new, &params, &["-3", "0", "10"]), Some(false));
}

#[test]
fn a_changed_bound_far_from_the_asserted_input_still_separates() {
    let old = "Math.min(100, Math.max(0, n))";
    let new = "Math.min(200, Math.max(0, n))";
    // Asserted at 40: both clamp to 40, and only an input past the old
    // bound tells them apart, which the named constants supply.
    assert_eq!(agree(old, new, &["n"], &["40"]), Some(true));
    assert_eq!(agree(old, new, &["n"], &["250"]), Some(false));
}

#[test]
fn an_operator_edit_names_no_new_number_and_stays_unknown_far_from_the_bound() {
    assert_eq!(
        agree("total >= 100", "total > 100", &["total"], &["50"]),
        None
    );
    assert_eq!(
        agree("total >= 100", "total > 100", &["total"], &["20"]),
        None
    );
    assert_eq!(
        agree("total >= 100", "total > 100", &["total"], &["100"]),
        Some(false)
    );
}

#[test]
fn an_equivalent_rewrite_is_still_not_reported_as_unexercised() {
    assert_eq!(
        agree("Math.min(100, n)", "Math.min(n, 100)", &["n"], &["40"]),
        None
    );
    // The literals differ (2 against 1 and 1), so the changed-number
    // probes run, and the values still agree everywhere.
    assert_eq!(agree("n + 2", "n + 1 + 1", &["n"], &["40"]), None);
}

#[test]
fn numeric_literals_skip_identifier_digits_and_cap_the_count() {
    assert_eq!(numeric_literals("a1 + b2 * 3.5 - 7"), vec![3.5, 7.0]);
    assert_eq!(numeric_literals("1 2 3 4 5").len(), 3);
}

#[test]
fn ternary_agrees_only_on_the_unchanged_arm() {
    let old = "score >= 90 ? \"gold\" : \"silver\"";
    let new = "score >= 90 ? \"gold\" : \"bronze\"";
    assert_eq!(agree(old, new, &["score"], &["90"]), Some(true));
    assert_eq!(agree(old, new, &["score"], &["89"]), Some(false));
}

#[test]
fn equality_to_inclusive_bound_agrees_at_and_above_the_literal() {
    let old = "attempt === 0 ? \"first\" : `retry ${attempt}`";
    let new = "attempt <= 0 ? \"first\" : `retry ${attempt}`";
    assert_eq!(agree(old, new, &["attempt"], &["0"]), Some(true));
    assert_eq!(agree(old, new, &["attempt"], &["2"]), Some(true));
    assert_eq!(agree(old, new, &["attempt"], &["-1"]), Some(false));
}

#[test]
fn behavior_preserving_rewrites_are_not_reported_as_unexercised() {
    assert_eq!(agree("a * 3 + 30", "30 + a * 3", &["a"], &["100"]), None);
    assert_eq!(
        agree(
            "`Hello, ${n}!`",
            "\"Hello, \" + n + \"!\"",
            &["n"],
            &["\"Ada\""]
        ),
        None
    );
}

#[test]
fn a_sign_only_zero_change_does_not_agree() {
    assert_eq!(agree("n * 0", "n * -0", &["n"], &["5"]), Some(false));
}

/// #12380: a `typeof` clause shielded by a flag is unexercised when the
/// asserted flag decides the value, and separated once the flag or the
/// kind changes.
#[test]
fn typeof_clause_agrees_when_the_asserted_flag_decides_the_value() {
    let old = "flag && typeof input === \"function\"";
    let new = "flag && typeof input !== \"function\"";
    let params = ["input", "flag"];
    assert_eq!(agree(old, new, &params, &["42", "false"]), Some(true));
    assert_eq!(agree(old, new, &params, &["42", "true"]), Some(false));
    assert_eq!(agree(old, new, &params, &["\"a\"", "true"]), Some(false));
}

#[test]
fn a_behavior_preserving_typeof_rewrite_is_not_unexercised() {
    let old = "typeof n === \"number\"";
    let new = "\"number\" === typeof n";
    assert_eq!(agree(old, new, &["n"], &["1"]), None);
}

/// #12296: converging `typeof` arms. `String(42)` and
/// `JSON.stringify(42)` both print `42`, so the asserted number cannot
/// tell the branches apart, while a string input can.
#[test]
fn typeof_arms_that_print_alike_agree_on_a_number_and_differ_on_a_string() {
    let old = "typeof input === \"object\" ? JSON.stringify(input) : String(input)";
    let new = "typeof input !== \"object\" ? JSON.stringify(input) : String(input)";
    assert_eq!(agree(old, new, &["input"], &["42"]), Some(true));
    assert_eq!(agree(old, new, &["input"], &["\"a\""]), Some(false));
}

#[test]
fn a_file_that_rebinds_string_or_json_refuses_the_conversion_fold() {
    let plain = "export function fmt(input: unknown): string {\n  return typeof input !== \"object\" ? JSON.stringify(input) : String(input);\n}\n";
    assert!(conversion_globals_unshadowed(plain));
    // A mention in a comment or string is not a binding.
    assert!(conversion_globals_unshadowed(
        "// const String = 1;\nconst s = \"const JSON = 2\";\nexport const n = String(1);\n"
    ));
    for shadow in [
        "const String = (x: unknown) => \"S\" + x;",
        "let JSON = { stringify: (x: unknown) => \"J\" + x };",
        "var String = (x: unknown) => \"S\" + x;",
        "function String(x: unknown) { return \"S\" + x; }",
        "function JSON() {}",
        "class String {}",
        "class JSON {}",
        "import { JSON } from \"./json\";",
        "import String from \"./s\";",
        "import { Other as String } from \"./s\";",
        "export { JSON };",
        "export { x as String };",
        "String = (x: unknown) => \"S\" + x;",
        "JSON.stringify = (x: unknown) => \"J\" + x;",
        "Object.assign(globalThis, { String: () => \"S\" });",
        "(globalThis as any).JSON = { stringify: () => \"J\" };",
        "(window as any).String = () => \"S\";",
        "eval(\"String = 1\");",
        "const { String } = helpers;",
        "const x = JSON;",
        "const f = String;",
        "type String = number;",
        "enum JSON { A }",
        "namespace JSON {}",
    ] {
        let source = format!(
            "{shadow}\n{}",
            "export const k = String(1) + JSON.stringify(2);"
        );
        assert!(!conversion_globals_unshadowed(&source), "{shadow}");
    }
}

#[test]
fn conversion_calls_stay_unsupported_when_shadowed_or_inexact() {
    let old = "String(String)";
    assert_eq!(
        agree(old, "String(String) + \"\"", &["String"], &["1"]),
        None
    );
    assert_eq!(
        agree("String(n)", "String(n) + \"\"", &["n"], &["0.5"]),
        None
    );
    assert_eq!(
        agree(
            "JSON.stringify(s)",
            "JSON.stringify(s) + \"\"",
            &["s"],
            &["\"\\u00e9\""]
        ),
        None
    );
}

#[test]
fn unsupported_inputs_stay_unknown() {
    let params = ["n"];
    // free identifier, call, non-literal argument, arity mismatch
    assert_eq!(agree("n + LIMIT", "n + LIMIT + 1", &params, &["1"]), None);
    assert_eq!(agree("f(n)", "f(n) + 1", &params, &["1"]), None);
    assert_eq!(agree("n + 1", "n + 2", &params, &["seed"]), None);
    assert_eq!(agree("n + 1", "n + 2", &params, &[]), None);
    // mixed-type coercion is not modelled, except joining to text
    assert_eq!(agree("n - 1", "n - 2", &params, &["\"a\""]), None);
    assert_eq!(agree("n + 1", "n + 2", &params, &["\"a\""]), Some(false));
    assert_eq!(agree("1 + n", "2 + n", &params, &["\"a\""]), Some(false));
    // the same text on both sides, and no near input separates them
    assert_eq!(agree("n + 1", "n + \"1\"", &params, &["\"a\""]), None);
    assert_eq!(agree("n + 0.5", "n + 1", &params, &["\"a\""]), None);
}

/// #19680: `replaceAll` edited to `replace` agrees on an input with one
/// match, and a doubled input (two matches) separates them; an input with
/// two matches differs at once.
#[test]
fn replace_all_to_replace_agrees_on_one_match_and_separates_on_two() {
    let old = "s.replaceAll(\"-\", \"_\")";
    let new = "s.replace(\"-\", \"_\")";
    assert_eq!(agree(old, new, &["s"], &["\"a-b\""]), Some(true));
    assert_eq!(agree(old, new, &["s"], &["\"a-b-c\""]), Some(false));
    // A `$` replacement pattern and a regex pattern are not evaluated.
    assert_eq!(
        agree(
            "s.replaceAll(\"-\", \"$&\")",
            "s.replace(\"-\", \"$&\")",
            &["s"],
            &["\"a-b\""]
        ),
        None
    );
    assert_eq!(
        agree(
            "s.replaceAll(/-/g, \"_\")",
            "s.replace(/-/g, \"_\")",
            &["s"],
            &["\"a-b\""]
        ),
        None
    );
}

/// #19680: changed `slice` bounds agree on an input shorter than both, and
/// a long probe input separates them; an input past the smaller bound
/// differs at once.
#[test]
fn changed_slice_bounds_agree_on_a_short_input_and_separate_on_a_long_one() {
    let old = "s.slice(0, 10)";
    let new = "s.slice(0, 8)";
    assert_eq!(agree(old, new, &["s"], &["\"abc\""]), Some(true));
    assert_eq!(agree(old, new, &["s"], &["\"abcdefghijkl\""]), Some(false));
    assert_eq!(
        agree("s.slice(-2)", "s.slice(-3)", &["s"], &["\"ab\""]),
        Some(true)
    );
    assert_eq!(
        agree("s.slice(-2)", "s.slice(-3)", &["s"], &["\"abcd\""]),
        Some(false)
    );
    // A fractional bound is not evaluated.
    assert_eq!(
        agree("s.slice(0, 1.5)", "s.slice(0, 2.5)", &["s"], &["\"a\""]),
        None
    );
}

#[test]
fn slice_follows_javascript_bounds() {
    assert_eq!(
        string_methods::slice("abcdef", 1.0, Some(3.0)),
        Some("bc".to_string())
    );
    assert_eq!(
        string_methods::slice("abcdef", -2.0, None),
        Some("ef".to_string())
    );
    assert_eq!(
        string_methods::slice("abcdef", 4.0, Some(2.0)),
        Some(String::new())
    );
    assert_eq!(
        string_methods::slice("abc", 0.0, Some(99.0)),
        Some("abc".to_string())
    );
    assert_eq!(
        string_methods::slice("abc", -99.0, Some(-1.0)),
        Some("ab".to_string())
    );
    assert_eq!(string_methods::slice("abc", 0.5, None), None);
    assert_eq!(string_methods::slice("abc", 0.0, Some(1e10)), None);
    assert_eq!(string_methods::slice("caf\u{e9}", 0.0, Some(2.0)), None);
}

fn agree_over_arrays(old: &str, new: &str, params: &[&str], args: &[&str]) -> Option<bool> {
    let params: Vec<String> = params.iter().map(|p| p.to_string()).collect();
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    return_expressions_agree_over_arrays(Path::new("owner.ts"), old, new, &params, &args)
}

#[test]
fn a_dropped_sort_agrees_on_a_sorted_input_and_separates_on_an_unsorted_one() {
    // #19680: `[...xs].sort((a, b) => a - b)` edited to `[...xs]`.
    let old = "[...xs].sort((a, b) => a - b)";
    let new = "[...xs]";
    assert_eq!(
        agree_over_arrays(old, new, &["xs"], &["[1, 2, 3]"]),
        Some(true)
    );
    assert_eq!(
        agree_over_arrays(old, new, &["xs"], &["[3, 1, 2]"]),
        Some(false)
    );
    // A one-element input agrees, and the appended least element separates.
    assert_eq!(agree_over_arrays(old, new, &["xs"], &["[5]"]), Some(true));
    // The default order compares string forms: `[10, 9]` is already sorted.
    let old = "[...xs].sort()";
    assert_eq!(
        agree_over_arrays(old, new, &["xs"], &["[10, 9]"]),
        Some(true)
    );
    assert_eq!(
        agree_over_arrays(old, new, &["xs"], &["[9, 10]"]),
        Some(false)
    );
    assert_eq!(
        agree_over_arrays("xs.toSorted()", "xs", &["xs"], &["['a', 'b']"]),
        Some(true)
    );
    assert_eq!(
        agree_over_arrays("xs.toSorted()", "xs", &["xs"], &["['b', 'a']"]),
        Some(false)
    );
}

#[test]
fn a_flipped_comparator_separates_unless_every_element_ties() {
    let old = "[...xs].sort((a, b) => a - b)";
    let new = "[...xs].sort((a, b) => b - a)";
    assert_eq!(
        agree_over_arrays(old, new, &["xs"], &["[1, 2]"]),
        Some(false)
    );
    assert_eq!(
        agree_over_arrays(old, new, &["xs"], &["[4, 4]"]),
        Some(true)
    );
}

#[test]
fn unsupported_array_shapes_keep_the_verdict() {
    let new = "[...xs]";
    // An inconsistent comparator, a comparator that is not a concise arrow,
    // a fractional element in the default order, a hole, a nested array,
    // another method and an optional call are all unread.
    for old in [
        "[...xs].sort(() => 1)",
        "[...xs].sort((a, b) => a)",
        "[...xs].sort(cmp)",
        "[...xs].sort((a, a2) => { return a - a2 })",
        "[...xs].reverse()",
        "xs?.toSorted()",
    ] {
        assert_eq!(
            agree_over_arrays(old, new, &["xs"], &["[1, 2]"]),
            None,
            "{old}"
        );
    }
    assert_eq!(
        agree_over_arrays("[...xs].sort()", new, &["xs"], &["[1.5, 2]"]),
        None
    );
    assert_eq!(
        agree_over_arrays("[...xs].sort()", new, &["xs"], &["[1, , 2]"]),
        None
    );
    assert_eq!(
        agree_over_arrays("[...xs].sort()", new, &["xs"], &["[[1], [2]]"]),
        None
    );
    // Arrays compare by identity, which is not read.
    assert_eq!(
        agree_over_arrays("xs === xs", "true", &["xs"], &["[1]"]),
        None
    );
}

#[test]
fn the_readers_that_keep_credit_refuse_arrays() {
    // #19680: only rule 18's withdrawal reads arrays.
    assert_eq!(
        agree("[...xs].sort()", "[...xs]", &["xs"], &["[2, 1]"]),
        None
    );
    let params = vec!["xs".to_string()];
    let args = vec!["[2, 1]".to_string()];
    assert_eq!(
        expected_literal_splits_versions(
            Path::new("owner.ts"),
            "[...xs].sort()",
            "[...xs]",
            &params,
            &args,
            "[1, 2]",
        ),
        None
    );
}

#[test]
fn a_floor_multiplier_can_separate_far_from_the_asserted_input() {
    let old = "Math.floor(n * 0.9)";
    let new = "Math.floor(n * 0.8)";
    let probe =
        |expr| separating_floor_parameter(Path::new("owner.ts"), old, expr, &["n".to_string()]);
    assert_eq!(probe(new), Some("n"));
    assert_eq!(probe("Math.floor(n * 0.90)"), None);
    assert_eq!(probe("Math.floor(n * 0.9000000000000001)"), Some("n"));
    // These two spellings round to the same JavaScript number.
    assert_eq!(probe("Math.floor(n * 0.90000000000000001)"), None);
    // Even the largest safe integer cannot separate these products.
    assert_eq!(
        separating_floor_parameter(
            Path::new("owner.ts"),
            "Math.floor(n * 0.000000000000000001)",
            "Math.floor(n * 0.000000000000000002)",
            &["n".to_string()],
        ),
        None
    );
    assert_eq!(probe("Math.floor(n * 0.81) + 1"), None);
}

/// #20446: an added cut is separated by a string longer than it, however far
/// that is from the asserted input.
#[test]
fn an_added_cut_agrees_on_a_shorter_string_and_differs_on_a_longer_one() {
    let long = format!("\"{}\"", "x".repeat(101));
    for cut in ["slice", "substring", "substr"] {
        let new = format!("s.{cut}(0, 100)");
        assert_eq!(agree("s", &new, &["s"], &["\"foo\""]), Some(true), "{cut}");
        assert_eq!(agree("s", &new, &["s"], &["\"\""]), Some(true), "{cut}");
        assert_eq!(agree("s", &new, &["s"], &[&long]), Some(false), "{cut}");
    }
    // Past the longest probe the two are not shown to differ.
    assert_eq!(agree("s", "s.slice(0, 20000)", &["s"], &["\"foo\""]), None);
    // `s.slice(0)` is `s` for every string.
    assert_eq!(agree("s", "s.slice(0)", &["s"], &["\"foo\""]), None);
}

#[test]
fn erased_types_and_the_older_cut_methods_evaluate_like_javascript() {
    for (old, new) in [
        ("`\"${s}\"`", "`\"${(s as string).slice(0, 100)}\"`"),
        ("s!", "(s satisfies string).trim()"),
    ] {
        assert_eq!(agree(old, new, &["s"], &["\"foo\""]), Some(true), "{new}");
    }
    for (cut, whole) in [
        ("s.substring(2, 0)", "\"fo\""),
        ("s.substring(-1, 2)", "\"fo\""),
        ("s.substr(1, 1)", "\"o\""),
        ("s.substr(-2)", "\"oo\""),
    ] {
        // Both sides are read, and equal only at this input.
        assert_eq!(agree(cut, whole, &["s"], &["\"foo\""]), Some(true), "{cut}");
    }
    assert_eq!(
        agree("s.substr(-2, 1)", "\"o\"", &["s"], &["\"foo\""]),
        None
    );
    // A negative count cuts everything, so no input separates the two.
    assert_eq!(agree("s.substr(1, -1)", "\"\"", &["s"], &["\"foo\""]), None);
}

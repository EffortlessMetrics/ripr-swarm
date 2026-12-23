//! #17417: added input-conditional alternative detection.

use super::added_alternative_guard::*;

/// Appended needles and whether they compare case-insensitively.
type ActivatingSet = (Option<Vec<String>>, bool);

fn needles(old: &str, new: &str) -> Option<Vec<String>> {
    ts_added_alternative(old, new).and_then(|found| found.needles)
}

#[test]
fn appended_searched_array_element_is_an_added_alternative() -> Result<(), String> {
    let found = ts_added_alternative(
        r#"return ["./", "../"].some((p) => input.startsWith(p));"#,
        r#"return ["./", "../", ".../"].some((p) => input.startsWith(p));"#,
    );
    let found = found.ok_or("added element not read")?;
    assert_eq!(
        found.kind,
        AddedAlternativeKind::ArrayElement {
            method: "some".to_string()
        }
    );
    assert_eq!(found.added, r#"".../""#);
    assert_eq!(found.needles, Some(vec![".../".to_string()]));
    Ok(())
}

#[test]
fn leading_and_middle_elements_are_added_alternatives() {
    assert_eq!(
        needles(
            r#"return ["b", "c"].includes(x);"#,
            r#"return ["a", "b", "c"].includes(x);"#
        ),
        Some(vec!["a".to_string()])
    );
    assert_eq!(
        needles(
            r#"return ["a", "c"].includes(x);"#,
            r#"return ["a", "b", "c"].includes(x);"#
        ),
        Some(vec!["b".to_string()])
    );
}

#[test]
fn index_searches_read_only_an_appended_element() {
    // Prepending or inserting shifts the position of every later element,
    // so an exact index assertion on an existing input sees the change.
    assert_eq!(
        ts_added_alternative(
            r#"return ["a"].indexOf(input);"#,
            r#"return ["z", "a"].indexOf(input);"#
        ),
        None
    );
    assert_eq!(
        ts_added_alternative(
            r#"return ["a", "c"].findIndex((p) => s.startsWith(p));"#,
            r#"return ["a", "b", "c"].findIndex((p) => s.startsWith(p));"#
        ),
        None
    );
    // Appending leaves every existing position as it was.
    assert_eq!(
        needles(
            r#"return ["a"].indexOf(input);"#,
            r#"return ["a", "z"].indexOf(input);"#
        ),
        Some(vec!["z".to_string()])
    );
    // A value search is not shifted by a leading element.
    assert_eq!(
        needles(
            r#"return ["a"].includes(input);"#,
            r#"return ["z", "a"].includes(input);"#
        ),
        Some(vec!["z".to_string()])
    );
}

#[test]
fn callback_searches_read_only_an_input_holding_test() {
    // Each row's existing test already tells the versions apart: the
    // callback tests the element against the input, so the added element
    // can win for an input that does not hold it.
    for (old, new) in [
        (
            r#"return ["abc", "x"].findLastIndex((p) => p.startsWith(s));"#,
            r#"return ["abc", "x", "abd"].findLastIndex((p) => p.startsWith(s));"#,
        ),
        (
            r#"return ["abc", "x"].findLast((p) => p.startsWith(s));"#,
            r#"return ["abc", "x", "abd"].findLast((p) => p.startsWith(s));"#,
        ),
        (
            r#"return ["abc", "x"].find((p) => p.startsWith(s));"#,
            r#"return ["abd", "abc", "x"].find((p) => p.startsWith(s));"#,
        ),
        (
            r#"return ["x"].some((p) => p.startsWith(s));"#,
            r#"return ["x", "abd"].some((p) => p.startsWith(s));"#,
        ),
        // A call on the input changes which inputs hold the element.
        (
            r#"return ["a"].some((p) => s.toLowerCase().includes(p));"#,
            r#"return ["a", "b"].some((p) => s.toLowerCase().includes(p));"#,
        ),
    ] {
        assert_eq!(ts_added_alternative(old, new), None, "{new}");
    }
    // Forms that test the input against the element stay readable.
    for (old, new) in [
        (
            r#"return ["a"].some(p => s.endsWith(p));"#,
            r#"return ["a", "b"].some(p => s.endsWith(p));"#,
        ),
        (
            r#"return ["a"].find((p: string) => { return opts.name === p; });"#,
            r#"return ["a", "b"].find((p: string) => { return opts.name === p; });"#,
        ),
        (
            r#"return ["a"].findLast((p) => p === s);"#,
            r#"return ["a", "b"].findLast((p) => p === s);"#,
        ),
    ] {
        assert_eq!(needles(old, new), Some(vec!["b".to_string()]), "{new}");
    }
}

#[test]
fn unsearched_or_non_literal_arrays_are_not_alternatives() {
    // A returned array changes every result: any exact assertion sees it.
    assert_eq!(
        ts_added_alternative(r#"return ["a", "b"];"#, r#"return ["a", "b", "c"];"#),
        None
    );
    // `.map` is not a search.
    assert_eq!(
        ts_added_alternative(
            r#"return ["a", "b"].map((p) => s + p);"#,
            r#"return ["a", "b", "c"].map((p) => s + p);"#
        ),
        None
    );
    // A non-literal element has no readable activating text.
    assert_eq!(
        ts_added_alternative(
            r#"return [A, B].includes(x);"#,
            r#"return [A, B, C].includes(x);"#
        ),
        None
    );
    // The reverse edit (a dropped element) is not read here.
    assert_eq!(
        ts_added_alternative(
            r#"return ["./", "../", ".../"].some((p) => s.startsWith(p));"#,
            r#"return ["./", "../"].some((p) => s.startsWith(p));"#
        ),
        None
    );
}

#[test]
fn appended_replace_reads_literal_regex_and_string_patterns() -> Result<(), String> {
    let found = ts_added_alternative(
        r#"return s.replace(/&/g, "&amp;");"#,
        r#"return s.replace(/&/g, "&amp;").replace(/~/g, "&#126;");"#,
    );
    let found = found.ok_or("appended replace not read")?;
    assert_eq!(
        found.kind,
        AddedAlternativeKind::ChainedReplace {
            method: "replace".to_string()
        }
    );
    assert_eq!(found.needles, Some(vec!["~".to_string()]));
    assert_eq!(
        needles(
            r#"return s.trim();"#,
            r#"return s.trim().replaceAll("--", "-");"#
        ),
        Some(vec!["--".to_string()])
    );
    assert_eq!(
        needles(
            r#"return s.replace(/&/g, "&amp;");"#,
            r#"return s.replace(/&/g, "&amp;").replace(/[<>]/g, "");"#
        ),
        Some(vec!["<".to_string(), ">".to_string()])
    );
    assert_eq!(
        needles(r#"return s;"#, r#"return s.replace(/\./g, "_");"#),
        Some(vec![".".to_string()])
    );
    Ok(())
}

#[test]
fn unreadable_replace_pattern_has_no_needles() -> Result<(), String> {
    let found = ts_added_alternative(r#"return s;"#, r#"return s.replace(/\s+/g, " ");"#);
    let found = found.ok_or("appended replace not read")?;
    assert_eq!(found.needles, None);
    assert!(
        found
            .limitation("norm")
            .contains("an input the added pattern matches")
    );
    Ok(())
}

#[test]
fn repeated_single_atom_patterns_read_as_the_atom() {
    let digits: Vec<String> = ('0'..='9').map(String::from).collect();
    assert_eq!(
        needles(r#"return s;"#, r#"return s.replace(/\d+/g, "");"#),
        Some(digits.clone())
    );
    assert_eq!(
        needles(r#"return s;"#, r#"return s.replace(/\d/g, "");"#),
        Some(digits)
    );
    assert_eq!(
        needles(r#"return s;"#, r#"return s.replace(/;+/g, "");"#),
        Some(vec![";".to_string()])
    );
    assert_eq!(
        needles(r#"return s;"#, r#"return s.replace(/[<>]+/g, "");"#),
        Some(vec!["<".to_string(), ">".to_string()])
    );
    // A repeat over more than one atom, or `\d` inside a longer body, is
    // not literal text.
    assert_eq!(
        needles(r#"return s;"#, r#"return s.replace(/ab+/g, "");"#),
        None
    );
    assert_eq!(
        needles(r#"return s;"#, r#"return s.replace(/a\d/g, "");"#),
        None
    );
}

#[test]
fn a_concatenated_needle_names_every_input_in_the_limitation() -> Result<(), String> {
    let found = ts_added_alternative(
        r#"return (s + ";");"#,
        r#"return (s + ";").replace(/;/g, "");"#,
    )
    .ok_or("appended replace not read")?;
    assert_eq!(found.base.as_deref(), Some("s"));
    let line = found.limitation("f");
    assert!(
        line.contains("which changes the result for every input,"),
        "{line}"
    );
    Ok(())
}

#[test]
fn a_suffix_concat_anchors_the_head_of_a_longer_needle() -> Result<(), String> {
    // #20047: `(s + "b")` completes `ab` for an input ending in `a`.
    let found = ts_added_alternative(
        r#"return (s + "b");"#,
        r#"return (s + "b").replace(/ab/g, "X");"#,
    )
    .ok_or("appended replace not read")?;
    assert_eq!(found.base.as_deref(), Some("s"));
    assert_eq!(found.suffix_anchors, vec!["a".to_string()]);
    assert_eq!(found.needles, Some(vec!["ab".to_string()]));
    let line = found.limitation("f");
    assert!(
        line.contains("only for an input holding `ab` or ending in `a`,"),
        "{line}"
    );
    // A text that does not start with the needle's tail anchors nothing.
    let other = ts_added_alternative(
        r#"return (s + "c");"#,
        r#"return (s + "c").replace(/ab/g, "X");"#,
    )
    .ok_or("appended replace not read")?;
    assert!(other.suffix_anchors.is_empty());
    // A prefix concat keeps the plain reading.
    let prefix = ts_added_alternative(
        r#"return ("b" + s);"#,
        r#"return ("b" + s).replace(/ba/g, "X");"#,
    )
    .ok_or("appended replace not read")?;
    assert!(prefix.suffix_anchors.is_empty());
    assert_eq!(found.suffix_text.as_deref(), Some("b"));
    // The final-sigma control in the integration matrix reaches the anchor
    // path, so its withheld reading comes from evaluating the join.
    let sigma = ts_added_alternative(
        r#"return (s + "b").toLowerCase();"#,
        r#"return (s + "b").toLowerCase().replace(/ςb/g, "X");"#,
    )
    .ok_or("appended replace not read")?;
    assert_eq!(sigma.suffix_anchors, vec!["ς".to_string()]);
    Ok(())
}

#[test]
fn other_edits_are_not_added_alternatives() {
    // A changed element is not an addition.
    assert_eq!(
        ts_added_alternative(
            r#"return ["./", "../"].some((p) => s.startsWith(p));"#,
            r#"return ["./", "..\\"].some((p) => s.startsWith(p));"#
        ),
        None
    );
    // An appended non-replace call is not an alternative.
    assert_eq!(
        ts_added_alternative(r#"return s.trim();"#, r#"return s.trim().toLowerCase();"#),
        None
    );
    // A call written inside a string literal is text, not a chained call.
    assert_eq!(
        ts_added_alternative(
            r#"return s.replace(/&/g, "&amp;");"#,
            r#"return s.replace(/&/g, "&amp;.replace(/~/g, '')");"#
        ),
        None
    );
    // A `||` operand belongs to the #16969 rule.
    assert_eq!(
        ts_added_alternative(
            r#"return s.startsWith("./");"#,
            r#"return s.startsWith("./") || s.startsWith("../");"#
        ),
        None
    );
}

#[test]
fn limitation_names_the_added_element_and_activating_input() -> Result<(), String> {
    let found = ts_added_alternative(
        r#"return ["./", "../"].some((p) => input.startsWith(p));"#,
        r#"return ["./", "../", ".../"].some((p) => input.startsWith(p));"#,
    )
    .ok_or("added element not read")?;
    let line = found.limitation("isRelative");
    assert!(line.contains("only adds the element `\".../\"`"), "{line}");
    assert!(line.contains("an input holding `.../`"), "{line}");
    Ok(())
}

#[test]
fn value_search_through_a_case_change_folds_the_activating_input() -> Result<(), String> {
    let read = |element: &str, argument: &str| {
        ts_added_alternative(
            &format!(r#"return ["a"].includes({argument});"#),
            &format!(r#"return ["a", "{element}"].includes({argument});"#),
        )
        .map(|found| (found.needles, found.case_insensitive))
    };
    let b = Some(vec!["b".to_string()]);
    // #17589: `["a"].includes(s.toLowerCase())` gaining `"b"` is activated by
    // `B`, so the witness compares case-insensitively.
    for argument in [
        "s.toLowerCase()",
        "s.toUpperCase().toLowerCase()",
        "opts.key.trim().toLocaleLowerCase()",
    ] {
        assert_eq!(read("b", argument), Some((b.clone(), true)), "{argument}");
    }
    assert_eq!(
        read("B", "s.toUpperCase()"),
        Some((Some(vec!["B".to_string()]), true))
    );
    // A lowered argument never equals `"B"`: no input activates it.
    assert_eq!(read("B", "s.toLowerCase()"), Some((None, false)));
    assert_eq!(
        read("b", "s.toLowerCase().toUpperCase()"),
        Some((None, false))
    );
    // A negative `fromIndex` that shifts onto the appended element only.
    let found = ts_added_alternative(
        r#"return ["b"].includes(s.toLowerCase(), -1);"#,
        r#"return ["b", "B"].includes(s.toLowerCase(), -1);"#,
    )
    .ok_or("from-index addition not read")?;
    assert_eq!(found.needles, None);
    assert_eq!(
        found
            .from_index_shift
            .as_ref()
            .map(|shift| shift.priors.clone()),
        Some(vec!["b".to_string()])
    );
    // Any other argument keeps the plain reading: the activating input must
    // still hold the element, and a `fromIndex` can only skip it.
    for argument in [
        "s",
        "s.trim()",
        "String(s)",
        "s, 0",
        "s.length > 0 ? s : s",
        "f(s).toLowerCase()",
    ] {
        assert_eq!(read("b", argument), Some((b.clone(), false)), "{argument}");
    }
    assert_eq!(
        ts_added_alternative(
            r#"return ["a", "b"].includes(s.toLowerCase(), -1);"#,
            r#"return ["a", "b", "B"].includes(s.toLowerCase(), -1);"#,
        )
        .and_then(|found| found.from_index_shift.map(|shift| shift.priors)),
        Some(vec!["b".to_string()]),
        "only the prior suffix element leaves the search window, not earlier entries"
    );
    assert_eq!(
        ts_added_alternative(
            r#"return ["b"].lastIndexOf(s.toLowerCase(), -1);"#,
            r#"return ["b", "B"].lastIndexOf(s.toLowerCase(), -1);"#,
        )
        .and_then(|found| found.from_index_shift),
        None,
        "backward lastIndexOf keeps the plain reading"
    );
    assert!(
        ts_added_alternative(
            r#"return ["B"].includes(s.toUpperCase(), -1);"#,
            r#"return ["B", "b"].includes(s.toUpperCase(), -1);"#,
        )
        .is_some_and(|found| found.from_index_shift.is_some())
    );
    let upper_b_shift = ts_added_alternative(
        r#"return ["b"].includes(s.toUpperCase(), -1);"#,
        r#"return ["b", "B"].includes(s.toUpperCase(), -1);"#,
    )
    .ok_or("uppercase from-index addition not read")?;
    assert_eq!(
        upper_b_shift
            .from_index_shift
            .as_ref()
            .map(|shift| shift.priors.clone()),
        Some(vec!["b".to_string()])
    );
    assert_eq!(upper_b_shift.needles, None);
    assert_eq!(
        ts_added_alternative(
            r#"s.replace(/x/g, ";")"#,
            r#"s.replace(/x/g, ";").replace(/;/y, "")"#,
        )
        .and_then(|found| found.sticky_literal),
        None,
        "a sticky step after an earlier replace stays fail-closed"
    );
    assert_eq!(
        ts_added_alternative(
            r#"s.replace(/x/iy, ";")"#,
            r#"s.replace(/x/iy, ";").replace(/;/g, "")"#,
        )
        .and_then(|found| found.sticky_literal),
        None,
        "a case-insensitive sticky replace does not borrow a case-sensitive widen"
    );
    Ok(())
}

#[test]
fn loose_equality_callbacks_are_not_read() {
    // `==` coerces: `["no", "01"].some((p) => p == s)` is true for `s = true`,
    // which does not hold `01` (#18570 review).
    for predicate in ["(p) => p == s", "(p) => s == p"] {
        assert_eq!(
            ts_added_alternative(
                &format!(r#"return ["no"].some({predicate});"#),
                &format!(r#"return ["no", "01"].some({predicate});"#)
            ),
            None,
            "{predicate}"
        );
    }
}

#[test]
fn appended_replace_widens_its_activating_set_only_where_exact() -> Result<(), String> {
    let read = |old: &str, new: &str| -> Result<(Option<Vec<String>>, bool), String> {
        let found = ts_added_alternative(old, new).ok_or(format!("{new}: not read"))?;
        Ok((found.needles, found.case_insensitive))
    };
    let strings = |items: &[&str]| {
        Some(
            items
                .iter()
                .map(|item| item.to_string())
                .collect::<Vec<_>>(),
        )
    };
    let cases: &[(&str, &str, ActivatingSet)] = &[
        // #17589: `"&amp;"` writes the `;` the appended call removes, so an
        // input holding `&` activates it too.
        (
            r#"s.replace(/&/g, "&amp;")"#,
            r#".replace(/;/g, "")"#,
            (strings(&[";", "&"]), false),
        ),
        (
            r#"s.replace(/[&<]/g, ";")"#,
            r#".replace(/;/g, "")"#,
            (strings(&[";", "&", "<"]), false),
        ),
        (
            r#"s.replaceAll("a", "~")"#,
            r#".replace(/~/g, "-")"#,
            (strings(&["~", "a"]), false),
        ),
        // A replacement without the needle adds nothing (the #17417 shape),
        // compared case-sensitively without an `i` flag.
        (
            r#"s.replace(/&/g, "&amp;")"#,
            r#".replace(/~/g, "&#126;")"#,
            (strings(&["~"]), false),
        ),
        (
            r#"s.replace(/x/g, "A")"#,
            r#".replace(/a/g, "")"#,
            (strings(&["a"]), false),
        ),
        // An `i` pattern folds the replacement compare.
        (
            r#"s.replace(/&/g, "AMP")"#,
            r#".replace(/a/gi, "")"#,
            (strings(&["a", "&"]), true),
        ),
        // A case change keeps only needles in its case, and folds them.
        (
            r#"s.toUpperCase()"#,
            r#".replace(/A/g, "x")"#,
            (strings(&["A"]), true),
        ),
        (
            r#"s.toLowerCase()"#,
            r#".replace(/A/g, "x")"#,
            (None, false),
        ),
        // A trim step and a dotted base keep the reading.
        (
            r#"opts.text.trim().replace(/&/g, "&amp;")"#,
            r#".replace(/~/g, "")"#,
            (strings(&["~"]), false),
        ),
        // Anything inexact keeps the plain reading, never the ladder: a
        // function or `$` replacement, a longer needle after a replace, an
        // unreadable earlier pattern that may write the needle, a base or
        // call the reader cannot follow.
        (
            r#"s.replace(/a/g, (m) => m.toUpperCase())"#,
            r#".replace(/;/g, "")"#,
            (strings(&[";"]), false),
        ),
        (
            r#"s.replace(/(a)/g, "$1;")"#,
            r#".replace(/;/g, "")"#,
            (strings(&[";", "a"]), false),
        ),
        (
            r#"s.replace(/(a)/g, "$1")"#,
            r#".replace(/;/g, "")"#,
            (strings(&[";"]), false),
        ),
        (
            // #19614: the earlier empty replacement deletes `-`, so the
            // widened set also credits `a-b`, whose `-` deletion joins it
            // into the appended needle `ab`.
            r#"s.replace(/-/g, "")"#,
            r#".replace(/ab/g, "X")"#,
            (strings(&["ab", "a-b"]), false),
        ),
        (
            r#"(s + "b")"#,
            r#".replace(/ab/g, "X")"#,
            (strings(&["ab"]), false),
        ),
        (
            r#"(s.trim() + ";")"#,
            r#".replace(/;/g, "")"#,
            (strings(&[";"]), false),
        ),
        (
            r#"(s + ";" + t)"#,
            r#".replace(/;/g, "")"#,
            (strings(&[";"]), false),
        ),
        (
            r#"s.replace(/a/g, (m = ";") => m)"#,
            r#".replace(/;/g, "")"#,
            (strings(&[";"]), false),
        ),
        // #19614: a `\d+` pattern reads as its digits, a constant arrow
        // replacement as its string, and a `name + "text"` base holding a
        // needle activates every input (the empty needle).
        (
            r#"s.replace(/\d+/g, ";")"#,
            r#".replace(/;/g, "")"#,
            (
                strings(&[";", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9"]),
                false,
            ),
        ),
        (
            r#"s.replace(/a/g, () => ";")"#,
            r#".replace(/;/g, "")"#,
            (strings(&[";", "a"]), false),
        ),
        (
            r#"(s + ";")"#,
            r#".replace(/;/g, "")"#,
            (strings(&[""]), false),
        ),
        (
            r#"(";" + s)"#,
            r#".replace(/;/g, "")"#,
            (strings(&[""]), false),
        ),
        (
            r#"(s + "x")"#,
            r#".replace(/;/g, "")"#,
            (strings(&[";"]), false),
        ),
        // Multi-byte text before the `+`: the split is by character, so
        // the base still reads as `s`.
        (
            r#"("€€" + s)"#,
            r#".replace(/;/g, "")"#,
            (strings(&[";"]), false),
        ),
        (
            r#"("€;" + s)"#,
            r#".replace(/;/g, "")"#,
            (strings(&[""]), false),
        ),
        (
            r#"encode(s)"#,
            r#".replace(/~/g, "")"#,
            (strings(&["~"]), false),
        ),
        (
            r#"s.normalize("NFD")"#,
            r#".replace(/~/g, "")"#,
            (strings(&["~"]), false),
        ),
        // A later step that may remove the written needle, a trim that may
        // drop a whitespace needle, and sticky patterns keep the plain
        // reading.
        (
            r#"s.replace(/x/g, ";").replaceAll(";", "")"#,
            r#".replace(/;/g, "-")"#,
            (strings(&[";"]), false),
        ),
        (
            r#"s.replace(/x/g, " ").trim()"#,
            r#".replace(/ /g, "")"#,
            (strings(&[" "]), false),
        ),
        (
            r#"s.replace(/x/y, ";")"#,
            r#".replace(/;/g, "")"#,
            (strings(&[";"]), false),
        ),
        (
            r#"s.replace(/x/g, ";")"#,
            r#".replace(/;/y, "")"#,
            (strings(&[";"]), false),
        ),
    ];
    for (old, appended, expected) in cases {
        assert_eq!(
            read(
                &format!("return {old};"),
                &format!("return {old}{appended};")
            )?,
            *expected,
            "{old}{appended}"
        );
    }
    Ok(())
}

//! #17417: added input-conditional alternative detection.

use super::added_alternative_guard::*;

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
    // #17589: `["a"].includes(s.toLowerCase())` gaining `"b"` is activated by
    // `B`, so the witness compares case-insensitively.
    for argument in [
        "s.toLowerCase()",
        "s.trim().toUpperCase()",
        "opts.key.toLocaleLowerCase()",
    ] {
        let found = ts_added_alternative(
            &format!(r#"return ["a"].includes({argument});"#),
            &format!(r#"return ["a", "b"].includes({argument});"#),
        )
        .ok_or(format!("{argument}: not read"))?;
        assert_eq!(found.needles, Some(vec!["b".to_string()]), "{argument}");
        assert!(found.case_insensitive, "{argument}");
    }
    // Any other argument keeps the plain reading: the activating input must
    // still hold the element, and a `fromIndex` can only skip it.
    for argument in ["s", "s.trim()", "String(s)", "s, 0", "s.length > 0 ? s : s"] {
        let found = ts_added_alternative(
            &format!(r#"return ["a"].includes({argument});"#),
            &format!(r#"return ["a", "b"].includes({argument});"#),
        )
        .ok_or(format!("{argument}: not read"))?;
        assert_eq!(found.needles, Some(vec!["b".to_string()]), "{argument}");
        assert!(!found.case_insensitive, "{argument}");
    }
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
fn appended_replace_counts_earlier_patterns_that_can_write_its_needle() -> Result<(), String> {
    let read = |old: &str, new: &str| -> Result<(Vec<String>, bool), String> {
        let found = ts_added_alternative(old, new).ok_or(format!("{new}: not read"))?;
        Ok((
            found.needles.ok_or(format!("{new}: no needles"))?,
            found.case_insensitive,
        ))
    };
    let strings = |items: &[&str]| {
        items
            .iter()
            .map(|item| item.to_string())
            .collect::<Vec<_>>()
    };
    // #17589: `"&amp;"` writes the `;` the appended call removes, so an input
    // holding `&` activates it too.
    assert_eq!(
        read(
            r#"return s.replace(/&/g, "&amp;");"#,
            r#"return s.replace(/&/g, "&amp;").replace(/;/g, "");"#
        )?,
        (strings(&[";", "&"]), false)
    );
    // A replacement without the needle adds nothing (the #17417 issue shape).
    assert_eq!(
        read(
            r#"return s.replace(/&/g, "&amp;");"#,
            r#"return s.replace(/&/g, "&amp;").replace(/~/g, "&#126;");"#
        )?,
        (strings(&["~"]), false)
    );
    // A removal can join a longer needle: `axb` becomes `ab`.
    assert_eq!(
        read(
            r#"return s.replace(/x/g, "");"#,
            r#"return s.replace(/x/g, "").replace("ab", "-");"#
        )?,
        (strings(&["ab", "x"]), false)
    );
    // `$&` and a function replacement can write anything.
    assert_eq!(
        read(
            r#"return s.replace(/&/g, "$&");"#,
            r#"return s.replace(/&/g, "$&").replace(/~/g, "");"#
        )?,
        (strings(&["~", "&"]), false)
    );
    assert_eq!(
        read(
            r#"return s.replace(/&/g, f);"#,
            r#"return s.replace(/&/g, f).replace(/~/g, "");"#
        )?,
        (strings(&["~", "&"]), false)
    );
    // Case: a folded replacement, a case change, and an `i` pattern.
    assert_eq!(
        read(
            r#"return s.replace(/&/g, "AMP");"#,
            r#"return s.replace(/&/g, "AMP").replace(/a/gi, "");"#
        )?,
        (strings(&["a", "&"]), true)
    );
    assert_eq!(
        read(
            r#"return s.toUpperCase();"#,
            r#"return s.toUpperCase().replace(/A/g, "x");"#
        )?,
        (strings(&["A"]), true)
    );
    // A dotted base and a trim step keep the plain reading.
    assert_eq!(
        read(
            r#"return opts.text.trim().replace(/&/g, "&amp;");"#,
            r#"return opts.text.trim().replace(/&/g, "&amp;").replace(/~/g, "");"#
        )?,
        (strings(&["~"]), false)
    );
    // A base or step the reader cannot follow keeps the ladder verdict.
    for base in ["encode(s)", "`${s}`", "(s + \";\")", "s.normalize(\"NFD\")"] {
        assert_eq!(
            ts_added_alternative(
                &format!(r#"return {base};"#),
                &format!(r#"return {base}.replace(/~/g, "");"#)
            ),
            None,
            "{base}"
        );
    }
    assert_eq!(
        ts_added_alternative(
            r#"return s.replace(/\s+/g, ";");"#,
            r#"return s.replace(/\s+/g, ";").replace(/;/g, "");"#
        ),
        None
    );
    Ok(())
}

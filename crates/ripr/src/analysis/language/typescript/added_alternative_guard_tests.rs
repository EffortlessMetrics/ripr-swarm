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
fn value_searches_read_only_the_input_itself() {
    // #17589: `["a"].includes(s.toLowerCase())` is activated by `A`, which
    // does not hold `a`, and a `fromIndex` argument can skip the element.
    for argument in ["s.toLowerCase()", "s, 1", "String(s)", "\"x\""] {
        assert_eq!(
            ts_added_alternative(
                &format!(r#"return ["b"].includes({argument});"#),
                &format!(r#"return ["b", "a"].includes({argument});"#)
            ),
            None,
            "{argument}"
        );
    }
    for argument in ["s", "opts.name", "this.key"] {
        assert_eq!(
            needles(
                &format!(r#"return ["b"].includes({argument});"#),
                &format!(r#"return ["b", "a"].includes({argument});"#)
            ),
            Some(vec!["a".to_string()]),
            "{argument}"
        );
    }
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
fn appended_replace_needs_a_chain_that_cannot_write_its_needle() {
    // #17589: the earlier replacement writes the `;` the appended call removes.
    assert_eq!(
        ts_added_alternative(
            r#"return s.replace(/&/g, "&amp;");"#,
            r#"return s.replace(/&/g, "&amp;").replace(/;/g, "");"#
        ),
        None
    );
    // Case-insensitive needle against the replacement text.
    assert_eq!(
        ts_added_alternative(
            r#"return s.replace(/&/g, "AMP");"#,
            r#"return s.replace(/&/g, "AMP").replace(/a/gi, "");"#
        ),
        None
    );
    // A removal joins its neighbors: `axb` becomes `ab` without holding it.
    assert_eq!(
        ts_added_alternative(
            r#"return s.replace(/x/g, "");"#,
            r#"return s.replace(/x/g, "").replace("ab", "-");"#
        ),
        None
    );
    // `$&` and `$1` copy input text the reader does not follow.
    assert_eq!(
        ts_added_alternative(
            r#"return s.replace(/&/g, "$&");"#,
            r#"return s.replace(/&/g, "$&").replace(/~/g, "");"#
        ),
        None
    );
    // A base that is not the input itself can write anything.
    for base in ["encode(s)", "s.toLowerCase()", "`${s}`", "(a + b)"] {
        assert_eq!(
            ts_added_alternative(
                &format!(r#"return {base};"#),
                &format!(r#"return {base}.replace(/~/g, "");"#)
            ),
            None,
            "{base}"
        );
    }
    // A dotted base and a trim step keep the read.
    assert_eq!(
        needles(
            r#"return opts.text.trim().replace(/&/g, "&amp;");"#,
            r#"return opts.text.trim().replace(/&/g, "&amp;").replace(/~/g, "");"#
        ),
        Some(vec!["~".to_string()])
    );
}

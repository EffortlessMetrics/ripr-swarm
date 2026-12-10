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
fn index_search_reads_only_an_element_appended_last() {
    // #17589: `["c", "a", "b"].indexOf("b")` is 2, not 1, for an input that
    // does not hold `c`, so an inserted-before element stays on the ladder.
    for method in ["indexOf", "lastIndexOf"] {
        assert_eq!(
            ts_added_alternative(
                &format!(r#"return ["a", "b"].{method}(x);"#),
                &format!(r#"return ["c", "a", "b"].{method}(x);"#)
            ),
            None,
            "{method} leading"
        );
        assert_eq!(
            ts_added_alternative(
                &format!(r#"return ["a", "b"].{method}(x);"#),
                &format!(r#"return ["a", "c", "b"].{method}(x);"#)
            ),
            None,
            "{method} middle"
        );
        assert_eq!(
            needles(
                &format!(r#"return ["a", "b"].{method}(x);"#),
                &format!(r#"return ["a", "b", "c"].{method}(x);"#)
            ),
            Some(vec!["c".to_string()]),
            "{method} appended"
        );
    }
    for method in ["findIndex", "findLastIndex"] {
        assert_eq!(
            ts_added_alternative(
                &format!(r#"return ["a", "b"].{method}((p) => s.startsWith(p));"#),
                &format!(r#"return ["c", "a", "b"].{method}((p) => s.startsWith(p));"#)
            ),
            None,
            "{method} leading"
        );
        assert_eq!(
            needles(
                &format!(r#"return ["a", "b"].{method}((p) => s.startsWith(p));"#),
                &format!(r#"return ["a", "b", "c"].{method}((p) => s.startsWith(p));"#)
            ),
            Some(vec!["c".to_string()]),
            "{method} appended"
        );
    }
}

#[test]
fn only_predicates_an_activating_input_must_hold_are_read() {
    let read = |predicate: &str| {
        needles(
            &format!(r#"return ["./", "../"].some({predicate});"#),
            &format!(r#"return ["./", "../", ".../"].some({predicate});"#),
        )
    };
    let holding = Some(vec![".../".to_string()]);
    for predicate in [
        "(p) => s.startsWith(p)",
        "p => s.endsWith(p)",
        "(p: string) => opts.path.includes(p)",
        "(p) => p === s",
        "(p) => (s === p)",
    ] {
        assert_eq!(read(predicate), holding, "{predicate}");
    }
    // #17589: input `...` activates `.../` here without holding it.
    for predicate in [
        "(p) => p.startsWith(s)",
        "(p) => s.toLowerCase().startsWith(p)",
        "(p) => s.startsWith(p) || other",
        "(p) => p !== s",
        // Loose equality coerces: `s = true` matches an added `"01"`.
        "(p) => p == s",
        "(p) => (s == p)",
        "isPrefix",
        "(p) => { return s.startsWith(p); }",
    ] {
        assert_eq!(read(predicate), None, "{predicate}");
    }
    // A value search reads only a plain argument: `["a"].includes(s.toLowerCase())`
    // is activated by `A`.
    assert_eq!(
        ts_added_alternative(
            r#"return ["b"].includes(s.toLowerCase());"#,
            r#"return ["b", "a"].includes(s.toLowerCase());"#
        ),
        None
    );
    assert_eq!(
        ts_added_alternative(
            r#"return ["b"].includes(s, 1);"#,
            r#"return ["b", "a"].includes(s, 1);"#
        ),
        None
    );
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

//! Tests for the string-literal method-chain gate (#17798): a changed string
//! literal inside a chain of string methods over an owner parameter is
//! discriminated only by an input the two chains transform differently.

use super::owners_tests::{extract_owners, extract_tests};
use super::*;

/// Classifies `line` of `old_source` changed to `new_line`, with the
/// new-side source the diff path passes, against one test file.
fn classify_edit(
    old_source: &str,
    line: usize,
    new_line: &str,
    test_source: &str,
) -> Result<Finding, String> {
    let old_line = old_source
        .lines()
        .nth(line - 1)
        .ok_or_else(|| "the changed line should exist".to_string())?;
    let new_source = old_source.replacen(old_line, new_line, 1);
    let owners = extract_owners(Path::new("src/lib.py"), &new_source);
    let tests = extract_tests(Path::new("tests/test_lib.py"), test_source);
    classify_change_with_source(
        Path::new("src/lib.py"),
        line,
        new_line,
        Some(old_line),
        &owners,
        &tests,
        Some(&new_source),
    )
    .ok_or_else(|| "a literal change should classify".to_string())
}

const CANONICALIZE: &str = "def canonicalize(name):\n    value = name.lower().replace(\"_\", \"-\").replace(\".\", \"-\")\n    return value\n";
const EDITED: &str = "    value = name.lower().replace(\"_\", \"+\").replace(\".\", \"-\")";

fn classify_canonicalize(test_body: &str) -> Result<Finding, String> {
    classify_edit(
        CANONICALIZE,
        2,
        EDITED,
        &format!("import pytest\nfrom src.lib import canonicalize\n\n\n{test_body}"),
    )
}

fn names_a_differing_input(finding: &Finding) -> bool {
    finding
        .activation
        .missing_discriminators
        .iter()
        .any(|fact| fact.value.contains("evaluate differently"))
}

#[test]
fn an_input_both_chains_transform_alike_does_not_expose_the_replacement() -> Result<(), String> {
    let finding =
        classify_canonicalize("def test_it():\n    assert canonicalize(\"Foo\") == \"foo\"\n")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(finding.ripr.infect.state, StageState::Weak);
    assert!(
        finding
            .activation
            .missing_discriminators
            .iter()
            .any(|fact| fact
                .value
                .contains("call `canonicalize` with `name` with a value that")
                && fact
                    .value
                    .ends_with("evaluate differently, such as `\"_\"`")),
        "{:?}",
        finding.activation.missing_discriminators
    );
    Ok(())
}

#[test]
fn one_input_the_chains_transform_differently_keeps_the_change_exposed() -> Result<(), String> {
    let finding = classify_canonicalize(
        "def test_it():\n    assert canonicalize(\"Foo\") == \"foo\"\n    assert canonicalize(\"Foo_Bar\") == \"foo-bar\"\n",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert_eq!(finding.ripr.infect.state, StageState::Yes);
    assert!(!names_a_differing_input(&finding));
    Ok(())
}

#[test]
fn parametrized_rows_are_read_one_by_one() -> Result<(), String> {
    let far = classify_canonicalize(
        "@pytest.mark.parametrize((\"name\", \"expected\"), [(\"Foo\", \"foo\"), (\"A.B\", \"a-b\")])\ndef test_it(name, expected):\n    assert canonicalize(name) == expected\n",
    )?;
    assert_eq!(far.class, ExposureClass::WeaklyExposed);
    let on = classify_canonicalize(
        "@pytest.mark.parametrize((\"name\", \"expected\"), [(\"Foo\", \"foo\"), (\"A_B\", \"a-b\")])\ndef test_it(name, expected):\n    assert canonicalize(name) == expected\n",
    )?;
    assert_eq!(on.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_return_line_and_a_changed_search_string_are_read() -> Result<(), String> {
    let source = "def slug(text):\n    return text.strip().upper().replace(\" \", \"-\")\n";
    let test = |asserts: &str| format!("from src.lib import slug\n\n\ndef test_it():\n{asserts}");
    // The searched string changes from a space to `_`.
    let new_line = "    return text.strip().upper().replace(\"_\", \"-\")";
    let far = classify_edit(
        source,
        2,
        new_line,
        &test("    assert slug(\" ab \") == \"AB\"\n"),
    )?;
    assert_eq!(far.class, ExposureClass::WeaklyExposed);
    assert!(names_a_differing_input(&far));
    // `a b` holds the old searched string, `a_b` the new one.
    for asserts in [
        "    assert slug(\"a b\") == \"A-B\"\n",
        "    assert slug(\"a_b\") == \"A_B\"\n",
    ] {
        let on = classify_edit(source, 2, new_line, &test(asserts))?;
        assert_eq!(on.class, ExposureClass::Exposed, "{asserts}");
    }
    Ok(())
}

/// Every shape the rule cannot evaluate both ways keeps the verdict the
/// other rules give: here `exposed`, as before the rule.
#[test]
fn shapes_the_chain_reader_cannot_decide_keep_the_exposed_verdict() -> Result<(), String> {
    let cases: &[(&str, &str, &str)] = &[
        // A non-ASCII test input: case mapping is not modelled there.
        (
            "def f(s):\n    return s.lower().replace(\"_\", \"-\")\n",
            "    return s.lower().replace(\"_\", \"+\")",
            "    assert f(\"\u{c9}t\u{e9}\") == \"\u{e9}t\u{e9}\"\n",
        ),
        // A non-string test input.
        (
            "def f(s):\n    return s.replace(\"_\", \"-\")\n",
            "    return s.replace(\"_\", \"+\")",
            "    assert f(Text()) == \"ab\"\n",
        ),
        // A keyword argument to `replace`.
        (
            "def f(s):\n    return s.replace(\"_\", \"-\", count=1)\n",
            "    return s.replace(\"_\", \"+\", count=1)",
            "    assert f(\"ab\") == \"ab\"\n",
        ),
        // An empty searched string matches between every character.
        (
            "def f(s):\n    return s.replace(\"\", \"-\")\n",
            "    return s.replace(\"\", \"+\")",
            "    assert f(\"\") == \"-\"\n",
        ),
        // `strip` with an argument is outside the chain.
        (
            "def f(s):\n    return s.strip(\"_\").replace(\"_\", \"-\")\n",
            "    return s.strip(\"_\").replace(\"_\", \"+\")",
            "    assert f(\"ab\") == \"ab\"\n",
        ),
        // A method the chain does not model.
        (
            "def f(s):\n    return s.title().replace(\"_\", \"-\")\n",
            "    return s.title().replace(\"_\", \"+\")",
            "    assert f(\"ab\") == \"Ab\"\n",
        ),
        // The parameter is rebound before the changed line.
        (
            "def f(s):\n    s = s + \"_\"\n    return s.replace(\"_\", \"-\")\n",
            "    return s.replace(\"_\", \"+\")",
            "    assert f(\"ab\") == \"ab-\"\n",
        ),
        // A recursive owner can pass the line a value no test spells.
        (
            "def f(s):\n    return f(s + \"_\") if not s else s.replace(\"_\", \"-\")\n",
            "    return f(s + \"_\") if not s else s.replace(\"_\", \"+\")",
            "    assert f(\"ab\") == \"ab\"\n",
        ),
        // A literal with a non-ASCII replacement.
        (
            "def f(s):\n    return s.replace(\"_\", \"-\")\n",
            "    return s.replace(\"_\", \"\u{2013}\")",
            "    assert f(\"ab\") == \"ab\"\n",
        ),
    ];
    // The tests of these rows pass with the old and the new code, and ripr
    // runs them whole to see that (#22250).
    let unnoticed: &[(&str, &str, &str)] = &[
        // An escape in the test input.
        (
            "def f(s):\n    return s.replace(\"_\", \"-\")\n",
            "    return s.replace(\"_\", \"+\")",
            "    assert f(\"a\\tb\") == \"a\\tb\"\n",
        ),
        // A prefixed test input.
        (
            "def f(s):\n    return s.replace(\"_\", \"-\")\n",
            "    return s.replace(\"_\", \"+\")",
            "    assert f(r\"ab\") == \"ab\"\n",
        ),
        // A third positional argument to `replace`.
        (
            "def f(s):\n    return s.replace(\"_\", \"-\", 1)\n",
            "    return s.replace(\"_\", \"+\", 1)",
            "    assert f(\"ab\") == \"ab\"\n",
        ),
        // The chain is one operand of a larger expression.
        (
            "def f(s):\n    return s.replace(\"_\", \"-\") + s\n",
            "    return s.replace(\"_\", \"+\") + s",
            "    assert f(\"ab\") == \"abab\"\n",
        ),
        // An f-string argument.
        (
            "def f(s):\n    return s.replace(\"_\", \"-\")\n",
            "    return s.replace(\"_\", f\"+\")",
            "    assert f(\"ab\") == \"ab\"\n",
        ),
    ];
    let rows = cases.iter().map(|row| (row, ExposureClass::Exposed)).chain(
        unnoticed
            .iter()
            .map(|row| (row, ExposureClass::WeaklyExposed)),
    );
    for ((source, new_line, asserts), expected) in rows {
        let finding = classify_edit(
            source,
            source
                .lines()
                .position(|line| line.trim_start().starts_with("return"))
                .map(|index| index + 1)
                .ok_or_else(|| format!("{source:?} should hold a return"))?,
            new_line,
            &format!("from src.lib import f\n\n\ndef test_it():\n{asserts}"),
        )?;
        assert_eq!(finding.class, expected, "{source:?} -> {new_line:?}");
        assert!(
            !names_a_differing_input(&finding),
            "{source:?} -> {new_line:?}"
        );
    }
    Ok(())
}

/// The rule shares the numeric rule's path check: a test that reaches the
/// owner through a helper may pass a separating input no row shows.
#[test]
fn a_test_reaching_the_owner_another_way_keeps_the_exposed_verdict() -> Result<(), String> {
    let shapes = [
        "def both(a):\n    return canonicalize(a) + canonicalize(a)\n\n\ndef test_it():\n    assert canonicalize(\"Foo\") == \"foo\"\n    assert both(\"a_b\") == \"a-ba-b\"\n",
        "def test_it():\n    assert canonicalize(\"Foo\") == \"foo\"\n    assert list(map(canonicalize, [\"a_b\"])) == [\"a-b\"]\n",
    ];
    for shape in shapes {
        let finding = classify_canonicalize(shape)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{shape}");
        assert!(!names_a_differing_input(&finding), "{shape}");
    }
    Ok(())
}

/// A line some calls skip still demotes, but names no example input.
#[test]
fn a_line_some_calls_skip_names_no_input() -> Result<(), String> {
    let finding = classify_edit(
        "def f(s):\n    if len(s) == 0:\n        return s\n    return s.replace(\"_\", \"-\")\n",
        4,
        "    return s.replace(\"_\", \"+\")",
        "from src.lib import f\n\n\ndef test_it():\n    assert f(\"ab\") == \"ab\"\n",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding
            .activation
            .missing_discriminators
            .iter()
            .any(|fact| fact.value.ends_with("evaluate differently")),
        "{:?}",
        finding.activation.missing_discriminators
    );
    Ok(())
}

#[test]
fn chains_apply_python_semantics_on_printable_ascii() {
    use super::string_transform::transformed;
    let line = "    return s.strip().lower().replace(\"a\", \"bb\").rstrip().lstrip().upper()";
    assert_eq!(transformed(line, "  xAay  ").as_deref(), Some("XBBBBY"));
    assert_eq!(
        transformed("    v = s.replace(\"aa\", \"a\")", "aaa").as_deref(),
        Some("aa")
    );
    assert_eq!(transformed("    return s.title()", "ab"), None);
}

#[test]
fn a_chain_past_the_evaluation_budget_is_left_unread() {
    use super::string_transform::{transformed, transformed_within};
    let doubling = "    return s.replace(\"a\", \"aa\").replace(\"a\", \"aa\")";
    // "aa" -> "aaaa" -> "aaaaaaaa": 8 bytes fit an 8-byte limit, not a 7-byte one.
    assert_eq!(
        transformed_within(doubling, "aa", 8).as_deref(),
        Some("aaaaaaaa")
    );
    assert_eq!(transformed_within(doubling, "aa", 7), None);
    // An input over the limit is refused before any step runs.
    assert_eq!(transformed_within("    return s.lower()", "abc", 2), None);
    // A shrinking replacement stays within the limit of its input.
    assert_eq!(
        transformed_within("    return s.replace(\"aa\", \"a\")", "aaaa", 4).as_deref(),
        Some("aa")
    );
    // Twenty tenfold replacements would spell 10^20 bytes; the production
    // budget refuses the chain without building them.
    let exploding = format!(
        "    return s{}",
        ".replace(\"a\", \"aaaaaaaaaa\")".repeat(20)
    );
    assert_eq!(transformed(&exploding, "a"), None);
    // More steps than the budget allows are refused even when each is cheap.
    let long = format!("    return s{}", ".lower()".repeat(33));
    assert_eq!(transformed(&long, "A"), None);
    let allowed = format!("    return s{}", ".lower()".repeat(32));
    assert_eq!(transformed(&allowed, "A").as_deref(), Some("a"));
}

#[test]
fn an_over_budget_chain_is_not_decided_by_the_string_rule() -> Result<(), String> {
    let grow = ".replace(\"a\", \"aaaaaaaaaa\")".repeat(20);
    let old_source = format!("def widen(name):\n    return name{grow}.replace(\"_\", \"-\")\n");
    let new_line = format!("    return name{grow}.replace(\"_\", \"+\")");
    let finding = classify_edit(
        &old_source,
        2,
        &new_line,
        "def test_it():\n    assert widen(\"a\") == \"x\"\n",
    )?;
    // The verdict comes from the other rules (the generic returned-value
    // reading); the string rule adds no named input.
    assert!(
        !names_a_differing_input(&finding),
        "{:?}",
        finding.activation.missing_discriminators
    );
    Ok(())
}

/// A searched string that would need an escape inside the quoted example
/// still downgrades, but names no example: `\\n` printed bare would read as
/// a newline, which does not separate the two versions.
#[test]
fn a_searched_string_that_needs_an_escape_names_no_example() -> Result<(), String> {
    for from in ["\\\\n", "`"] {
        let old_source = format!("def f(s):\n    return s.replace(\"{from}\", \"-\")\n");
        let new_line = format!("    return s.replace(\"{from}\", \"+\")");
        let finding = classify_edit(
            &old_source,
            2,
            &new_line,
            "def test_it():\n    assert f(\"ab\") == \"ab\"\n",
        )?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{from}");
        assert!(names_a_differing_input(&finding), "{from}");
        assert!(
            !finding
                .activation
                .missing_discriminators
                .iter()
                .any(|fact| fact.value.contains("such as")),
            "{from}: {:?}",
            finding.activation.missing_discriminators
        );
    }
    Ok(())
}

/// A later step that undoes the edit leaves no input the two versions treat
/// differently, so the rule asks for none and the other rules keep the
/// verdict.
#[test]
fn an_edit_a_later_step_undoes_asks_for_no_input() -> Result<(), String> {
    let finding = classify_edit(
        "def f(s):\n    return s.replace(\"_\", \"-\").replace(\"+\", \"-\")\n",
        2,
        "    return s.replace(\"_\", \"+\").replace(\"+\", \"-\")",
        "def test_it():\n    assert f(\"a_b\") == \"a-b\"\n",
    )?;
    assert!(
        !names_a_differing_input(&finding),
        "{:?}",
        finding.activation.missing_discriminators
    );
    Ok(())
}

/// A helper of the owner's module that calls the owner back can reach the
/// changed line with an input no test row spells (`canonicalize("")` returns
/// `default_name()`, which calls `canonicalize("_")`), so the direct rows do
/// not decide the edit.
#[test]
fn a_module_function_that_calls_the_owner_back_is_not_decided_by_the_string_rule()
-> Result<(), String> {
    let finding = classify_edit(
        "def canonicalize(name):\n    value = name.lower().replace(\"_\", \"-\")\n    if not value:\n        return default_name()\n    return value\n\n\ndef default_name():\n    return canonicalize(\"_\")\n",
        2,
        "    value = name.lower().replace(\"_\", \"+\")",
        "def test_it():\n    assert canonicalize(\"\") == \"+\"\n",
    )?;
    // The verdict comes from the other rules; the string rule adds no
    // request for a differing input.
    assert!(
        !names_a_differing_input(&finding),
        "{:?}",
        finding.activation.missing_discriminators
    );
    Ok(())
}

/// A searched space after `strip` is separated by no string of spaces alone;
/// the witness is the searched string between two letters.
#[test]
fn a_searched_space_after_strip_is_witnessed_between_letters() -> Result<(), String> {
    let finding = classify_edit(
        "def slug(text):\n    return text.strip().replace(\" \", \"-\")\n",
        2,
        "    return text.strip().replace(\" \", \"_\")",
        "def test_it():\n    assert slug(\"ab\") == \"ab\"\n",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding
            .activation
            .missing_discriminators
            .iter()
            .any(|fact| fact
                .value
                .ends_with("evaluate differently, such as `\"a b\"`")),
        "{:?}",
        finding.activation.missing_discriminators
    );
    Ok(())
}

//! Comment markers and separators can be multiline Python string data (#21928).
//! These tests inspect the static report. They do not run the Python code.
#![cfg(feature = "lang-python")]

use ripr::SourceCurrentness;
use ripr::app::{CheckInput, check_workspace_with_config};
use ripr::config::RiprConfig;
use ripr::domain::{Finding, LanguageId};
use std::{error::Error, fs, path::Path};

type TestResult<T = ()> = Result<T, Box<dyn Error>>;

fn check(source: &str, hunks: &str, expected: &str) -> TestResult<Vec<Finding>> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::write(root.join("subject.py"), source)?;
    fs::write(
        root.join("test_subject.py"),
        format!(
            "from subject import load\n\ndef test_load():\n    assert load() == {expected}\n\ndef test_unrelated():\n    assert 3 == 3\n"
        ),
    )?;
    let diff = root.join("edit.diff");
    fs::write(
        &diff,
        format!("--- a/subject.py\n+++ b/subject.py\n{hunks}"),
    )?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let report = check_workspace_with_config(
        CheckInput {
            root: root.to_owned(),
            diff_file: Some(diff),
            include_unchanged_tests: true,
            ..CheckInput::default()
        },
        &config,
    )?;
    assert!(
        report.language_runs.is_empty(),
        "{:?}",
        report.language_runs
    );
    let files = &report.summary.changed_files_by_language;
    assert!(
        matches!(files.as_slice(), [row] if row.language == "python" && row.files == 1),
        "{files:?}"
    );
    Ok(report.findings)
}

/// Change every marked comma in both directions. Each changed row that
/// carries data must survive with its own original indentation and text.
fn check_marked_commas(template: &str, expected: &str, keep: &[usize]) -> TestResult {
    check_rows(
        &template.replace('~', ""),
        &template.replace('~', ","),
        expected,
        keep,
    )
}

fn check_rows(a: &str, b: &str, expected: &str, keep: &[usize]) -> TestResult {
    check_change(a, b, expected, keep, SourceCurrentness::CandidateCurrent)?;
    check_change(b, a, expected, keep, SourceCurrentness::CandidateCurrent)
}

fn check_change(
    old: &str,
    source: &str,
    expected: &str,
    keep: &[usize],
    side: SourceCurrentness,
) -> TestResult {
    use std::fmt::Write;
    assert_eq!(old.lines().count(), source.lines().count());
    let evidence = if side == SourceCurrentness::BaseDeleted {
        old
    } else {
        source
    };
    let mut hunks = String::new();
    for (i, (before, after)) in old.lines().zip(source.lines()).enumerate() {
        if before != after {
            let line = i + 1;
            writeln!(hunks, "@@ -{line} +{line} @@\n-{before}\n+{after}")?;
        }
    }
    let findings = check(source, &hunks, expected)?;
    let mut rows = Vec::new();
    for finding in &findings {
        let line = finding.probe.location.line;
        assert_eq!(finding.source_currentness, side);
        if side == SourceCurrentness::BaseDeleted {
            assert_eq!(finding.base_line, Some(line));
        }
        assert_eq!(
            Some(finding.probe.expression.as_str()),
            evidence.lines().nth(line - 1)
        );
        let [test] = finding.related_tests.as_slice() else {
            return Err(format!("unexpected related tests: {:?}", finding.related_tests).into());
        };
        assert_eq!(test.name, "test_load");
        assert_eq!(test.file, Path::new("test_subject.py"));
        assert_eq!(test.line, 3);
        assert_eq!(finding.probe.location.file, Path::new("subject.py"));
        rows.push(line);
    }
    rows.sort_unstable();
    assert_eq!(rows, keep, "{source}: {findings:?}");
    Ok(())
}

#[test]
fn restoring_one_comma_does_not_hide_an_adjacent_data_row() -> TestResult {
    for (interior, keep) in [
        ("            1\n        ]~\n    }~", [7, 8]),
        ("            1~\n        ]~\n    }", [6, 7]),
    ] {
        let source = format!(
            "import json\ndef load():\n    return json.loads(\"\"\"\n    {{\n        \"a\": [\n{interior}\n    \"\"\")\n"
        );
        check_marked_commas(&source, "{'a': [1]}", &keep)?;
    }
    Ok(())
}

#[test]
fn each_f_string_comma_is_checked_independently() -> TestResult {
    let fields = "def load():\n    return f\"\"\"val: {\n    [\n        1~\n    ]\n    } len: {\n    len(\n        \"x\"~\n    )\n    }\"\"\"\n";
    check_marked_commas(fields, "'val: [1] len: 1'", &[])?;
    check_marked_commas(
        &fields.replace("} len:", "=} len:"),
        r"'val: \n    [\n        1\n    ]\n    =[1] len: 1'",
        &[4],
    )?;
    let nested = "def load():\n    return f\"\"\"len: {\n      len(\n        [\n          1~\n        ]~\n      )\n    }\"\"\"\n";
    check_marked_commas(nested, "'len: 1'", &[])?;
    check_marked_commas(
        &nested.replace('}', "=:d}"),
        r"'len: \n      len(\n        [\n          1\n        ]\n      )\n    =1'",
        &[5, 6],
    )?;
    Ok(())
}

#[test]
fn a_json_word_in_a_default_is_data() -> TestResult {
    for (word, value) in [("null", "[None]"), ("true", "[True]"), ("false", "[False]")] {
        let template = format!(
            "import json\n\ndef load(value=\"\"\"\n    [\n        {word}~\n    ]\n    \"\"\"):\n    return json.loads(value)\n"
        );
        check_marked_commas(&template, value, &[5])?;
    }
    check_marked_commas("def load(\n    value=1~\n):\n    return value\n", "1", &[])
}

#[test]
fn a_module_literal_can_look_like_an_annotated_binding() -> TestResult {
    for text in ["color: blue #abc", "color: str = \"red\" #abc"] {
        let template = format!(
            "data = \"\"\"\n    [\n        {text}~\n    ]\n    \"\"\"\n\ndef load():\n    return data\n"
        );
        let value = format!(r"'\n    [\n        {text}\n    ]\n    '");
        check_marked_commas(&template, &value, &[3])?;
    }
    Ok(())
}

#[test]
fn a_quoted_data_row_survives_a_docstring_to_return_change() -> TestResult {
    for row in ["\"apple\"", "#color", "@tag", "@enabled(True)"] {
        let doc = format!(
            "def load():\n    \"\"\"\n    [\n        {row}~\n    ]\n    \"\"\"\n    return None\n"
        );
        check_marked_commas(&doc, "None", &[])?;
        let returned = doc
            .replace("    \"\"\"\n    [", "    return \"\"\"\n    [")
            .replace('~', "");
        let doc = doc.replace('~', ",");
        check_change(
            &doc,
            &returned,
            "None",
            &[2, 4],
            SourceCurrentness::CandidateCurrent,
        )?;
        check_change(
            &returned,
            &doc,
            "None",
            &[2, 4],
            SourceCurrentness::BaseDeleted,
        )?;
    }
    Ok(())
}

#[test]
fn a_real_comment_does_not_inherit_a_string_data_edit() -> TestResult {
    let doc = "def load():\n    \"\"\"\n    # keep\n    #color\n    # kept again\n    \"\"\"\n    return 1\n";
    let comments = "def load():\n    # start\n    # keep\n    #color,\n    # kept again\n    # end\n    return 1\n";
    check_rows(doc, comments, "1", &[])?;
    let returned = doc.replacen("    \"\"\"", "    return \"\"\"", 1);
    check_change(
        &returned,
        comments,
        r"'\n    # keep\n    #color\n    # kept again\n    '",
        &[2, 4, 6],
        SourceCurrentness::BaseDeleted,
    )?;
    check_change(
        comments,
        &returned,
        "1",
        &[2, 4, 6],
        SourceCurrentness::CandidateCurrent,
    )
}

#[test]
fn a_separator_in_a_header_field_stays_quiet_unless_printed() -> TestResult {
    let default = "def load(a=f\"\"\"{len(\n        \"x\"~\n    )}\"\"\"):\n    return a\n";
    check_marked_commas(default, "'1'", &[])?;
    check_marked_commas(
        &default.replace(")}", ")=}"),
        r#"'len(\n        "x"\n    )=1'"#,
        &[2],
    )?;
    check_marked_commas(
        "def load():\n    if f\"\"\"{len(\n        \"x\"~\n    )}\"\"\":\n        return 1\n    return 0\n",
        "1",
        &[],
    )
}

#[test]
fn type_only_data_does_not_make_a_real_comment_or_bare_string_run() -> TestResult {
    let start =
        "from typing import TYPE_CHECKING\n\ndef load():\n    if TYPE_CHECKING:\n        pass\n";
    for row in ["        #color", "    'red'"] {
        let ordinary = format!("{start}    # start\n    # keep\n{row}\n    # end\n    return 1\n");
        let typed = format!(
            "{start}        text = \"\"\"\n    # keep\n{row},\n        \"\"\"\n    return 1\n"
        );
        check_rows(&ordinary, &typed, "1", &[])?;
    }
    Ok(())
}

#[test]
fn a_separator_in_a_call_stays_quiet_when_the_wrapper_changes() -> TestResult {
    check_rows(
        "def load():\n    return str(\n    len(\n        \"x\"\n    )\n    )\n",
        "def load():\n    return f\"\"\"{\n    len(\n        \"x\",\n    )\n    }\"\"\"\n",
        "'1'",
        &[2, 6],
    )
}

#[test]
fn a_comment_shaped_data_row_keeps_its_comma() -> TestResult {
    let data = "def load():\n    return \"\"\"\n    [\n        #color~\n    ]\n    \"\"\"\n";
    let value = r"'\n    [\n        #color\n    ]\n    '";
    for prefix in ["", "r", "f", "RF"] {
        let template = data.replace("return ", &format!("return {prefix}"));
        for text in ["#color", "#color[", "#color(", "#color,", "#color "] {
            let literal = template.replace("#color", text);
            check_marked_commas(&literal, &value.replace("#color", text), &[4])?;
        }
    }
    let inline = data
        .replace("return ", "if True: return f")
        .replace("#color~", "#color[~  ");
    check_marked_commas(&inline, &value.replace("#color", "#color[  "), &[4])?;
    // Discarded formatted output differs from a field that calls a method.
    let passive =
        "def load():\n    x = 1\n    ((f\"\"\"{{x}}\n    #color[~\n    \"\"\"))\n    return x\n";
    check_marked_commas(passive, "1", &[])?;
    let active = "def load():\n    seen = []\n    f\"\"\"{seen.append('''x\n    #color[~\n    ''')}\"\"\"\n    return seen[0]\n";
    check_marked_commas(active, r"'x\n    #color[\n    '", &[4])?;
    let docstring = data.replace("return ", "") + "    return 1\n";
    check_marked_commas(&docstring.replace("#color", "#color["), "1", &[])?;
    let comment = "def load():\n    return 1  #color,~\n";
    check_marked_commas(comment, "1", &[])?;
    check_marked_commas(&docstring, "1", &[])
}

#[test]
fn a_comment_shaped_string_row_keeps_its_changed_spelling() -> TestResult {
    let text = "def load():\n    return \"\"\"\n    [\n        #color\n    ]\n    \"\"\"\n";
    let expected = r"'\n    [\n        #color\n    ]\n    '";
    for prefix in ["", "r", "f", "Fr"] {
        let source = text.replace("return ", &format!("return {prefix}"));
        for replacement in ["#shade", "#shade,", "#color:", "#cólor", "  #color"] {
            check_rows(
                &source,
                &source.replace("#color", replacement),
                expected,
                &[4],
            )?;
        }
    }
    let escaped = text.replace("#color", r"#\x63olor");
    check_rows(text, &escaped, expected, &[])?;
    check_rows(
        &text.replace("return ", "return r"),
        &escaped.replace("return ", "return r"),
        expected,
        &[4],
    )?;
    let mixed = text.replace("#color", "#color\n        old");
    check_rows(
        &mixed,
        &mixed.replace("#color\n        old", "#shade\n        new"),
        r"'\n    [\n        #color\n        old\n    ]\n    '",
        &[4, 5],
    )
}

#[test]
fn a_private_rename_can_change_the_returned_spelling() -> TestResult {
    // The test checks the spelling without itself mentioning the private name.
    let source =
        "_units = 1\n\n\ndef load():\n    return \"\"\"\n        #_units\n    \"\"\", _units\n";
    check_rows(
        source,
        &source.replace("_units", "_count"),
        r#"("\n        #_u" + "nits\n    ", 1)"#,
        &[1, 6, 7],
    )?;
    let only = "_units = 1\n\n\ndef load():\n    return _units\n";
    check_rows(only, &only.replace("_units", "_count"), "1", &[])
}

#[test]
fn only_the_data_before_the_closing_quotes_is_a_hash_edit() -> TestResult {
    for prefix in ["", "r", "f"] {
        let text = format!(
            "def load():\n    return [{prefix}\"\"\"data\n    #color\"\"\"  # red\n    ]\n"
        );
        let expected = r"['data\n    #color']";
        let comment = text.replace("# red", "# blue,");
        check_rows(&text, &comment, expected, &[])?;
        check_rows(&text, &comment.replace("#color", "#shade"), expected, &[3])?;
        let comma = text.replace("\"\"\"  # red", "\"\"\",  # red");
        check_rows(&text, &comma, expected, &[])?;
        check_rows(&text, &comma.replace("#color", "#shade"), expected, &[3])?;
    }
    for body in [
        "    #color",
        "    \"\"\"\n    #color\n    \"\"\"",
        "    x = 1\n    ((\"\"\"\n    #color\n    \"\"\"))",
        "    if TYPE_CHECKING:\n        x = \"\"\"\n        #color\n        \"\"\"",
    ] {
        let text =
            format!("from typing import TYPE_CHECKING\n\ndef load():\n{body}\n    return 7\n");
        check_rows(&text, &text.replace("#color", "#shade,"), "7", &[])?;
    }
    Ok(())
}

#[test]
fn changing_a_formatted_row_must_change_its_printed_text() -> TestResult {
    let data = "def load():\n    return f\"\"\"\n    #color{1+2}\n    \"\"\"\n";
    check_rows(
        data,
        &data.replace("1+2", "1 + 2"),
        r"'\n    #color3\n    '",
        &[],
    )?;
    let debug = data.replace("1+2", "1+2=");
    check_rows(
        &debug,
        &debug.replace("1+2", "1 + 2"),
        r"'\n    #color1+2=3\n    '",
        &[3],
    )?;
    let field =
        "def load():\n    return f\"\"\"{[\n    #color\n    1\n    ]}\n    #red\n    \"\"\"\n";
    check_rows(
        field,
        &field.replace("#color", "#shade").replace("#red", "#blue"),
        r"'[1]\n    #red\n    '",
        &[6],
    )?;
    let nested = "def load():\n    return f\"\"\"{str('''x\n    #color\n    ''')}\"\"\"\n";
    check_rows(
        nested,
        &nested.replace("#color", "#shade"),
        r"'x\n    #color\n    '",
        &[3],
    )?;

    // The spelling check must not spend the comparison allowance needed
    // for independent trailing separators later in the same token.
    let fields = "{str(\n1\n)}".repeat(92);
    let data = format!(
        "def load():\n    if True: return f\"\"\"\n#color\n{fields}{}\"\"\"\n",
        "x".repeat(4672)
    );
    let edit = |s: &str| s.replace("#color", "#shade").replace("\n1\n", "\n1,\n");
    check_rows(
        &data,
        &edit(&data),
        r"'\n#color\n' + '1' * 92 + 'x' * 4672",
        &[3],
    )?;
    let comment = data.replace("\"\"\"\n#color", "\"\"\"{[\n#color\n1]}");
    check_rows(
        &comment,
        &edit(&comment),
        r"'[1]\n' + '1' * 92 + 'x' * 4672",
        &[],
    )
}

// Moving spaces does not change the field values. Comparing both spellings
// used to charge the entire unchanged tail twice per row until the limit.
fn field_rows(field: &str) -> String {
    (0..8).map(|i| format!("#row{i}{{{field}}}\n")).collect()
}

fn padded_template(padding: usize, field: &str, tail: &str) -> String {
    let rows = field_rows(field);
    format!(
        "def load():\n    return f\"\"\"{{0}}\n{rows}{tail}\n{}\"\"\"\n",
        "x".repeat(padding)
    )
}

#[test]
fn equivalent_fields_cannot_hide_a_later_printed_row() -> TestResult {
    for padding in [62_000, 92_000] {
        let old = padded_template(padding, "1+2", "#color");
        let spaced = padded_template(padding, "1 + 2", "#color");
        let expected = format!(
            r"'0\n' + ''.join('#row' + str(i) + '3\n' for i in range(8)) + '#color\n' + 'x' * {padding}"
        );
        check_rows(&old, &spaced, &expected, &[])?;
        check_rows(&old, &spaced.replace("#color", "#shade"), &expected, &[11])?;
    }
    Ok(())
}

#[test]
fn a_cheaper_comparison_cannot_displace_a_later_change() -> TestResult {
    // With full token charges, only one side of the last field fits.
    // A shorter tail or a free check for #first can make the other side
    // fit too, using up the space needed by a different token.
    for (prefix, prefix_value, padding, keep) in [
        (String::new(), "", 10_000, &[14][..]),
        (
            format!("f\"\"\"{{0}}\n{}\n#first\n\"\"\" + ", "a".repeat(30_000)),
            r"'0\n' + 'a' * 30000 + '\n#first\n' + ",
            0,
            &[4, 17][..],
        ),
    ] {
        let rows = field_rows("1+2");
        let old = format!(
            "def load():\n    return ({prefix}f\"\"\"{{0}}\n{}\n{rows}{}\"\"\" + f\"\"\"{{0}}\n{}\n#color\n{{3}}\"\"\")\n",
            "x".repeat(65_400),
            "z".repeat(padding),
            "y".repeat(2_000),
        );
        let new = old
            .replace("1+2", "1 + 2")
            .replace("#first", "#other")
            .replace("#color", "#shade");
        let expected = format!(
            r"{prefix_value}'0\n' + 'x' * 65400 + '\n' + ''.join('#row' + str(i) + '3\n' for i in range(8)) + 'z' * {padding} + '0\n' + 'y' * 2000 + '\n#color\n3'"
        );
        check_rows(&old, &new, &expected, keep)?;
    }
    Ok(())
}

#[test]
fn a_large_plain_tail_keeps_field_comments_and_printed_rows_apart() -> TestResult {
    let old = padded_template(92_000, "1+2", "#color\n{[\n    #red\n1]}");
    let new = padded_template(92_000, "1 + 2", "#shade\n{[\n    #blue\n1]}");
    let expected = r"'0\n' + ''.join('#row' + str(i) + '3\n' for i in range(8)) + '#color\n[1]\n' + 'x' * 92000";
    check_rows(&old, &new, expected, &[11])?;
    check_rows(&old, &new.replace("#shade", "#color"), expected, &[])
}

#[test]
fn a_large_printed_tail_stops_at_the_closing_quotes() -> TestResult {
    let old =
        padded_template(92_000, "1+2", "#kept").replace("\"\"\"\n", "\n#color\"\"\" # first\n");
    let comment = old.replace("1+2", "1 + 2").replace("# first", "# second,");
    let expected = r"'0\n' + ''.join('#row' + str(i) + '3\n' for i in range(8)) + '#kept\n' + 'x' * 92000 + '\n#color'";
    check_rows(&old, &comment, expected, &[])?;
    check_rows(&old, &comment.replace("#color", "#shade"), expected, &[13])
}

#[test]
fn printed_text_after_the_last_field_needs_no_remaining_allowance() -> TestResult {
    // Padding before the fields must stay in every comparison. Even with
    // no large suffix to omit, the last row is unambiguously printed.
    let old = padded_template(0, "1+2", "#color")
        .replace("{0}\n", &format!("{{0}}\n{}\n", "x".repeat(92_000)));
    let spaced = old.replace("1+2", "1 + 2");
    let expected = r"'0\n' + 'x' * 92000 + '\n' + ''.join('#row' + str(i) + '3\n' for i in range(8)) + '#color\n'";
    check_rows(&old, &spaced, expected, &[])?;
    check_rows(&old, &spaced.replace("#color", "#shade"), expected, &[12])
}

#[test]
fn a_comment_shaped_data_line_can_be_added_or_removed() -> TestResult {
    let empty = "def load():\n    return \"\"\"\n    [\n    ]\n    \"\"\"\n";
    let text = empty.replace("    ]", "        #color\n    ]");
    for (source, hunk, expected, side) in [
        (
            text.as_str(),
            "@@ -3 +3,2 @@\n     [\n+        #color\n",
            r"'\n    [\n    ]\n    '",
            SourceCurrentness::CandidateCurrent,
        ),
        (
            empty,
            "@@ -3,2 +3 @@\n     [\n-        #color\n",
            r"'\n    [\n        #color\n    ]\n    '",
            SourceCurrentness::BaseDeleted,
        ),
    ] {
        let findings = check(source, hunk, expected)?;
        let [finding] = findings.as_slice() else {
            return Err(format!("expected one changed data row: {findings:?}").into());
        };
        assert_eq!(finding.source_currentness, side);
        assert_eq!(finding.probe.expression, "        #color");
        assert_eq!(finding.probe.location.line, 4);
        if side == SourceCurrentness::BaseDeleted {
            assert_eq!(finding.base_line, Some(4));
        }
        let [test] = finding.related_tests.as_slice() else {
            return Err(format!("unexpected related tests: {:?}", finding.related_tests).into());
        };
        assert_eq!(test.name, "test_load");
    }
    Ok(())
}

fn check_field_comment_records(findings: &[Finding], old: &str) -> TestResult {
    let mut rows = Vec::new();
    for finding in findings {
        if finding.source_currentness == SourceCurrentness::BaseDeleted {
            assert_eq!(finding.base_line, Some(4));
            assert_eq!(finding.probe.location.line, 3);
            assert_eq!(finding.probe.expression, format!("    {old}"));
            rows.push((4, true));
        } else {
            assert_eq!(
                finding.source_currentness,
                SourceCurrentness::CandidateCurrent
            );
            rows.push((finding.probe.location.line, false));
        }
        let [test] = finding.related_tests.as_slice() else {
            return Err(format!("unexpected related tests: {:?}", finding.related_tests).into());
        };
        assert_eq!(test.name, "test_load");
    }
    rows.sort_unstable();
    assert_eq!(rows, [(3, false), (4, true), (5, false)]);
    Ok(())
}

fn check_hash_to_field(old: &str, comment: &str, value: &str) -> TestResult {
    let before =
        format!("def load():\n    return f\"\"\"\n    old\n    {old}\n    kept\n    \"\"\"\n");
    let after =
        format!("def load():\n    return f\"\"\"\n    {{[\n    {comment}\n    1]}}\n    \"\"\"\n");
    let hunks = format!(
        "@@ -3,3 +3,3 @@\n-    old\n-    {old}\n-    kept\n+    {{[\n+    {comment}\n+    1]}}\n"
    );
    let expected = format!(r"'\n    old\n    {value}\n    kept\n    '");
    check_field_comment_records(&check(&after, &hunks, &expected)?, old)?;
    check_change(
        &after,
        &before,
        r"'\n    [1]\n    '",
        &[3, 4, 5],
        SourceCurrentness::CandidateCurrent,
    )
}

#[test]
fn a_field_comment_cannot_carry_deleted_text_in_a_kept_string() -> TestResult {
    for (old, comment) in [
        ("#color", "#shade"),
        ("#color", "#color,"),
        ("#color,", "#color"),
        ("#color,", "#color,,"),
        ("#color ", "#color ,"),
    ] {
        check_hash_to_field(old, comment, old)?;
    }
    Ok(())
}

#[test]
fn equivalent_spellings_can_switch_between_data_and_a_field_comment() -> TestResult {
    for (old, comment, value) in [
        ("#value{1+2}", "#value{1 + 2}", "#value3"),
        (r"#\x63olor", "#color", "#color"),
        (r"#\u0063olor", "#color", "#color"),
    ] {
        let data = format!("def load():\n    return f\"\"\"\n    {old}\n    \"\"\"\n");
        let field = format!("def load():\n    return f\"\"\"{{[\n    {old}\n    1]}}\"\"\"\n");
        check_rows(
            &data,
            &data.replace(old, comment),
            &format!(r"'\n    {value}\n    '"),
            &[],
        )?;
        // The parser cannot handle a backslash in a field comment.
        if !old.contains('\\') {
            check_rows(&field, &field.replace(old, comment), "'[1]'", &[])?;
        }
        check_hash_to_field(old, comment, value)?;
    }

    // Here even the spelling before the closing delimiter is identical.
    let before = "def load():\n    return (f\"\"\"\n    old\n    #color\"\"\"\n    )\n";
    let after = "def load():\n    return (f\"\"\"\n    {[\n    #color\n    1]}\"\"\")\n";
    let hunk = "@@ -3,3 +3,3 @@\n-    old\n-    #color\"\"\"\n-    )\n+    {[\n+    #color\n+    1]}\"\"\")\n";
    check_field_comment_records(
        &check(after, hunk, r"'\n    old\n    #color'")?,
        "#color\"\"\"",
    )?;
    check_change(
        after,
        before,
        r"'\n    [1]'",
        &[3, 4],
        SourceCurrentness::CandidateCurrent,
    )
}

#[test]
fn the_last_comparison_must_distinguish_a_field_comment_from_deleted_data() -> TestResult {
    use std::fmt::Write;
    // The 92 harmless commas leave room for one comparison of the
    // current token. Comparing the same field twice would lose its role.
    let source = format!(
        "def load():\n    if True: return f\"\"\"\n    {{[\n    #shade\n    1]}}\n{}{}\"\"\"\n",
        "{str(\n1,\n)}".repeat(92),
        "x".repeat(4640)
    );
    let mut hunks = String::from(
        "@@ -3,3 +3,3 @@\n-    old\n-    #color\n-    kept\n+    {[\n+    #shade\n+    1]}\n",
    );
    for i in 0..92 {
        let line = 7 + 2 * i;
        writeln!(hunks, "@@ -{line} +{line} @@\n-1\n+1,")?;
    }
    let expected = r"'\n    old\n    #color\n    kept\n' + '1' * 92 + 'x' * 4640";
    check_field_comment_records(&check(&source, &hunks, expected)?, "#color")
}

#[test]
fn a_closing_bracket_in_json_keeps_its_row_next_to_a_changed_value() -> TestResult {
    let source = "import json\ndef load():\n    return json.loads(\"\"\"\n    {\n        \"a\": [\n            1\n        ]~\n    }\n    \"\"\")\n";
    check_marked_commas(source, "{'a': [1]}", &[7])?;
    check_rows(
        &source.replace('~', ""),
        &source.replace('1', "2").replace('~', ","),
        "{'a': [1]}",
        &[6, 7],
    )
}

#[test]
fn a_separator_after_closing_quotes_must_not_change_the_expression() -> TestResult {
    let data =
        "def load():\n    return [\n        \"\"\"\n        [\n        end # data\"\"\"~\n    ]\n";
    check_marked_commas(data, r"['\n        [\n        end # data']", &[])?;
    let group = data
        .replace("return [", "return (")
        .replace("    ]", "    )");
    check_marked_commas(&group, r"'\n        [\n        end # data'", &[5])?;
    let joined = data.replace("    ]", "        \"tail\"\n    ]");
    check_marked_commas(&joined, r"['\n        [\n        end # datatail']", &[5])?;
    check_marked_commas(
        "def load():\n    return {\"a\\nb\": 1, (\"a\\nb\",): 2}[\n        \"\"\"a\nb\"\"\"~\n    ]\n",
        "1",
        &[4],
    )
}

#[test]
fn an_inline_suite_compares_only_its_own_statement() -> TestResult {
    let item = "\"\"\"data\n    #color\"\"\"~\n    ";
    let value = r"'data\n    #color'";
    for (start, end) in [
        ("if True: return ", ""),
        ("result = ", "; return result"),
        ("unused = 0; return ", ""),
        ("if True: result = ", "; return result"),
    ] {
        let prefix = format!("def load():\n    {start}");
        let list = format!("{prefix}[{item}]{end}\n");
        check_marked_commas(&list, &format!("[{value}]"), &[])?;
        let group = format!("{prefix}({item}){end}\n");
        check_marked_commas(&group, value, &[3])?;
        let split = format!("{prefix}[{item}\"tail\"]{end}\n");
        check_marked_commas(&split, r"['data\n    #colortail']", &[3])?;
    }
    let header = format!("def load():\n    if [{item}]: return 1\n    return 0\n");
    check_marked_commas(&header, "1", &[])?;
    let pair = format!("def load():\n    xs = [{item}]; y = ({item})\n    return xs, y\n");
    check_marked_commas(&pair, &format!("([{value}], {value})"), &[5])
}

#[test]
fn a_comparison_limit_cannot_turn_string_data_into_a_comment() -> TestResult {
    // Each call's comma is harmless. Their independent checks leave
    // too little of the 1 MiB allowance for one more token comparison.
    let fields = format!(
        "def load():\n    if True: return f\"\"\"{}\n#color[~\n{}\"\"\"\n",
        "{str(\n1~\n)}".repeat(92),
        "x".repeat(4683)
    );
    check_marked_commas(&fields, r"'1' * 92 + '\n#color[\n' + 'x' * 4683", &[187])?;
    let distant = format!(
        "def load():\n    if True: return f\"\"\"{{1}}\n{}#color[~\n\"\"\"\n",
        "x\n".repeat(200)
    );
    check_marked_commas(&distant, r"'1\n' + 'x\n' * 200 + '#color[\n'", &[203])
}

#[test]
fn dependent_headers_keep_their_original_string_bytes() -> TestResult {
    let item = "\"\"\"data\n    #color\"\"\"~\n    ";
    let value = r"'data\n    #color'";
    for (start, end) in [
        ("if False: return 0\n    elif ", ": return 1\n    return 0"),
        ("match 0:\n        case _ if ", ": return 1\n    return 0"),
        (
            "try: raise ValueError()\n    except (ValueError if ",
            " else TypeError): return 1\n    except ValueError: return 0",
        ),
    ] {
        let prefix = format!("def load():\n    {start}");
        let list = format!("{prefix}[{item}] == [{value}]{end}\n");
        check_marked_commas(&list, "1", &[])?;
        let group = format!("{prefix}({item}) == {value}{end}\n");
        check_marked_commas(&group, "1", &[4])?;
    }
    let subject = format!("def load():\n    match [{item}]:\n        case x: return x\n");
    check_marked_commas(&subject, &format!("[{value}]"), &[])?;
    let group = format!("def load():\n    match ({item}):\n        case x: return x\n");
    check_marked_commas(&group, value, &[3])
}

#[test]
fn a_hash_before_closing_quotes_does_not_start_a_comment() -> TestResult {
    for prefix in ["", "r", "f", "Fr"] {
        let token = format!("{prefix}\"\"\"\n        #cyan\"\"\"");
        let group = format!("def load():\n    return (\n        {token}~\n    )\n");
        let value = r"'\n        #cyan'";
        check_marked_commas(&group, value, &[4])?;
        let list = group
            .replace("return (", "return [")
            .replace("    )", "    ]");
        check_marked_commas(&list, r"['\n        #cyan']", &[])?;
        let suffix = group.replace('~', " + \"#\"~");
        check_marked_commas(&suffix, r"'\n        #cyan#'", &[4])?;
        // A second # after the token can start a real comment. Even if
        // the statement is not standalone, that comma is still quiet.
        let comment = format!(
            "def load():\n    if False:\n        return 0\n    elif {token}: # tail~\n        return 1\n"
        );
        check_marked_commas(&comment, "1", &[])?;
    }
    Ok(())
}

#[test]
fn a_real_comment_cannot_carry_a_rewritten_string_assignment() -> TestResult {
    let source = "def load():\n    x = 1\n    #shade,\n    return '''\n    return x\n    '''\n";
    let hunks = "@@ -1,5 +1,6 @@\n def load():\n-    x = \"\"\"\n-    #shade\n-    \"\"\"\n+    x = 1\n+    #shade,\n+    return '''\n     return x\n+    '''\n";
    let findings = check(source, hunks, r"'\n    #shade\n    '")?;
    // The assignment on 2 carries the rewrite. Its old continuation
    // is not a separate deleted statement (RIPR-SPEC-0156).
    let mut rows = Vec::new();
    for finding in &findings {
        assert_eq!(
            finding.source_currentness,
            SourceCurrentness::CandidateCurrent
        );
        rows.push(finding.probe.location.line);
    }
    rows.sort_unstable();
    assert_eq!(rows, [2, 4, 6]);
    Ok(())
}

#[test]
fn a_hash_in_an_unused_string_keeps_its_original_reading() -> TestResult {
    let bare =
        "def load():\n    value = 1\n    \"\"\"\n        #cyan~\n    \"\"\"\n    return value\n";
    check_marked_commas(bare, "1", &[])?;
    let grouped = bare
        .replace("    \"\"\"\n        #", "    ((\"\"\"\n        #")
        .replace("\n    \"\"\"\n", "\n    \"\"\"))\n");
    check_marked_commas(&grouped, "1", &[])?;
    let returned = grouped.replace("    ((", "    return ((");
    check_marked_commas(&returned, r"'\n        #cyan\n    '", &[4])?;
    for unused in [
        bare.replacen("\n        #cyan", "escaped \\\"\"\" text\n        #cyan", 1),
        bare.replace("\n    return value", " \"tail\"\n    return value"),
        bare.replace("value = 1\n    ", "value = 1; "),
        bare.replace("    \"\"\"\n        #", "    if True: \"\"\"\n        #"),
    ] {
        check_marked_commas(&unused, "1", &[])?;
    }
    // A bare string on the same physical line cannot hide a return.
    let shared = "def load():\n    value = 1\n    \"\"\"\n        #cyan\"\"\"; return value~\n";
    check_marked_commas(shared, "1", &[4])?;
    let joined = bare.replace(
        "    \"\"\"\n        #",
        "    return \\\n        \"\"\"\n        #",
    );
    check_marked_commas(&joined, r"'\n        #cyan\n    '", &[5])
}

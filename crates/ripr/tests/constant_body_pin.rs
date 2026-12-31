//! #21004: an owner whose whole new body is one constant returns it for every
//! input. A test that expects that constant at an input where the old body
//! returned it too passes on both versions, so it must stay below `exposed`.
//! A test that expects anything else, and one where the old body is read and
//! differs, keep their credit.
use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

/// One owner: its signature, the old and the new body line, and the test.
struct Case {
    name: &'static str,
    signature: &'static str,
    old: &'static str,
    new: &'static str,
    statements: &'static str,
}

const fn case(
    name: &'static str,
    signature: &'static str,
    old: &'static str,
    new: &'static str,
    statements: &'static str,
) -> Case {
    Case {
        name,
        signature,
        old,
        new,
        statements,
    }
}

/// Whether any finding on the new body line reads `exposed`. The crate holds
/// the one owner and the one test.
fn reads_exposed(case: &Case) -> Result<bool, String> {
    let name = case.name;
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("constant_body_pin")
        .join(name);
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"constant_body_subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
    )
    .map_err(|e| e.to_string())?;
    let source = format!(
        "pub {} {{\n    {}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{\n        {}\n    }}\n}}\n",
        case.signature, case.new, case.statements
    );
    std::fs::write(root.join("src/lib.rs"), source).map_err(|e| e.to_string())?;
    let old: Vec<String> = case
        .old
        .lines()
        .map(|line| format!("-    {line}\n"))
        .collect();
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,{} +2,1 @@\n{}+    {}\n",
        old.len(),
        old.concat(),
        case.new
    );
    std::fs::write(root.join("diff.patch"), diff).map_err(|e| e.to_string())?;
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    if report.findings.is_empty() {
        return Err(format!("{name}: no finding on the changed body"));
    }
    Ok(report
        .findings
        .iter()
        .any(|finding| finding.class.as_str() == "exposed"))
}

const LEN: &str = "fn len(s: &[u32]) -> usize";
const PARSE: &str = "fn p(s: &str) -> Option<u32>";
const COUNT: &str = "fn n(s: &str) -> usize";
const TEXT: &str = "fn up(s: &str) -> String";
const LOOP: &str = "let mut out = String::new();\nfor c in s.chars() {\n    out.push(c);\n}\nout";
const GUARDED: &str = "if x == 4 {\n    return 0;\n}\nx + 1";

#[test]
fn a_pin_on_the_constant_itself_is_not_credited() -> Result<(), String> {
    // Each of these tests passes on both versions.
    let cases = [
        case(
            "none",
            PARSE,
            "s.parse().ok()",
            "None",
            "assert_eq!(p(\"x\"), None);",
        ),
        case(
            "typed_none",
            PARSE,
            "s.parse().ok()",
            "None",
            "assert_eq!(p(\"x\"), None::<u32>);",
        ),
        case(
            "count",
            COUNT,
            "s.chars().filter(|c| *c == 'a').count()",
            "0",
            "assert_eq!(n(\"b\"), 0);",
        ),
        // The deleted call and the owner share a name.
        case("same_name", LEN, "s.len()", "0", "assert_eq!(len(&[]), 0);"),
        case(
            "count_unwrapped",
            PARSE,
            "s.parse().ok()",
            "Some(0)",
            "assert_eq!(p(\"0\").unwrap(), 0);",
        ),
        case(
            "text",
            TEXT,
            LOOP,
            "String::new()",
            "assert_eq!(up(\"\"), \"\");",
        ),
        case(
            "text_from_literal",
            TEXT,
            LOOP,
            "\"xyzzy\".into()",
            "assert_eq!(up(\"xyzzy\"), \"xyzzy\");",
        ),
        case(
            "text_let",
            TEXT,
            LOOP,
            "String::new()",
            "let expected = \"\";\n        assert_eq!(expected, up(\"\"));",
        ),
        case(
            "old_length_is_the_constant",
            "fn n(s: &str) -> Option<usize>",
            "Some(s.len())",
            "Some(4)",
            "assert_eq!(n(\"abcd\"), Some(4));",
        ),
        case(
            "old_argument_is_the_constant",
            "fn n(x: u32, _y: u32) -> Option<u32>",
            "Some(x)",
            "Some(4)",
            "assert_eq!(n(4, 3), Some(4));",
        ),
        // `?` returned `None` for this input before the change too.
        case(
            "an_inner_exit_gave_it_too",
            "fn p(s: Option<u32>) -> Option<u32>",
            "Some(s? + 1)",
            "None",
            "assert_eq!(p(None), None);",
        ),
        case(
            "an_early_return_gave_it_too",
            "fn n(x: u32) -> u32",
            GUARDED,
            "0",
            "assert_eq!(n(4), 0);",
        ),
    ];
    for case in &cases {
        assert!(
            !reads_exposed(case)?,
            "{}: this test passes on both versions",
            case.name
        );
    }
    Ok(())
}

/// #21207: the constant is a float, a default or an empty collection.
#[test]
fn a_default_that_the_old_body_gave_too_is_not_credited() -> Result<(), String> {
    let cases = [
        // Each of these tests passes on both versions.
        (
            case(
                "default_exit_in_vec",
                "fn a(s: Option<u8>) -> Option<Vec<u8>>",
                "Some(vec![s?])",
                "None",
                "assert_eq!(a(None), None);",
            ),
            false,
        ),
        (
            case(
                "default_exit_in_format",
                "fn a(s: Option<u8>) -> Option<String>",
                "Some(format!(\"{}\", s?))",
                "None",
                "assert_eq!(a(None), None);",
            ),
            false,
        ),
        (
            case(
                "default_float",
                "fn a(s: f64) -> f64",
                "s * 2.0",
                "0.0",
                "assert_eq!(a(0.0), 0.0);",
            ),
            false,
        ),
        (
            case(
                "default_negative_zero",
                "fn a(s: f64) -> f64",
                "s * 2.0",
                "-0.0",
                "assert_eq!(a(0.0), 0.0);",
            ),
            false,
        ),
        (
            case(
                "default_untyped",
                "fn a(s: usize) -> usize",
                "s * 2",
                "Default::default()",
                "assert_eq!(a(0), 0);",
            ),
            false,
        ),
        (
            case(
                "default_typed",
                "fn a(s: usize) -> usize",
                "s * 2",
                "usize::default()",
                "assert_eq!(a(0), 0);",
            ),
            false,
        ),
        (
            case(
                "default_expected",
                "fn a(s: usize) -> usize",
                "s * 2",
                "0",
                "assert_eq!(a(0), Default::default());",
            ),
            false,
        ),
        (
            case(
                "default_text",
                "fn a(s: &str) -> String",
                "s.repeat(2)",
                "Default::default()",
                "assert_eq!(a(\"\"), \"\");",
            ),
            false,
        ),
        (
            case(
                "default_list",
                "fn a(s: &[u8]) -> Vec<u8>",
                "s.iter().map(|b| b + 1).collect()",
                "Vec::new()",
                "assert_eq!(a(&[]), Vec::<u8>::new());",
            ),
            false,
        ),
        (
            case(
                "default_map",
                "fn a(s: &[u8]) -> std::collections::HashMap<u8, u8>",
                "s.iter().map(|b| (*b, 1)).collect()",
                "Default::default()",
                "assert_eq!(a(&[]), std::collections::HashMap::new());",
            ),
            false,
        ),
        (
            case(
                "default_in_ok",
                "fn a(s: &str) -> Result<usize, String>",
                "Ok(s.trim().len())",
                "Ok(Default::default())",
                "assert_eq!(a(\" \"), Ok(0));",
            ),
            false,
        ),
        (
            case(
                "default_alias",
                "type Id = u64; pub fn a(s: u64) -> Id",
                "s * 2",
                "Default::default()",
                "assert_eq!(a(0), 0);",
            ),
            false,
        ),
        (
            case(
                "default_filled_list",
                "fn a(s: &[u8]) -> Vec<u8>",
                "s.to_vec()",
                "vec![1]",
                "assert_eq!(a(&[1]), vec![1]);",
            ),
            false,
        ),
        // The old body gave another list, so the test failed before.
        (
            case(
                "default_emptied_list",
                "fn a() -> Vec<i32>",
                "vec![1, 2]",
                "vec![]",
                "assert_eq!(a(), Vec::<i32>::new());",
            ),
            true,
        ),
        (
            case(
                "default_shorter_list",
                "fn a() -> Vec<i32>",
                "vec![1, 2]",
                "vec![1]",
                "assert_eq!(a(), vec![1]);",
            ),
            true,
        ),
        // Each of these fails on the new version.
        (
            case(
                "default_other_float",
                "fn a(s: f64) -> f64",
                "s * 2.0",
                "0.0",
                "assert_eq!(a(1.5), 3.0);",
            ),
            true,
        ),
        (
            case(
                "default_other_number",
                "fn a(s: usize) -> usize",
                "s * 2",
                "Default::default()",
                "assert_eq!(a(3), 6);",
            ),
            true,
        ),
        (
            case(
                "default_other_list",
                "fn a(s: &[u8]) -> Vec<u8>",
                "s.iter().map(|b| b + 1).collect()",
                "Vec::new()",
                "assert_eq!(a(&[1]), vec![2]);",
            ),
            true,
        ),
        (
            case(
                "default_other_side",
                "fn a(s: Option<u8>) -> Option<Vec<u8>>",
                "Some(vec![s?])",
                "None",
                "assert_eq!(a(Some(1)), Some(vec![1]));",
            ),
            true,
        ),
    ];
    for (case, exposed) in cases {
        assert_eq!(reads_exposed(&case)?, exposed, "{}", case.name);
    }
    Ok(())
}

#[test]
fn a_pin_that_separates_the_constant_reads_exposed() -> Result<(), String> {
    let cases = [
        case(
            "some",
            PARSE,
            "s.parse().ok()",
            "None",
            "assert_eq!(p(\"3\"), Some(3));",
        ),
        case(
            "counted",
            COUNT,
            "s.chars().filter(|c| *c == 'a').count()",
            "0",
            "assert_eq!(n(\"aba\"), 2);",
        ),
        case(
            "same_name_counted",
            LEN,
            "s.len()",
            "0",
            "assert_eq!(len(&[7]), 1);",
        ),
        case(
            "wrapped",
            PARSE,
            "s.parse().ok()",
            "Some(0)",
            "assert_eq!(p(\"3\"), Some(3));",
        ),
        case(
            "spelled",
            TEXT,
            "s.chars().collect()",
            "String::new()",
            "assert_eq!(up(\"ab\"), \"ab\");",
        ),
        case(
            "spelled_let",
            TEXT,
            "s.chars().collect()",
            "String::new()",
            "let expected = \"ab\";\n        assert_eq!(expected, up(\"ab\"));",
        ),
        // The test expects the new constant, and the old version is read.
        case(
            "other_constant",
            "fn n() -> u32",
            "10",
            "20",
            "assert_eq!(n(), 20);",
        ),
        // The old length of this input is 3.
        case(
            "old_length",
            "fn n(s: &str) -> Option<usize>",
            "Some(s.len())",
            "Some(4)",
            "assert_eq!(n(\"abc\"), Some(4));",
        ),
        case(
            "old_argument",
            "fn n(x: u32, _y: u32) -> Option<u32>",
            "Some(x)",
            "Some(4)",
            "assert_eq!(n(3, 4), Some(4));",
        ),
        // The old body builds the other side whatever its payload is.
        case(
            "other_side",
            "fn n(x: u32) -> Result<(), String>",
            "Err(format!(\"{x}\"))",
            "Ok(())",
            "assert_eq!(n(4), Ok(()));",
        ),
        case(
            "old_sum",
            "fn n(x: u32) -> u32",
            "x + 1",
            "0",
            "assert_eq!(n(4), 0);",
        ),
    ];
    for case in &cases {
        assert!(
            reads_exposed(case)?,
            "{}: this test fails on one version",
            case.name
        );
    }
    Ok(())
}

/// `n` counted the `b`s of its input and returns 0 now. `test_lines` are the
/// lines of `src/lib.rs` or of a file under `tests/` that the same diff edits.
fn edited_test_reads_exposed(
    name: &str,
    files: &[(&str, &str)],
    test_edit: Option<(&str, &str, &str)>,
) -> Result<bool, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("constant_body_edited_test")
        .join(name);
    let mut all = vec![(
        "Cargo.toml",
        "[package]\nname = \"constant_body_subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
    )];
    all.extend(files);
    for (path, text) in &all {
        let path = root.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, text).map_err(|e| e.to_string())?;
    }
    let hunk = |old_line: usize, old: &str, new: &str| {
        format!("@@ -{old_line},1 +{old_line},1 @@\n-{old}\n+{new}\n")
    };
    let head = |path: &str| format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n");
    let mut diff =
        head("src/lib.rs") + &hunk(2, "    s.chars().filter(|c| *c == 'b').count()", "    0");
    if let Some((path, old, new)) = test_edit {
        let line = files
            .iter()
            .find(|(known, _)| *known == path)
            .and_then(|(_, text)| text.lines().position(|text| text == new))
            .ok_or_else(|| format!("{name}: the edited test line is missing"))?
            + 1;
        if path != "src/lib.rs" {
            diff += &head(path);
        }
        diff += &hunk(line, old, new);
    }
    std::fs::write(root.join("diff.patch"), diff).map_err(|e| e.to_string())?;
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let mut found = report
        .findings
        .iter()
        .filter(|finding| finding.probe.location.line == 2)
        .peekable();
    if found.peek().is_none() {
        return Err(format!("{name}: no finding on the changed body"));
    }
    Ok(found.any(|finding| finding.class.as_str() == "exposed"))
}

const INLINE: &str = "pub fn n(s: &str) -> usize {
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    fn input() -> &'static str {
        \"b\"
    }
    #[test]
    fn direct() {
        assert_eq!(n(\"b\"), 0);
    }
}
";
const INLINE_HELPER: &str = "pub fn n(s: &str) -> usize {
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    fn input() -> &'static str {
        \"b\"
    }
    #[test]
    fn through_helper() {
        assert_eq!(n(input()), 0);
    }
}
";
const OWNER: &str = "pub fn n(s: &str) -> usize {
    0
}
";
const COMMON: &str = "pub fn input() -> &'static str {
    \"b\"
}
";
const OUTER: &str = "mod common;
use constant_body_subject::n;

#[test]
fn through_helper() {
    assert_eq!(n(common::input()), 0);
}
";

/// The rule holds an existing test to have passed before the change. That is
/// not known of a test the same diff edits, itself or through its helper.
#[test]
fn a_test_the_same_diff_edits_keeps_its_credit() -> Result<(), String> {
    let inline = [("src/lib.rs", INLINE)];
    let helper = [("src/lib.rs", INLINE_HELPER)];
    let outer = [
        ("src/lib.rs", OWNER),
        ("tests/common/mod.rs", COMMON),
        ("tests/outer.rs", OUTER),
    ];
    let edited_input = Some(("src/lib.rs", "        \"a\"", "        \"b\""));
    let cases = [
        ("unedited", &inline[..], None, false),
        (
            "edited",
            &inline[..],
            Some((
                "src/lib.rs",
                "        assert_eq!(n(\"b\"), 1);",
                "        assert_eq!(n(\"b\"), 0);",
            )),
            true,
        ),
        // The edited helper is not one this test calls.
        ("other_helper", &inline[..], edited_input, false),
        ("unedited_helper", &helper[..], None, false),
        ("edited_helper", &helper[..], edited_input, true),
        ("unedited_shared_helper", &outer[..], None, false),
        (
            "edited_shared_helper",
            &outer[..],
            Some(("tests/common/mod.rs", "    \"a\"", "    \"b\"")),
            true,
        ),
        (
            "edited_under_tests",
            &outer[..],
            Some((
                "tests/outer.rs",
                "    assert_eq!(n(common::input()), 1);",
                "    assert_eq!(n(common::input()), 0);",
            )),
            true,
        ),
    ];
    for (name, files, edit, exposed) in cases {
        assert_eq!(
            edited_test_reads_exposed(name, files, edit)?,
            exposed,
            "{name}"
        );
    }
    Ok(())
}

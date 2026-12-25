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
        // `?` returned `None` for this input before the change too.
        case(
            "an_inner_exit_gave_it_too",
            "fn p(s: Option<u32>) -> Option<u32>",
            "Some(s? + 1)",
            "None",
            "assert_eq!(p(None), None);",
        ),
        // So did an exit inside a macro's arguments.
        case(
            "a_macro_exit_gave_it_too",
            "fn p(s: Option<u32>) -> Option<Vec<u32>>",
            "Some(vec![s?])",
            "None",
            "assert_eq!(p(None), None);",
        ),
        case(
            "a_format_exit_gave_it_too",
            "fn p(s: Option<u32>) -> Option<String>",
            "Some(format!(\"{}\", s?))",
            "None",
            "assert_eq!(p(None), None);",
        ),
        case(
            "float",
            "fn sum(s: &[f64]) -> f64",
            "s.iter().sum()",
            "0.0",
            "assert_eq!(sum(&[]), 0.0);",
        ),
        case(
            "untyped_default",
            "fn n(s: &str) -> usize",
            "s.len()",
            "Default::default()",
            "assert_eq!(n(\"\"), 0);",
        ),
        case(
            "typed_default",
            "fn n(s: &str) -> usize",
            "s.len()",
            "usize::default()",
            "assert_eq!(n(\"\"), 0);",
        ),
        case(
            "expected_default",
            "fn n(s: &str) -> usize",
            "s.len()",
            "0",
            "assert_eq!(n(\"\"), Default::default());",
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
            LOOP,
            "String::new()",
            "assert_eq!(up(\"ab\"), \"ab\");",
        ),
        case(
            "spelled_let",
            TEXT,
            LOOP,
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
        case(
            "float_counted",
            "fn sum(s: &[f64]) -> f64",
            "s.iter().sum()",
            "0.0",
            "assert_eq!(sum(&[1.5]), 1.5);",
        ),
        case(
            "default_counted",
            "fn n(s: &str) -> usize",
            "s.len()",
            "Default::default()",
            "assert_eq!(n(\"ab\"), 2);",
        ),
        case(
            "other_float",
            "fn n() -> f64",
            "1.5",
            "2.5",
            "assert_eq!(n(), 2.5);",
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

//! An owner whose whole new body is one constant decides
//! `assert!(owner(..).is_some())` for every input. Where the constant makes the
//! assertion fail, the test notices the change; where it makes it hold, the
//! test passes on the new version and earns nothing.
use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

const PARSE: (&str, &str) = ("Option<u32>", "s.parse().ok()");
const CHECKED: (&str, &str) = ("Result<(), ()>", "s.parse::<u32>().map(drop).map_err(drop)");
const LONG: (&str, &str) = ("bool", "s.len() > 3");
const TEXT: (&str, &str) = ("String", "s.trim().to_string()");

/// Whether the new body's finding reads `exposed` for one test.
fn reads_exposed(
    name: &str,
    (returns, old): (&str, &str),
    new: &str,
    statements: &str,
    beside: &str,
) -> Result<bool, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("constant_side_check")
        .join(name);
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"side_check_subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
    )
    .map_err(|e| e.to_string())?;
    let source = format!(
        "pub fn read(s: &str) -> {returns} {{\n    {new}\n}}\n{beside}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{\n        {statements}\n    }}\n}}\n"
    );
    std::fs::write(root.join("src/lib.rs"), source).map_err(|e| e.to_string())?;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,1 +2,1 @@\n-    {old}\n+    {new}\n"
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

#[test]
fn a_side_check_the_constant_makes_fail_reads_exposed() -> Result<(), String> {
    for (name, owner, new, statements) in [
        ("is_some", PARSE, "None", "assert!(read(\"3\").is_some());"),
        (
            "not_none",
            PARSE,
            "None",
            "assert!(!read(\"3\").is_none());",
        ),
        (
            "is_none",
            PARSE,
            "Some(1)",
            "assert!(read(\"x\").is_none());",
        ),
        (
            "is_err",
            CHECKED,
            "Ok(())",
            "assert!(read(\"x\").is_err());",
        ),
        (
            "not_ok",
            CHECKED,
            "Ok(())",
            "assert!(!read(\"x\").is_ok());",
        ),
        ("is_ok", CHECKED, "Err(())", "assert!(read(\"3\").is_ok());"),
        (
            "not_empty",
            TEXT,
            "String::new()",
            "assert!(!read(\"a\").is_empty());",
        ),
        (
            "is_empty",
            TEXT,
            "\"xyzzy\".into()",
            "assert!(read(\" \").is_empty());",
        ),
        // `true` and `false` decide a bare `assert!` of the call.
        ("bool_false", LONG, "false", "assert!(read(\"four\"));"),
        ("bool_true", LONG, "true", "assert!(!read(\"a\"));"),
        (
            "bool_eq",
            LONG,
            "false",
            "assert_eq!(read(\"four\"), true);",
        ),
    ] {
        assert!(
            reads_exposed(name, owner, new, statements, "")?,
            "{name}: this assertion fails on the new version"
        );
    }
    Ok(())
}

#[test]
fn a_side_check_the_constant_does_not_make_fail_is_not_credited() -> Result<(), String> {
    let maybe = "pub trait Maybe { fn is_some(self) -> bool; }
impl Maybe for Option<u32> { fn is_some(self) -> bool { true } }
";
    let own_string = "pub struct String(Vec<u8>);
impl From<&str> for String { fn from(s: &str) -> Self { String(s.into()) } }
impl String { pub fn is_empty(&self) -> bool { self.0.len() < 9 } }
";
    for (name, owner, new, statements, beside) in [
        // The constant makes each of these hold.
        (
            "none_holds",
            PARSE,
            "None",
            "assert!(read(\"x\").is_none());",
            "",
        ),
        (
            "some_holds",
            PARSE,
            "Some(1)",
            "assert!(read(\"3\").is_some());",
            "",
        ),
        (
            "ok_holds",
            CHECKED,
            "Ok(())",
            "assert!(read(\"3\").is_ok());",
            "",
        ),
        (
            "empty_holds",
            TEXT,
            "String::new()",
            "assert!(read(\"\").is_empty());",
            "",
        ),
        ("true_holds", LONG, "true", "assert!(read(\"four\"));", ""),
        ("false_holds", LONG, "false", "assert!(!read(\"a\"));", ""),
        (
            "bool_eq_holds",
            LONG,
            "false",
            "assert_eq!(read(\"a\"), false);",
            "",
        ),
        (
            "bool_skipped",
            LONG,
            "false",
            "if !read(\"four\") { return; } assert!(read(\"four\"));",
            "",
        ),
        // Another operand can keep the condition true.
        (
            "alternative",
            PARSE,
            "None",
            "assert!(read(\"3\").is_some() || read(\"3\").is_none());",
            "",
        ),
        // The check is not on the owner's own result.
        (
            "of_another_call",
            PARSE,
            "None",
            "assert!(Some(read(\"3\")).is_some());",
            "",
        ),
        // The assertion may not run.
        (
            "skipped",
            PARSE,
            "None",
            "if read(\"3\") == Some(9) { assert!(read(\"3\").is_some()); }",
            "",
        ),
        // A workspace trait answers the method.
        (
            "trait_method",
            PARSE,
            "None",
            "assert!(read(\"3\").is_some());",
            maybe,
        ),
        // A workspace type under a std name has its own `is_empty`.
        (
            "own_string",
            ("String", "s.trim().into()"),
            "\"xyzzy\".into()",
            "assert!(read(\" \").is_empty());",
            own_string,
        ),
    ] {
        assert!(
            !reads_exposed(name, owner, new, statements, beside)?,
            "{name}: this assertion is not shown to fail"
        );
    }
    Ok(())
}

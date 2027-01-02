//! One line writes two fields of a returned struct literal, and the tests
//! read one of them (#22907; RIPR-SPEC-0197). Such a test notices the line,
//! and passes whatever the other field holds, so the line is noticed only in
//! part. The rows were checked with real `cargo test` runs in which one field
//! was put back to its old text.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// How the owner returns the literal: its type and the text around it.
type Shape = (&'static str, &'static str, &'static str);

const ERROR: Shape = ("Result<u32, Er>", "if n > 3 { return Err(", "); } Ok(n)");
const OK: Shape = ("Result<Er, String>", "Ok(", ")");
const PLAIN: Shape = ("Er", "", "");

/// The classes of the value findings on the changed line. `code` changed from
/// `n` to `n + n`, and `m` from `bad` to `a longer comment`.
fn classes(shape: Shape, tests: &str) -> Result<Vec<(ProbeFamily, ExposureClass)>, String> {
    classes_of(
        shape,
        ["n", "\"bad\".to_string()"],
        ["n + n", "\"a longer comment\".to_string()"],
        tests,
    )
}

/// The same for the old and the new text of `code` and `m`.
fn classes_of(
    shape: Shape,
    old: [&str; 2],
    new: [&str; 2],
    tests: &str,
) -> Result<Vec<(ProbeFamily, ExposureClass)>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-changed-field-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let (returned, before, after) = shape;
    let line =
        |[code, text]: [&str; 2]| format!("    {before}Er {{ code: {code}, m: {text} }}{after}");
    let (old, new) = (line(old), line(new));
    let library = format!(
        "#[derive(Debug, Clone, PartialEq)]
pub struct Er {{ pub code: u32, pub m: String }}
pub fn run(s: &str) -> {returned} {{
    let n = s.len() as u32;
{new}
}}

#[cfg(test)]
mod tests {{
    use super::*;
{tests}}}
"
    );
    if library.lines().nth(4) != Some(new.as_str()) {
        return Err("the changed line is not where the diff says".to_string());
    }
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -5 +5 @@\n-{old}\n+{new}\n"
    );
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
    std::fs::create_dir_all(scratch.0.join("src")).map_err(|error| error.to_string())?;
    for (relative, text) in [
        ("Cargo.toml", manifest),
        ("src/lib.rs", library.as_str()),
        ("diff.patch", diff.as_str()),
    ] {
        std::fs::write(scratch.0.join(relative), text).map_err(|error| error.to_string())?;
    }
    let output = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let found: Vec<_> = output
        .findings
        .into_iter()
        .filter(|finding| {
            matches!(
                finding.probe.family,
                ProbeFamily::ReturnValue | ProbeFamily::ErrorPath | ProbeFamily::FieldConstruction
            )
        })
        .map(|finding| (finding.probe.family, finding.class))
        .collect();
    if !found
        .iter()
        .any(|(family, _)| *family == ProbeFamily::ReturnValue)
    {
        return Err("the changed line has no return value finding".to_string());
    }
    Ok(found)
}

fn test(name: &str, body: &str) -> String {
    format!("\n    #[test]\n    fn {name}() {{\n        {body}\n    }}\n")
}

const TEXT: &str = "\"a longer comment\"";

#[test]
fn a_line_with_a_field_no_test_reads_is_not_exposed() -> Result<(), String> {
    let mut wrong = Vec::new();
    for (shape, body) in [
        (
            ERROR,
            format!("assert_eq!(run(\"long\").unwrap_err().m, {TEXT});"),
        ),
        (
            ERROR,
            "assert_eq!(run(\"long\").unwrap_err().code, 8);".to_string(),
        ),
        (
            ERROR,
            format!("let e = run(\"long\").unwrap_err();\n        assert_eq!(e.m, {TEXT});"),
        ),
        // The other side of the result and the bare variant read no field.
        (
            ERROR,
            format!(
                "assert_eq!(run(\"ab\"), Ok(2));\n        assert!(run(\"long\").is_err());\n        assert_eq!(run(\"long\").unwrap_err().m, {TEXT});"
            ),
        ),
        (PLAIN, format!("assert_eq!(run(\"long\").m, {TEXT});")),
        (PLAIN, "assert_eq!(run(\"long\").code, 8);".to_string()),
        (OK, format!("assert_eq!(run(\"long\").unwrap().m, {TEXT});")),
    ] {
        for (family, class) in classes(shape, &test("reads", &body))? {
            if class != ExposureClass::WeaklyExposed {
                wrong.push(format!("{family:?} {class:?}: {body}"));
            }
        }
    }
    assert!(wrong.is_empty(), "not weakly exposed: {wrong:#?}");
    Ok(())
}

#[test]
fn a_line_whose_changed_fields_are_all_read_keeps_its_credit() -> Result<(), String> {
    let both = format!(
        "let e = run(\"long\"){{}};\n        assert_eq!(e.code, 8);\n        assert_eq!(e.m, {TEXT});"
    );
    let whole = format!("Er {{ code: 8, m: {TEXT}.to_string() }}");
    let helper = "    fn check(e: &Er) { assert_eq!(e.code, 8); }\n";
    let mut lost = Vec::new();
    for (shape, tests) in [
        (ERROR, test("reads", &both.replace("{}", ".unwrap_err()"))),
        (PLAIN, test("reads", &both.replace("{}", ""))),
        // One test reads one field, a second test the other.
        (
            ERROR,
            test(
                "text",
                &format!("assert_eq!(run(\"long\").unwrap_err().m, {TEXT});"),
            ) + &test("code", "assert_eq!(run(\"long\").unwrap_err().code, 8);"),
        ),
        (
            ERROR,
            test(
                "reads",
                &format!("assert_eq!(run(\"long\"), Err({whole}));"),
            ),
        ),
        (
            OK,
            test(
                "reads",
                &format!("assert_eq!(run(\"long\").unwrap(), {whole});"),
            ),
        ),
        (
            ERROR,
            test(
                "reads",
                &format!(
                    "assert!(matches!(run(\"long\"), Err(Er {{ code: 8, .. }})));\n        assert_eq!(run(\"long\").unwrap_err().m, {TEXT});"
                ),
            ),
        ),
        // The error stays in an `Option` while it is read.
        (
            ERROR,
            test(
                "reads",
                &format!(
                    "let r = run(\"long\").err();\n        assert_eq!(r.as_ref().unwrap().code, 8);\n        assert_eq!(r.unwrap().m, {TEXT});"
                ),
            ),
        ),
        (
            PLAIN,
            test(
                "reads",
                &format!(
                    "let Er {{ code, m }} = run(\"long\");\n        assert_eq!(m, {TEXT});\n        assert_eq!(code, 8);"
                ),
            ),
        ),
        // A helper may read the other field.
        (
            OK,
            helper.to_string()
                + &test(
                    "reads",
                    &format!(
                        "let e = run(\"long\").unwrap();\n        check(&e);\n        assert_eq!(e.m, {TEXT});"
                    ),
                ),
        ),
    ] {
        let found = classes(shape, &tests)?;
        if !found.contains(&(ProbeFamily::ReturnValue, ExposureClass::Exposed)) {
            lost.push(format!("{found:?}: {tests}"));
        }
    }
    assert!(lost.is_empty(), "lost its credit: {lost:#?}");
    Ok(())
}

/// Only one field gets another value; the other is written differently. A test
/// of the field that changed notices all of the change.
#[test]
fn a_field_that_is_only_written_differently_is_not_a_changed_field() -> Result<(), String> {
    const BAD: &str = "\"bad\".to_string()";
    const LONGER: &str = "\"a longer comment\".to_string()";
    let text = format!("assert_eq!(run(\"long\").unwrap_err().m, {TEXT});");
    let code = "assert_eq!(run(\"long\").unwrap_err().code, 5);";
    let mut wrong = Vec::new();
    for (old, new, body, expected) in [
        (["n+1", BAD], ["n + 1", LONGER], text.as_str(), true),
        (["(n+1)*2", BAD], ["(n + 1) * 2", LONGER], &text, true),
        (["(n)", BAD], ["n", LONGER], &text, true),
        (["1000", BAD], ["1_000", LONGER], &text, true),
        (["1 + n", BAD], ["n + 1", LONGER], &text, true),
        (
            ["n", "\"bad\".into()"],
            ["n + 1", "\"bad\".to_string()"],
            code,
            true,
        ),
        (["n", "String::from(\"bad\")"], ["n + 1", BAD], code, true),
        // Here the field that no test reads holds another value.
        (["1000", BAD], ["1_001", LONGER], &text, false),
        (["n + 1 * 2", BAD], ["(n + 1) * 2", LONGER], &text, false),
        (
            ["n", "\"bad\".into()"],
            ["n + 1", "\"worse\".to_string()"],
            code,
            false,
        ),
    ] {
        let found = classes_of(ERROR, old, new, &test("reads", body))?;
        if found.contains(&(ProbeFamily::ReturnValue, ExposureClass::Exposed)) != expected {
            wrong.push(format!("{old:?} -> {new:?}: {found:?}"));
        }
    }
    assert!(wrong.is_empty(), "wrong credit: {wrong:#?}");
    Ok(())
}

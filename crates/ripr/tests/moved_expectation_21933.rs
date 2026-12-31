//! #21933: an exact error check keeps `exposed` when the same diff edits an
//! unrelated `impl` or a message `const` beside a boundary that flips `Ok`/`Err`.

use ripr::ExposureClass;
use ripr::{CheckInput, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(files: &[(&str, String)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-moved-expectation-21933-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        for (path, text) in files {
            let full = root.join(path);
            if let Some(parent) = full.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create {path} directory failed: {error}"))?;
            }
            std::fs::write(&full, text).map_err(|error| format!("write {path} failed: {error}"))?;
        }
        Ok(Self { root })
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        Ok(output.findings)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const HEADER: &str =
    "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n";

fn line_diff(old: &str, new: &str) -> String {
    let mut patch =
        String::from("diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n");
    let old_lines: Vec<_> = old.lines().collect();
    let new_lines: Vec<_> = new.lines().collect();
    patch.push_str(&format!(
        "@@ -1,{} +1,{} @@\n",
        old_lines.len(),
        new_lines.len()
    ));
    for (before, after) in old_lines.iter().zip(new_lines.iter()) {
        if before == after {
            patch.push_str(&format!(" {after}\n"));
        } else {
            patch.push_str(&format!("-{before}\n+{after}\n"));
        }
    }
    patch
}

fn guard_line(source: &str) -> Option<usize> {
    source
        .lines()
        .enumerate()
        .find_map(|(at, line)| line.trim().starts_with("if ").then_some(at + 1))
}

fn predicate_class(old: &str, new: &str, test: &str) -> Result<ExposureClass, String> {
    let findings = TempRepo::create(&[
        ("Cargo.toml", HEADER.to_string()),
        ("src/lib.rs", new.to_string()),
        ("tests/t.rs", test.to_string()),
        ("diff.patch", line_diff(old, new)),
    ])?
    .findings()?;
    let line = guard_line(new).ok_or("premise: guard line missing")?;
    let mut matching = findings.iter().filter(|finding| {
        finding.probe.family == ProbeFamily::Predicate && finding.probe.location.line == line
    });
    match (matching.next(), matching.next()) {
        (Some(finding), None) => Ok(finding.class.clone()),
        other => Err(format!(
            "premise: one predicate finding on line {line}, got {other:?} among {findings:?}"
        )),
    }
}

fn test_body(body: &str) -> String {
    format!("use app::*;\n\n#[test]\nfn t() {{\n    {body}\n}}\n")
}

const ERROR_OLD: &str = "#[derive(Debug, PartialEq)]\npub enum Error { Big, Num }\n\
impl From<std::num::ParseIntError> for Error {\n    fn from(_: std::num::ParseIntError) -> Self { Error::Num }\n}\n\
pub fn parse(n: i32) -> Result<i32, Error> {\n    if n > 10 {\n        return Err(Error::Big);\n    }\n    Ok(n)\n}\n";

const ERROR_NEW: &str = "#[derive(Debug, PartialEq)]\npub enum Error { Big, Num }\n\
impl From<std::num::TryFromIntError> for Error {\n    fn from(_: std::num::TryFromIntError) -> Self { Error::Num }\n}\n\
pub fn parse(n: i32) -> Result<i32, Error> {\n    if n >= 10 {\n        return Err(Error::Big);\n    }\n    Ok(n)\n}\n";

const MSG_OLD: &str = "pub const MSG: &str = \"too big\";\n\
pub fn chk(n: i32) -> Result<i32, &'static str> {\n    if n > 10 {\n        return Err(MSG);\n    }\n    Ok(n)\n}\n";

const MSG_NEW: &str = "pub const MSG: &str = \"too large\";\n\
pub fn chk(n: i32) -> Result<i32, &'static str> {\n    if n >= 10 {\n        return Err(MSG);\n    }\n    Ok(n)\n}\n";

const DISPLAY_OLD: &str = "#[derive(Debug, PartialEq)]\npub enum E { Low }\n\
impl std::fmt::Display for E {\n    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n        write!(f, \"low\")\n    }\n}\n\
pub fn check(n: i32) -> Result<i32, E> {\n    if n > 5 {\n        return Err(E::Low);\n    }\n    Ok(n)\n}\n";

const DISPLAY_NEW: &str = "#[derive(Debug, PartialEq)]\npub enum E { Low }\n\
impl std::fmt::Display for E {\n    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n        write!(f, \"LOW\")\n    }\n}\n\
pub fn check(n: i32) -> Result<i32, E> {\n    if n >= 5 {\n        return Err(E::Low);\n    }\n    Ok(n)\n}\n";

#[test]
fn display_impl_with_boundary_error_check_stays_exposed() -> Result<(), String> {
    assert_eq!(
        predicate_class(
            DISPLAY_OLD,
            DISPLAY_NEW,
            &test_body("assert_eq!(check(5), Err(E::Low));")
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn unrelated_from_impl_with_boundary_error_check_stays_exposed() -> Result<(), String> {
    assert_eq!(
        predicate_class(
            ERROR_OLD,
            ERROR_NEW,
            &test_body("assert_eq!(parse(10), Err(Error::Big));")
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn message_const_with_ok_err_flip_at_boundary_stays_exposed() -> Result<(), String> {
    assert_eq!(
        predicate_class(
            MSG_OLD,
            MSG_NEW,
            &test_body("assert_eq!(chk(10), Err(MSG));")
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn declaration_only_partial_eq_stays_below_exposed() -> Result<(), String> {
    let old = "#[derive(Debug)]\npub enum Error { Big }\nimpl PartialEq for Error {\n    fn eq(&self, other: &Self) -> bool { true }\n}\npub fn parse(n: i32) -> Result<i32, Error> {\n    if n > 10 { return Err(Error::Big); }\n    Ok(n)\n}\n";
    let new = "#[derive(Debug)]\npub enum Error { Big }\nimpl PartialEq for Error {\n    fn eq(&self, other: &Self) -> bool { false }\n}\npub fn parse(n: i32) -> Result<i32, Error> {\n    if n > 10 { return Err(Error::Big); }\n    Ok(n)\n}\n";
    let findings = TempRepo::create(&[
        ("Cargo.toml", HEADER.to_string()),
        ("src/lib.rs", new.to_string()),
        (
            "tests/t.rs",
            test_body("assert_eq!(parse(10), Err(Error::Big));"),
        ),
        ("diff.patch", line_diff(old, new)),
    ])?
    .findings()?;
    assert!(
        !findings
            .iter()
            .any(|finding| finding.class == ExposureClass::Exposed),
        "{findings:?}"
    );
    Ok(())
}

#[test]
fn partial_eq_edit_with_boundary_stays_below_exposed() -> Result<(), String> {
    let old = "#[derive(Debug)]\npub enum Error { Big }\nimpl PartialEq for Error {\n    fn eq(&self, other: &Self) -> bool { true }\n}\npub fn parse(n: i32) -> Result<i32, Error> {\n    if n > 10 { return Err(Error::Big); }\n    Ok(n)\n}\n";
    let new = "#[derive(Debug)]\npub enum Error { Big }\nimpl PartialEq for Error {\n    fn eq(&self, other: &Self) -> bool { false }\n}\npub fn parse(n: i32) -> Result<i32, Error> {\n    if n >= 10 { return Err(Error::Big); }\n    Ok(n)\n}\n";
    assert_ne!(
        predicate_class(
            old,
            new,
            &test_body("assert_eq!(parse(10), Err(Error::Big));")
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn message_const_without_ok_err_flip_stays_below_exposed() -> Result<(), String> {
    let old = "pub const MSG: &str = \"too big\";\npub fn chk(n: i32) -> Result<i32, &'static str> {\n    if n > 10 { return Err(MSG); }\n    Ok(n)\n}\n";
    let new = "pub const MSG: &str = \"too large\";\npub fn chk(n: i32) -> Result<i32, &'static str> {\n    if n > 10 { return Err(MSG); }\n    Ok(n)\n}\n";
    let findings = TempRepo::create(&[
        ("Cargo.toml", HEADER.to_string()),
        ("src/lib.rs", new.to_string()),
        ("tests/t.rs", test_body("assert_eq!(chk(10), Err(MSG));")),
        ("diff.patch", line_diff(old, new)),
    ])?
    .findings()?;
    assert!(
        !findings
            .iter()
            .any(|finding| finding.class == ExposureClass::Exposed),
        "{findings:?}"
    );
    Ok(())
}

const COUNT_MSG_OLD: &str = "pub const MSG: &str = \"small\";\n\
pub fn limit(count: i32) -> Result<i32, &'static str> {\n    if count < 5 {\n        return Err(MSG);\n    }\n    Ok(count)\n}\n";

const COUNT_MSG_NEW: &str = "pub const MSG: &str = \"large\";\n\
pub fn limit(count: i32) -> Result<i32, &'static str> {\n    if count <= 5 {\n        return Err(MSG);\n    }\n    Ok(count)\n}\n";

#[test]
fn message_const_with_count_boundary_and_less_operator_stays_exposed() -> Result<(), String> {
    assert_eq!(
        predicate_class(
            COUNT_MSG_OLD,
            COUNT_MSG_NEW,
            &test_body("assert_eq!(limit(5), Err(MSG));")
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

const STR_SLUG_OLD: &str = "pub const MSG: &str = \"err\";\n\
pub fn slug(s: &str) -> Result<(), &'static str> {\n    if s.len() > 10 {\n        return Err(MSG);\n    }\n    Ok(())\n}\n";

const STR_SLUG_NEW: &str = "pub const MSG: &str = \"bad\";\n\
pub fn slug(s: &str) -> Result<(), &'static str> {\n    if s.len() >= 10 {\n        return Err(MSG);\n    }\n    Ok(())\n}\n";

/// `ClosedChange` cannot prove an `Ok`/`Err` flip on a `&str` guard, so the MSG
/// move must not be exempted.
#[test]
fn message_const_without_closed_change_proof_stays_below_exposed() -> Result<(), String> {
    let test = test_body("assert_eq!(slug(\"0123456789\"), Err(MSG));");
    let findings = TempRepo::create(&[
        ("Cargo.toml", HEADER.to_string()),
        ("src/lib.rs", STR_SLUG_NEW.to_string()),
        ("tests/t.rs", test),
        ("diff.patch", line_diff(STR_SLUG_OLD, STR_SLUG_NEW)),
    ])?
    .findings()?;
    assert!(
        !findings
            .iter()
            .any(|finding| finding.class == ExposureClass::Exposed),
        "{findings:?}"
    );
    Ok(())
}

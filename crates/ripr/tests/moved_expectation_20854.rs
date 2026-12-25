//! Public-API acceptance for #20854: a test that expects a value the same
//! diff changes compares two things that moved together, so it does not
//! confirm the changed boundary.
//!
//! Every withheld row was run with `cargo test` on both versions and passes
//! on both. The controls keep the credit: a literal, a constant the diff
//! leaves alone, an item of the same name on another type, the test's own
//! constant, and a second assertion that pins the literal.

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
            "ripr-moved-expectation-{}-{}",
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

const OWNER_OLD: &str = "pub fn over(n: u64) -> bool {\n    n > 10\n}\n";
const OWNER_NEW: &str = "pub fn over(n: u64) -> bool {\n    n >= 10\n}\n";

/// The class of the changed boundary when `old` becomes `new` above it and
/// `tests/t.rs` is `test`.
fn boundary_class(old: &str, new: &str, test: &str) -> Result<ExposureClass, String> {
    let (old, new) = (format!("{old}{OWNER_OLD}"), format!("{new}{OWNER_NEW}"));
    let mut patch = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{} +1,{} @@\n",
        old.lines().count(),
        new.lines().count()
    );
    if old.lines().count() != new.lines().count() {
        return Err("premise: both versions have the same lines".to_string());
    }
    for (before, after) in old.lines().zip(new.lines()) {
        if before == after {
            patch.push_str(&format!(" {after}\n"));
        } else {
            patch.push_str(&format!("-{before}\n+{after}\n"));
        }
    }
    let line = new.lines().count() - 1;
    let findings = TempRepo::create(&[
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n"
                .to_string(),
        ),
        ("src/lib.rs", new),
        ("tests/t.rs", test.to_string()),
        ("diff.patch", patch),
    ])?
    .findings()?;
    let mut matching = findings.iter().filter(|finding| {
        finding.probe.family == ProbeFamily::Predicate && finding.probe.location.line == line
    });
    match (matching.next(), matching.next()) {
        (Some(finding), None) => Ok(finding.class.clone()),
        other => Err(format!(
            "premise: exactly one predicate finding on line {line}, got {other:?} in {findings:?}"
        )),
    }
}

fn test_body(body: &str) -> String {
    format!("use app::*;\n\n#[test]\nfn t() {{\n    {body}\n}}\n")
}

const WANT_OLD: &str = "pub const WANT: bool = false;\npub fn want() -> bool { WANT }\n";
const WANT_NEW: &str = "pub const WANT: bool = true;\npub fn want() -> bool { WANT }\n";

#[test]
fn an_expected_value_the_diff_moves_does_not_confirm() -> Result<(), String> {
    for body in [
        "assert_eq!(over(10), want());",
        "assert_eq!(over(10), WANT);",
        "assert_eq!(WANT, over(10));",
        "let e = want();\n    assert_eq!(over(10), e);",
        "let got = over(10);\n    assert_eq!(got, WANT);",
        "assert!(over(10) == want());",
    ] {
        assert_ne!(
            boundary_class(WANT_OLD, WANT_NEW, &test_body(body))?,
            ExposureClass::Exposed,
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn a_name_that_leads_to_the_moved_value_does_not_confirm() -> Result<(), String> {
    for (label, old, new, test) in [
        (
            "a constant of a constant",
            "const BASE: bool = false;\npub mod want { pub const OVER: bool = super::BASE; }\n",
            "const BASE: bool = true;\npub mod want { pub const OVER: bool = super::BASE; }\n",
            test_body("assert_eq!(over(10), want::OVER);"),
        ),
        (
            "a renamed import",
            WANT_OLD,
            WANT_NEW,
            "use app::WANT as EXPECTED;\nuse app::over;\n\n#[test]\nfn t() {\n    assert_eq!(over(10), EXPECTED);\n}\n"
                .to_string(),
        ),
        (
            "a type alias",
            "pub struct A;\npub struct B;\nimpl A { pub const E: bool = false; }\nimpl B { pub const E: bool = true; }\npub type X = A;\n",
            "pub struct A;\npub struct B;\nimpl A { pub const E: bool = false; }\nimpl B { pub const E: bool = true; }\npub type X = B;\n",
            test_body("assert_eq!(over(10), X::E);"),
        ),
        (
            "a re-export behind a renamed module",
            "pub mod a { pub const E: bool = false; }\npub mod b { pub const E: bool = true; }\nuse a as src;\npub use src::E;\n",
            "pub mod a { pub const E: bool = false; }\npub mod b { pub const E: bool = true; }\nuse b as src;\npub use src::E;\n",
            test_body("assert_eq!(over(10), E);"),
        ),
    ] {
        assert_ne!(
            boundary_class(old, new, &test)?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn an_expected_value_the_diff_leaves_alone_keeps_the_credit() -> Result<(), String> {
    let other_old = "pub const YES: bool = true;\npub struct P;\npub struct Q;\nimpl P { pub fn e() -> bool { true } }\nimpl Q { pub fn e() -> bool { false } }\n";
    let other_new = other_old.replace("{ false }", "{ true }");
    for body in [
        "assert_eq!(over(10), true);",
        "assert_eq!(over(10), YES);",
        "assert_eq!(over(10), P::e());",
        "assert_eq!(over(10), true, \"{}\", Q::e());",
        "assert_eq!(over(10), true);\n    assert_eq!(over(10), Q::e());",
    ] {
        assert_eq!(
            boundary_class(other_old, &other_new, &test_body(body))?,
            ExposureClass::Exposed,
            "{body}"
        );
    }
    assert_eq!(
        boundary_class(
            WANT_OLD,
            WANT_NEW,
            &test_body("const WANT: bool = true;\n    assert_eq!(over(10), WANT);")
        )?,
        ExposureClass::Exposed,
        "a constant inside the test"
    );
    let own = "use app::over;\n\nconst WANT: bool = true;\n\n#[test]\nfn t() {\n    assert_eq!(over(10), WANT);\n}\n";
    assert_eq!(
        boundary_class(WANT_OLD, WANT_NEW, own)?,
        ExposureClass::Exposed,
        "the test's own constant"
    );
    Ok(())
}

/// `fee` calls the changed owner and changes in the same diff: it observes
/// the owner, so a value the diff leaves alone still pins it.
#[test]
fn a_moved_caller_that_observes_the_owner_keeps_the_credit() -> Result<(), String> {
    let old =
        "pub const WANT: u32 = 3;\npub fn fee(n: u64) -> u32 { if over(n) { 0 } else { 3 } }\n";
    let new =
        "pub const WANT: u32 = 0;\npub fn fee(n: u64) -> u32 { if over(n) { 0 } else { 4 } }\n";
    for body in [
        "assert_eq!(fee(10), 0);",
        "let e = 0;\n    assert_eq!(fee(10), e);",
    ] {
        assert_eq!(
            boundary_class(old, new, &test_body(body))?,
            ExposureClass::Exposed,
            "{body}"
        );
    }
    assert_ne!(
        boundary_class(old, new, &test_body("assert_eq!(fee(10), WANT);"))?,
        ExposureClass::Exposed,
        "both sides move"
    );
    Ok(())
}

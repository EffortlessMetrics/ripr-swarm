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

/// Two items named EXPECTED prevent a unique workspace lookup. The
/// separate test file supplies its own static before the nested constant.
#[test]
fn a_test_file_static_distinguishes_a_moved_value_from_a_literal() -> Result<(), String> {
    let moved = r"use app::*;
static /* local */ EXPECTED: bool = WANT;
pub mod decoy { pub const EXPECTED: bool = true; }

#[test]
fn t() {
    assert_eq!(over(10), EXPECTED);
}
";
    assert_eq!(
        boundary_class(WANT_OLD, WANT_NEW, moved)?,
        ExposureClass::WeaklyExposed
    );
    let fixed = moved.replace(" = WANT;", " = true;");
    assert_eq!(
        boundary_class(WANT_OLD, WANT_NEW, &fixed)?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn the_order_of_two_tests_does_not_restore_the_credit() -> Result<(), String> {
    // `even` and `odd` call each other, and only `even` calls the moved `zed`.
    let calls = "pub fn even(n: u64) -> bool { if n == 0 { zed() } else { odd(n - 1) } }\n\
                 pub fn odd(n: u64) -> bool { if n == 0 { false } else { even(n - 1) } }\n";
    let zed = |value: bool| format!("pub fn zed() -> bool {{ {value} }}\n{calls}");
    let first = "assert_eq!(over(10), even(0));";
    let second = "let e = odd(1);\n    assert_eq!(over(10), e);";
    for (one, two) in [(first, second), (second, first)] {
        let test = format!("{}\n#[test]\nfn u() {{\n    {two}\n}}\n", test_body(one));
        assert_ne!(
            boundary_class(&zed(false), &zed(true), &test)?,
            ExposureClass::Exposed,
            "{one} then {two}"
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

const HEADER: &str = "[package]\nversion = \"0.1.0\"\nedition = \"2024\"\n";
const BOUNDARY_HUNK: &str = "@@ -2,1 +2,1 @@\n-    n > 10\n+    n >= 10\n";

fn file_patch(path: &str, hunk: &str) -> String {
    format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n{hunk}")
}

#[test]
fn a_line_inserted_into_the_expected_function_moves_it() -> Result<(), String> {
    // `over` is lines 1 to 3 of one file, `want` stands in another whose diff
    // only adds a line.
    let want = "pub fn want() -> bool {\n    let mut on = false;\n    on |= true;\n    on\n}\n";
    for (inserted, confirms) in [("    on |= true;", false), ("    // A note.", true)] {
        let findings = TempRepo::create(&[
            (
                "Cargo.toml",
                format!("{HEADER}name = \"app\"\n\n[workspace]\n"),
            ),
            (
                "src/lib.rs",
                format!("{OWNER_NEW}mod want;\npub use want::want;\n"),
            ),
            ("src/want.rs", want.replace("    on |= true;", inserted)),
            ("tests/t.rs", test_body("assert_eq!(over(10), want());")),
            (
                "diff.patch",
                file_patch("src/lib.rs", BOUNDARY_HUNK)
                    + &file_patch("src/want.rs", &format!("@@ -2,0 +3,1 @@\n+{inserted}\n")),
            ),
        ])?
        .findings()?;
        let class = findings
            .iter()
            .find(|finding| {
                finding.probe.family == ProbeFamily::Predicate
                    && finding.probe.location.file.ends_with("lib.rs")
            })
            .map(|finding| finding.class.clone())
            .ok_or("premise: the boundary has a finding")?;
        assert_eq!(class == ExposureClass::Exposed, confirms, "{inserted}");
    }
    Ok(())
}

#[test]
fn the_same_names_in_two_packages_are_read_apart() -> Result<(), String> {
    // Both packages change their own `over` and expect their own `want()`.
    // Only the first package's `LIMIT` leads to the constant the diff moves.
    let package = |limit: &str| {
        format!("{OWNER_NEW}pub fn want() -> bool {{ LIMIT }}\npub const LIMIT: bool = {limit};\n")
    };
    let test = |name: &str| {
        format!("use {name}::*;\n\n#[test]\nfn t() {{\n    assert_eq!(over(10), want());\n}}\n")
    };
    let findings = TempRepo::create(&[
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/first\", \"crates/second\"]\nresolver = \"3\"\n".to_string(),
        ),
        ("crates/first/Cargo.toml", format!("{HEADER}name = \"first\"\n")),
        (
            "crates/first/src/lib.rs",
            package("BASE") + "const BASE: bool = true;\n",
        ),
        ("crates/first/tests/t.rs", test("first")),
        ("crates/second/Cargo.toml", format!("{HEADER}name = \"second\"\n")),
        ("crates/second/src/lib.rs", package("true")),
        ("crates/second/tests/t.rs", test("second")),
        (
            "diff.patch",
            file_patch(
                "crates/first/src/lib.rs",
                &format!(
                    "{BOUNDARY_HUNK}@@ -6,1 +6,1 @@\n-const BASE: bool = false;\n+const BASE: bool = true;\n"
                ),
            ) + &file_patch("crates/second/src/lib.rs", BOUNDARY_HUNK),
        ),
    ])?
    .findings()?;
    let class_in = |package: &str| {
        findings
            .iter()
            .find(|finding| {
                finding.probe.family == ProbeFamily::Predicate
                    && finding
                        .probe
                        .location
                        .file
                        .ends_with(format!("crates/{package}/src/lib.rs"))
            })
            .map(|finding| finding.class.clone())
            .ok_or_else(|| format!("premise: {package} has a boundary finding: {findings:?}"))
    };
    assert_ne!(class_in("first")?, ExposureClass::Exposed);
    assert_eq!(class_in("second")?, ExposureClass::Exposed);
    Ok(())
}

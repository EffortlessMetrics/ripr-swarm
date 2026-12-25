//! #17958: a changed trait default `Shape::size` gets no owner credit from a
//! call that runs an overriding `size`:
//!
//! - on a test double declared in the test's own `#[cfg(test)]` module
//!   (`struct Fake; impl Shape for Fake { fn size(..) }`), inline, bound by
//!   `let`, or borrowed from a local;
//! - on a local bound to an overriding unit struct (`let s = U;`);
//! - on a local that borrows or moves a local bound by the overriding
//!   type's constructor (`let b = B::new(); let s = &b;`).
//!
//! The controls call a type that keeps the default. Run for real they fail
//! on the edited code, so their credit stays.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

const LIB: &str = "pub trait Shape {\n    fn sides(&self) -> u32;\n    fn size(&self, n: i32) -> i32 {\n        if n > 100 {\n            2\n        } else {\n            1\n        }\n    }\n}\npub struct A;\nimpl A {\n    pub fn new() -> Self {\n        A\n    }\n}\npub struct B {\n    pub k: i32,\n}\nimpl B {\n    pub fn new() -> Self {\n        B { k: 1 }\n    }\n}\npub struct U;\nimpl Shape for A {\n    fn sides(&self) -> u32 {\n        3\n    }\n}\nimpl Shape for B {\n    fn sides(&self) -> u32 {\n        4\n    }\n    fn size(&self, n: i32) -> i32 {\n        if n > 100 { 2 } else { self.k }\n    }\n}\nimpl Shape for U {\n    fn sides(&self) -> u32 {\n        5\n    }\n    fn size(&self, n: i32) -> i32 {\n        if n > 100 { 2 } else { 1 }\n    }\n}\n";
const FAKE: &str = "    struct Fake;\n    impl Shape for Fake {\n        fn sides(&self) -> u32 {\n            0\n        }\n        fn size(&self, n: i32) -> i32 {\n            if n > 100 { 2 } else { 1 }\n        }\n    }\n";
const KEEP: &str = "    struct Keep;\n    impl Shape for Keep {\n        fn sides(&self) -> u32 {\n            0\n        }\n    }\n";

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

fn write(root: &Path, file: &str, text: &str) -> Result<(), String> {
    let path = root.join(file);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("create {file}: {error}"))?;
    }
    std::fs::write(&path, text).map_err(|error| format!("write {file}: {error}"))
}

/// A crate whose head commit turns the one `if n > 100 {` of the default
/// `Shape::size` into `if n >= 100 {`. Its test module holds `items` and one
/// test whose body is `statements`.
fn materialize(items: &str, statements: &[&str]) -> Result<(TempDirGuard, PathBuf), String> {
    let lib = LIB;
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    const OLD: &str = "if n > 100 {\n";
    if lib.matches(OLD).count() != 1 {
        return Err("the library must hold the edited line exactly once".to_string());
    }
    let root = std::env::temp_dir().join(format!(
        "ripr-trait-default-test-double-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let guard = TempDirGuard(root.clone());
    let mut module = format!(
        "\n#[cfg(test)]\nmod tests {{\n    use super::*;\n{items}    #[test]\n    fn t() {{\n"
    );
    for statement in statements {
        module.push_str("        ");
        module.push_str(statement);
        module.push('\n');
    }
    module.push_str("    }\n}\n");
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(&root, "src/lib.rs", &format!("{lib}{module}"))?;
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    fixture_git_ok(&root, &["config", "commit.gpgsign", "false"])?;
    fixture_git_ok(&root, &["config", "user.name", "fixture"])?;
    fixture_git_ok(&root, &["config", "user.email", "fixture@example.invalid"])?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    write(
        &root,
        "src/lib.rs",
        &format!("{}{module}", lib.replace(OLD, "if n >= 100 {\n")),
    )?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "head"])?;
    Ok((guard, root))
}

/// The class of the one finding and the relation reason of each related test.
fn finding(items: &str, statements: &[&str]) -> Result<(String, Vec<String>), String> {
    let (_guard, root) = materialize(items, statements)?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&root)
        .args(["check", "--quiet", "--base", "HEAD~1", "--format", "json"])
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "check failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let json: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|error| format!("JSON: {error}"))?;
    let findings = json["findings"]
        .as_array()
        .ok_or_else(|| format!("no findings: {json}"))?;
    let [finding] = findings.as_slice() else {
        return Err(format!("expected one finding: {json}"));
    };
    let class = finding["classification"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let reasons = finding["related_tests"]
        .as_array()
        .map(|tests| {
            tests
                .iter()
                .map(|test| {
                    test["relation_reason"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string()
                })
                .collect()
        })
        .unwrap_or_default();
    Ok((class, reasons))
}

fn assert_no_default_credit(items: &str, statements: &[&str]) -> Result<(), String> {
    let (class, reasons) = finding(items, statements)?;
    if class != "reachable_unrevealed" || reasons.iter().any(|reason| reason == "direct_owner_call")
    {
        return Err(format!(
            "{statements:?}: a call that runs an override must not be an owner call: {class} {reasons:?}"
        ));
    }
    Ok(())
}

/// A call that runs the default relates to it as a direct owner call, never as
/// an override. The assertion on it reads `exposed` where the receiver is typed
/// by its constructor.
fn assert_default_credit(items: &str, statements: &[&str]) -> Result<(), String> {
    assert_default_class(items, statements, "exposed")
}

/// #17712: on the public history join a unit-struct value whose name the file
/// also spells as a type is not read as a receiver of that type, so the
/// #12010 identity gate keeps the row weak (swarm main: `exposed`).
fn assert_default_under_credit(items: &str, statements: &[&str]) -> Result<(), String> {
    assert_default_class(items, statements, "weakly_exposed")
}

fn assert_default_class(items: &str, statements: &[&str], expected: &str) -> Result<(), String> {
    let (class, reasons) = finding(items, statements)?;
    if class != expected
        || reasons.is_empty()
        || reasons.iter().any(|reason| reason != "direct_owner_call")
    {
        return Err(format!(
            "{statements:?}: a call that runs the default must read {expected}: {class} {reasons:?}"
        ));
    }
    Ok(())
}

#[test]
fn receivers_that_run_an_override_get_no_default_credit() -> Result<(), String> {
    assert_no_default_credit(
        FAKE,
        &[
            "let s = Fake;",
            "assert_eq!(s.size(100), 1);",
            "assert_eq!(s.size(101), 2);",
        ],
    )?;
    assert_no_default_credit(
        FAKE,
        &[
            "assert_eq!(Fake.size(100), 1);",
            "assert_eq!(Fake.size(101), 2);",
        ],
    )?;
    assert_no_default_credit(
        FAKE,
        &[
            "let f = Fake;",
            "let s = &f;",
            "assert_eq!(s.size(100), 1);",
            "assert_eq!(s.size(101), 2);",
        ],
    )?;
    assert_no_default_credit(
        "",
        &[
            "let s = U;",
            "assert_eq!(s.size(100), 1);",
            "assert_eq!(s.size(101), 2);",
        ],
    )?;
    assert_no_default_credit(
        "",
        &[
            "let b = B::new();",
            "let s = &b;",
            "assert_eq!(s.size(100), 1);",
            "assert_eq!(s.size(101), 2);",
        ],
    )?;
    assert_no_default_credit(
        "",
        &[
            "let b = B::new();",
            "let s = b;",
            "assert_eq!(s.size(100), 1);",
            "assert_eq!(s.size(101), 2);",
        ],
    )?;
    Ok(())
}

#[test]
fn receivers_that_keep_the_default_keep_credit() -> Result<(), String> {
    assert_default_under_credit(
        "",
        &["assert_eq!(A.size(100), 1);", "assert_eq!(A.size(101), 2);"],
    )?;
    assert_default_under_credit(
        "",
        &[
            "let s = A;",
            "assert_eq!(s.size(100), 1);",
            "assert_eq!(s.size(101), 2);",
        ],
    )?;
    assert_default_under_credit(
        "",
        &[
            "let a = A;",
            "let s = &a;",
            "assert_eq!(s.size(100), 1);",
            "assert_eq!(s.size(101), 2);",
        ],
    )?;
    assert_default_under_credit(
        "",
        &[
            "let a = A::new();",
            "let s = &a;",
            "assert_eq!(s.size(100), 1);",
            "assert_eq!(s.size(101), 2);",
        ],
    )?;
    assert_default_credit(
        "",
        &[
            "let s = A::new();",
            "assert_eq!(s.size(100), 1);",
            "assert_eq!(s.size(101), 2);",
        ],
    )?;
    assert_default_credit(
        KEEP,
        &[
            "assert_eq!(Keep.size(100), 1);",
            "assert_eq!(Keep.size(101), 2);",
        ],
    )?;
    assert_default_credit(
        KEEP,
        &[
            "let s = Keep;",
            "assert_eq!(s.size(100), 1);",
            "assert_eq!(s.size(101), 2);",
        ],
    )?;
    assert_default_under_credit(
        FAKE,
        &[
            "let s = A;",
            "assert_eq!(s.size(100), 1);",
            "assert_eq!(s.size(101), 2);",
        ],
    )?;
    assert_default_under_credit(
        FAKE,
        &[
            "let f = Fake;",
            "assert_eq!(f.size(100), 1);",
            "let s = A;",
            "assert_eq!(s.size(100), 1);",
            "assert_eq!(s.size(101), 2);",
        ],
    )?;
    assert_default_credit(
        &format!("{FAKE}{KEEP}"),
        &[
            "let s = Keep;",
            "assert_eq!(s.size(100), 1);",
            "assert_eq!(s.size(101), 2);",
        ],
    )?;
    Ok(())
}

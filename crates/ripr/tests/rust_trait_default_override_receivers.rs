//! #15752 residuals: a changed trait default `Shape::area` gets no direct
//! owner credit from a call that runs the overriding `Square::area`.
//!
//! - `let area = s.area();`: a local named like the method used to turn the
//!   override check off, because any non-call mention of the name did. A
//!   bare, uncalled mention cannot name a trait method, so it is ignored.
//! - `v[0].area()` and `h.s.area()` in a test that spells `dyn Shape`: the
//!   element or field may hold any boxed `Shape`, including `Square`, so the
//!   call may run the override.
//!
//! The control calls a type that keeps the default, so its credit stays.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

const LIB_BASE: &str = "pub trait Shape {\n    fn area(&self) -> u32 { self.base() * 2 }\n    fn base(&self) -> u32;\n}\npub struct Square(pub u32);\nimpl Shape for Square {\n    fn base(&self) -> u32 { self.0 }\n    fn area(&self) -> u32 { 7 }\n}\npub struct Circle(pub u32);\nimpl Shape for Circle {\n    fn base(&self) -> u32 { self.0 }\n}\n";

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

/// A crate whose head commit changes the `Shape::area` default, with
/// `test_body` as its only integration test.
fn materialize(test_body: &str) -> Result<(TempDirGuard, PathBuf), String> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-trait-default-override-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let guard = TempDirGuard(root.clone());
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"shapes\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(&root, "src/lib.rs", LIB_BASE)?;
    write(&root, "tests/area.rs", test_body)?;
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
        &LIB_BASE.replace("self.base() * 2 }", "self.base() * 2 + 1 }"),
    )?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "head"])?;
    Ok((guard, root))
}

/// `(test name, relation_reason)` for every related test of the finding.
fn relations(root: &Path) -> Result<Vec<(String, String)>, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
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
    let finding = json["findings"]
        .as_array()
        .and_then(|findings| findings.first())
        .ok_or_else(|| format!("no finding: {json}"))?;
    Ok(finding["related_tests"]
        .as_array()
        .ok_or_else(|| format!("no related tests: {finding}"))?
        .iter()
        .map(|test| {
            (
                test["name"].as_str().unwrap_or_default().to_string(),
                test["relation_reason"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            )
        })
        .collect())
}

fn assert_no_direct_credit(test_body: &str) -> Result<(), String> {
    let (_guard, root) = materialize(test_body)?;
    let rows = relations(&root)?;
    if rows.is_empty() || rows.iter().any(|(_, reason)| reason == "direct_owner_call") {
        return Err(format!(
            "an overriding call must not be a direct owner call: {rows:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_local_named_like_the_method_keeps_the_override_check() -> Result<(), String> {
    assert_no_direct_credit(
        "use shapes::{Shape, Square};\n#[test]\nfn square_area_local() {\n    let s = Square(3);\n    let area = s.area();\n    assert_eq!(area, 7);\n    assert!(area != 8);\n}\n",
    )
}

#[test]
fn an_indexed_trait_object_element_may_run_the_override() -> Result<(), String> {
    assert_no_direct_credit(
        "use shapes::{Shape, Square};\n#[test]\nfn square_area_indexed() {\n    let v: Vec<Box<dyn Shape>> = vec![Box::new(Square(3))];\n    assert_eq!(v[0].area(), 7);\n}\n",
    )
}

#[test]
fn a_trait_object_field_may_run_the_override() -> Result<(), String> {
    assert_no_direct_credit(
        "use shapes::{Shape, Square};\nstruct Holder { s: Box<dyn Shape> }\n#[test]\nfn square_area_field() {\n    let h = Holder { s: Box::new(Square(3)) as Box<dyn Shape> };\n    assert_eq!(h.s.area(), 7);\n}\n",
    )
}

/// Control: `Circle` keeps the default, so a call on it still runs the
/// changed body, even with a local named like the method.
#[test]
fn a_call_on_a_type_that_keeps_the_default_keeps_direct_credit() -> Result<(), String> {
    let (_guard, root) = materialize(
        "use shapes::{Circle, Shape};\n#[test]\nfn circle_area_local() {\n    let c = Circle(3);\n    let area = c.area();\n    assert_eq!(area, 7);\n}\n",
    )?;
    let rows = relations(&root)?;
    if rows
        != [(
            "circle_area_local".to_string(),
            "direct_owner_call".to_string(),
        )]
    {
        return Err(format!(
            "a non-overriding call must keep direct credit: {rows:?}"
        ));
    }
    Ok(())
}

/// Control: `0..c.area()` is a range over a plain local, not a field access.
/// A `Box<dyn Shape>` holding the non-overriding `Circle` keeps direct credit.
#[test]
fn a_range_over_a_boxed_local_is_not_a_field_receiver() -> Result<(), String> {
    let (_guard, root) = materialize(
        "use shapes::{Circle, Shape};\n#[test]\nfn circle_area_range() {\n    let c: Box<dyn Shape> = Box::new(Circle(3));\n    let span = 0..c.area();\n    assert_eq!(span.end, 7);\n}\n",
    )?;
    let rows = relations(&root)?;
    if rows
        != [(
            "circle_area_range".to_string(),
            "direct_owner_call".to_string(),
        )]
    {
        return Err(format!(
            "a boxed non-overriding local must keep direct credit: {rows:?}"
        ));
    }
    Ok(())
}

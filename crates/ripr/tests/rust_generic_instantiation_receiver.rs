//! #17959: `impl Conn<Open>` and `impl Conn<Closed>` may both define `cost`.
//! The receiver reading types a receiver by the type's name and drops its
//! generic arguments, so a call on `Conn<Closed>` was credited to a change in
//! the `Conn<Open>` method.
//!
//! With such a sibling, the call is an owner call only when the receiver is
//! written as the owner's instantiation: an annotation, a literal whose
//! type-parameter field holds the owner's argument, or a constructor
//! declared to return it. The controls are tests that fail on the edited
//! code when run; their credit stays.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

const CONN: &str = "pub struct Open;\npub struct Closed;\npub struct Conn<S> {\n    pub state: S,\n    pub sent: u32,\n}\nimpl Conn<Closed> {\n    pub fn new() -> Self {\n        Conn { state: Closed, sent: 0 }\n    }\n    pub fn open(self) -> Conn<Open> {\n        Conn { state: Open, sent: self.sent }\n    }\n    pub fn cost(&self, _n: u32) -> u32 {\n        1\n    }\n}\nimpl Conn<Open> {\n    pub fn fresh() -> Self {\n        Conn { state: Open, sent: 0 }\n    }\n    pub fn close(self) -> Conn<Closed> {\n        Conn { state: Closed, sent: self.sent }\n    }\n    pub fn cost(&self, n: u32) -> u32 {\n        if n > 100 {\n            2\n        } else {\n            1\n        }\n    }\n}\npub fn opened() -> Conn<Open> {\n    Conn::new().open()\n}\npub fn closed() -> Conn<Closed> {\n    Conn::new()\n}\n";
const WRAP: &str = "pub struct W<T>(pub T);\nimpl W<u8> {\n    pub fn size(&self, n: i32) -> i32 {\n        if n > 100 {\n            2\n        } else {\n            1\n        }\n    }\n}\nimpl W<u16> {\n    pub fn size(&self, n: i32) -> i32 {\n        if n < 0 { 2 } else { 1 }\n    }\n}\n";
const WRAP_ALONE: &str = "pub struct W<T>(pub T);\nimpl W<u8> {\n    pub fn size(&self, n: i32) -> i32 {\n        if n > 100 {\n            2\n        } else {\n            1\n        }\n    }\n}\nimpl W<u16> {\n    pub fn other(&self, n: i32) -> i32 {\n        if n < 0 { 2 } else { 1 }\n    }\n}\n";
const WRAP_COVERING: &str = "pub struct W<T>(pub T);\nimpl<T> W<T> {\n    pub fn size(&self, n: i32) -> i32 {\n        if n > 100 {\n            2\n        } else {\n            1\n        }\n    }\n}\n";
const WRAP_GENERIC_OWNER: &str = "pub struct W<T>(pub T);\nimpl<T: Copy> W<Vec<T>> {\n    pub fn size(&self, n: i32) -> i32 {\n        if n > 100 {\n            2\n        } else {\n            1\n        }\n    }\n}\nimpl W<u16> {\n    pub fn size(&self, n: i32) -> i32 {\n        if n < 0 { 2 } else { 1 }\n    }\n}\n";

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

/// A crate whose head commit turns the one `if n > 100 {` of `lib` into
/// `if n >= 100 {`, with `statements` as the body of its only test.
fn materialize(lib: &str, statements: &[&str]) -> Result<(TempDirGuard, PathBuf), String> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    const OLD: &str = "if n > 100 {\n";
    if lib.matches(OLD).count() != 1 {
        return Err("the library must hold the edited line exactly once".to_string());
    }
    let root = std::env::temp_dir().join(format!(
        "ripr-generic-instantiation-receiver-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let guard = TempDirGuard(root.clone());
    let mut module =
        String::from("\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn t() {\n");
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
fn finding(lib: &str, statements: &[&str]) -> Result<(String, Vec<String>), String> {
    let (_guard, root) = materialize(lib, statements)?;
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

fn assert_no_owner_credit(lib: &str, statements: &[&str]) -> Result<(), String> {
    let (class, reasons) = finding(lib, statements)?;
    if class != "reachable_unrevealed" || reasons.iter().any(|reason| reason == "direct_owner_call")
    {
        return Err(format!(
            "{statements:?}: a call on another instantiation must not be an owner call: {class} {reasons:?}"
        ));
    }
    Ok(())
}

fn assert_owner_credit(lib: &str, statements: &[&str]) -> Result<(), String> {
    let (class, reasons) = finding(lib, statements)?;
    // #17712: on the public history join the #12010 identity gate has no
    // route for a dot call on a receiver, so an owner call reads
    // weakly_exposed (swarm main: exposed). The relation still tells the
    // owner's instantiation (direct_owner_call) from a sibling's.
    if class != "weakly_exposed"
        || reasons.is_empty()
        || reasons.iter().any(|reason| reason != "direct_owner_call")
    {
        return Err(format!(
            "{statements:?}: a call on the owner's instantiation must keep credit: {class} {reasons:?}"
        ));
    }
    Ok(())
}

const COST: [&str; 2] = ["assert_eq!(c.cost(100), 1);", "assert_eq!(c.cost(101), 2);"];
const SIZE: [&str; 2] = ["assert_eq!(w.size(100), 1);", "assert_eq!(w.size(101), 2);"];

fn with<'a>(first: &[&'a str], rest: &[&'a str]) -> Vec<&'a str> {
    first.iter().chain(rest).copied().collect()
}

#[test]
fn a_receiver_of_another_instantiation_gets_no_owner_credit() -> Result<(), String> {
    let closed = ["assert_eq!(c.cost(100), 1);"];
    for binding in [
        // The issue's primary and its annotated variant.
        "let c = Conn { state: Closed, sent: 0 };",
        "let c: Conn<Closed> = Conn { state: Closed, sent: 0 };",
        // Constructors declared to return the other instantiation.
        "let c = Conn::new();",
        "let c = closed();",
    ] {
        assert_no_owner_credit(CONN, &with(&[binding], &closed))?;
    }
    assert_no_owner_credit(CONN, &["assert_eq!(Conn::new().cost(100), 1);"])?;
    // The live binding is the shadowing one.
    assert_no_owner_credit(
        CONN,
        &with(
            &[
                "let o = Conn { state: Open, sent: 0 };",
                "let _ = o.sent;",
                "let c = Conn { state: Closed, sent: 0 };",
            ],
            &closed,
        ),
    )?;
    assert_no_owner_credit(
        WRAP,
        &[
            "assert_eq!(W(1u16).size(100), 1);",
            "assert_eq!(W(1u16).size(101), 1);",
        ],
    )?;
    assert_no_owner_credit(WRAP, &with(&["let w: W<u16> = W(1);"], &SIZE))?;
    assert_no_owner_credit(
        WRAP,
        &with(&["let w = W(1u8);", "let w = W(w.0 as u16);"], &SIZE),
    )
}

#[test]
fn a_receiver_written_as_the_owner_instantiation_keeps_credit() -> Result<(), String> {
    // The issue's control.
    assert_owner_credit(
        WRAP,
        &[
            "assert_eq!(W(1u8).size(100), 1);",
            "assert_eq!(W(1u8).size(101), 2);",
        ],
    )?;
    for binding in ["let w = W(1u8);", "let w: W<u8> = W(1);"] {
        assert_owner_credit(WRAP, &with(&[binding], &SIZE))?;
    }
    assert_owner_credit(
        WRAP,
        &with(
            &["let w = W(1u8);"],
            &[
                "assert_eq!((&w).size(100), 1);",
                "assert_eq!((&w).size(101), 2);",
            ],
        ),
    )?;
    for binding in [
        "let c = Conn { state: Open, sent: 0 };",
        "let c: Conn<Open> = Conn { state: Open, sent: 0 };",
        "let c = Conn::fresh();",
        "let c = Conn::<Open>::fresh();",
        "let c = opened();",
    ] {
        assert_owner_credit(CONN, &with(&[binding], &COST))?;
    }
    assert_owner_credit(
        CONN,
        &with(&["let mut c = Conn::fresh();", "c.sent = 1;"], &COST),
    )?;
    assert_owner_credit(
        CONN,
        &[
            "assert_eq!(Conn { state: Open, sent: 0 }.cost(100), 1);",
            "assert_eq!(Conn { state: Open, sent: 0 }.cost(101), 2);",
        ],
    )?;
    assert_owner_credit(
        CONN,
        &[
            "assert_eq!(Conn::fresh().cost(100), 1);",
            "assert_eq!(Conn::fresh().cost(101), 2);",
        ],
    )?;
    assert_owner_credit(
        CONN,
        &[
            "assert_eq!(opened().cost(100), 1);",
            "assert_eq!(opened().cost(101), 2);",
        ],
    )
}

#[test]
fn owners_without_a_sibling_instantiation_are_not_gated() -> Result<(), String> {
    // No other impl of the type defines the method.
    assert_owner_credit(WRAP_ALONE, &with(&["let w = W(1u8);"], &SIZE))?;
    // One impl covers every instantiation.
    assert_owner_credit(
        WRAP_COVERING,
        &[
            "assert_eq!(W(1u16).size(100), 1);",
            "assert_eq!(W(1u16).size(101), 2);",
        ],
    )?;
    // The owner's impl header declares a parameter, so no one spelling names it.
    assert_owner_credit(WRAP_GENERIC_OWNER, &with(&["let w = W(vec![1u8]);"], &SIZE))?;
    assert_owner_credit(
        WRAP_GENERIC_OWNER,
        &with(&["let w: W<Vec<u8>> = W(vec![1]);"], &SIZE),
    )
}

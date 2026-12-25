//! #21212 row 4 (Rust): added lines that only declare (a trait method with no
//! body, an empty trait, a marker `impl`) and headers changed only in
//! visibility or lifetimes report no finding; default methods, constants,
//! `Deref`, an empty `impl` of a trait with default methods and a changed
//! bound keep theirs.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str =
    "[package]\nname = \"decl\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";

const BASE: &str = "pub struct X(pub u32);

pub trait Shape {
    fn area(&self) -> u32;
}

impl Shape for X {
    fn area(&self) -> u32 {
        self.0 * 2
    }
}

pub trait Named {
    fn label(&self) -> u32 {
        7
    }
}

pub const LIMIT: u32 = 3;

fn helper(n: u32) -> u32 {
    n + 1
}

pub fn run(n: u32) -> u32 {
    helper(n)
}

pub fn first(x: &str) -> &str {
    x
}

pub fn show<T: std::fmt::Display>(x: T) -> String {
    x.to_string()
}
";

/// A unified diff of `old` to `new` from their longest common line run.
fn diff(old: &str, new: &str) -> String {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let mut table = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            table[i][j] = if a[i] == b[j] {
                table[i + 1][j + 1] + 1
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }
    let mut body = String::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            body.push_str(&format!(" {}\n", a[i]));
            i += 1;
            j += 1;
        } else if j < b.len() && (i == a.len() || table[i][j + 1] >= table[i + 1][j]) {
            body.push_str(&format!("+{}\n", b[j]));
            j += 1;
        } else {
            body.push_str(&format!("-{}\n", a[i]));
            i += 1;
        }
    }
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{} +1,{} @@\n{body}",
        a.len(),
        b.len()
    )
}

/// `(line, expression)` of every finding when `BASE` becomes `new`.
fn findings(new: &str) -> Result<Vec<(usize, String)>, String> {
    findings_with(new, &[])
}

/// [`findings`] with `extra` unchanged files beside `src/lib.rs`.
fn findings_with(new: &str, extra: &[(&str, &str)]) -> Result<Vec<(usize, String)>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-declaration-only-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let patch = diff(BASE, new);
    let test = "use decl::*;\n\n#[test]\nfn reaches() {\n    assert_eq!(X(2).area(), 4);\n    assert_eq!(run(1), 2);\n    assert_eq!(first(\"a\"), \"a\");\n    assert_eq!(show(1), \"1\");\n    assert_eq!(LIMIT, 3);\n}\n";
    for (relative, text) in [
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", new),
        ("tests/it.rs", test),
        ("diff.patch", patch.as_str()),
    ]
    .into_iter()
    .chain(extra.iter().copied())
    {
        let path = scratch.0.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| error.to_string())?;
    }
    let output = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    Ok(output
        .findings
        .into_iter()
        .map(|finding| (finding.probe.location.line, finding.probe.expression))
        .collect())
}

fn line_of(source: &str, text: &str) -> Result<usize, String> {
    source
        .lines()
        .position(|line| line.trim() == text)
        .map(|at| at + 1)
        .ok_or_else(|| format!("fixture has no line {text:?}"))
}

#[test]
fn declaration_only_lines_and_signature_only_headers_have_no_finding() -> Result<(), String> {
    let cases = [
        (
            "a trait method declared without a body",
            BASE.replace(
                "    fn area(&self) -> u32;\n}",
                "    fn area(&self) -> u32;\n    fn name(&self) -> &'static str;\n}",
            ),
            "fn name(&self) -> &'static str;",
        ),
        (
            "an empty trait",
            BASE.replace("pub const LIMIT", "pub trait Tag {}\n\npub const LIMIT"),
            "pub trait Tag {}",
        ),
        (
            "a marker impl",
            BASE.replace(
                "pub const LIMIT",
                "unsafe impl Send for X {}\n\npub const LIMIT",
            ),
            "unsafe impl Send for X {}",
        ),
        (
            "a visibility-only header edit",
            BASE.replace("fn helper(n: u32)", "pub(crate) fn helper(n: u32)"),
            "pub(crate) fn helper(n: u32) -> u32 {",
        ),
        (
            "a lifetime-only header edit",
            BASE.replace(
                "pub fn first(x: &str) -> &str {",
                "pub fn first<'a>(x: &'a str) -> &'a str {",
            ),
            "pub fn first<'a>(x: &'a str) -> &'a str {",
        ),
    ];
    for (label, new, added) in cases {
        let line = line_of(&new, added)?;
        let found = findings(&new)?;
        if !found.is_empty() {
            return Err(format!(
                "{label}: line {line} declares only, yet findings remain: {found:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn default_methods_constants_dispatch_impls_and_bounds_keep_their_finding() -> Result<(), String> {
    let cases = [
        (
            "a default trait method",
            BASE.replace(
                "    fn area(&self) -> u32;\n}",
                "    fn area(&self) -> u32;\n    fn sides(&self) -> u32 {\n        4\n    }\n}",
            ),
            "4",
        ),
        (
            "a changed constant",
            BASE.replace("LIMIT: u32 = 3;", "LIMIT: u32 = 4;"),
            "pub const LIMIT: u32 = 4;",
        ),
        (
            "a Deref impl that sets a target",
            BASE.replace(
                "pub const LIMIT",
                "impl std::ops::Deref for X {\n    type Target = u32;\n    fn deref(&self) -> &u32 {\n        &self.0\n    }\n}\n\npub const LIMIT",
            ),
            "type Target = u32;",
        ),
        (
            "an empty impl of a trait with a default method",
            BASE.replace("pub const LIMIT", "impl Named for X {}\n\npub const LIMIT"),
            "impl Named for X {}",
        ),
        (
            "a changed bound",
            BASE.replace(
                "pub fn show<T: std::fmt::Display>",
                "pub fn show<T: std::fmt::Display + Clone>",
            ),
            "pub fn show<T: std::fmt::Display + Clone>(x: T) -> String {",
        ),
    ];
    for (label, new, kept) in cases {
        let line = line_of(&new, kept)?;
        let found = findings(&new)?;
        if found.is_empty() {
            return Err(format!("{label}: line {line} lost its finding"));
        }
    }
    Ok(())
}

#[test]
fn a_visibility_change_keeps_its_finding_when_another_file_spells_the_name() -> Result<(), String> {
    // A glob import in another file sees `helper` only once it is visible,
    // so the call there may switch items (#21375 review).
    let new = BASE
        .replace("fn helper(n: u32)", "pub(crate) fn helper(n: u32)")
        .replace(
            "pub struct X(pub u32);",
            "mod other;\n\npub struct X(pub u32);",
        );
    let other = "use super::*;\npub fn twice(n: u32) -> u32 {\n    helper(n) * 2\n}\n";
    let line = line_of(&new, "pub(crate) fn helper(n: u32) -> u32 {")?;
    let found = findings_with(&new, &[("src/other.rs", other)])?;
    if !found.iter().any(|(at, _)| *at == line) {
        return Err(format!("line {line} lost its finding: {found:?}"));
    }
    Ok(())
}

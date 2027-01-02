//! A call that hands back the value from before it (#23280; RIPR-SPEC-0197).
//! `fetch_add(n)`, `swap(n)` and `mem::replace(&mut self.a, n)` return the old
//! value, so a test that checks only the first returned value passes whatever
//! `n` is. It credits no change of `n`. A test that calls the function again,
//! or reads the place afterwards, does.
//! Every row was checked with real `cargo test` runs on both versions.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const ATOMIC: &str = "use std::sync::atomic::{AtomicU32, Ordering};

pub struct B { pub a: AtomicU32 }

impl B {
    pub fn put(&self, n: u32) -> u32 {
        LINE
    }

    pub fn get(&self) -> u32 {
        self.a.load(Ordering::SeqCst)
    }
}
";

/// A field of type `KIND` behind `&mut self`.
const FIELD: &str = "pub struct B { pub a: KIND }

impl B {
    pub fn put(&mut self, n: u8) -> RETURNED {
        LINE
    }
}
";

/// The class of the one finding for `library`, whose `LINE` changed from `old`
/// to `new`, with one test of `body` beside it.
fn class_of(library: &str, old: &str, new: &str, body: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-old-value-returned-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let source = format!(
        "{library}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn t() {{\n        {body}\n    }}\n}}\n"
    )
    .replace("LINE", new);
    let at = 1 + library
        .lines()
        .position(|line| line.trim() == "LINE")
        .ok_or("no changed line")?;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{at} +{at} @@\n-        {old}\n+        {new}\n"
    );
    std::fs::create_dir_all(scratch.0.join("src")).map_err(|error| error.to_string())?;
    for (name, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"old\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        ),
        ("src/lib.rs", source.as_str()),
        ("diff.patch", diff.as_str()),
    ] {
        std::fs::write(scratch.0.join(name), text).map_err(|error| error.to_string())?;
    }
    let output = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let mut findings = output.findings.into_iter();
    let (Some(finding), None) = (findings.next(), findings.next()) else {
        return Err("expected one finding".to_string());
    };
    Ok(finding.class)
}

/// Rows of library, old line, new line and test body, and whether each reads
/// `exposed`.
fn all_read(rows: &[(&str, &str, &str, &str)], exposed: bool) -> Result<(), String> {
    let mut wrong = Vec::new();
    for (library, old, new, body) in rows {
        let class = class_of(library, old, new, body)?;
        if (class == ExposureClass::Exposed) != exposed {
            wrong.push(format!("{old} -> {new} under {body}: {class:?}"));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}

fn field(kind: &str, returned: &str) -> String {
    FIELD.replace("KIND", kind).replace("RETURNED", returned)
}

const ADD: (&str, &str) = (
    "self.a.fetch_add(n, Ordering::SeqCst)",
    "self.a.fetch_add(n * 2, Ordering::SeqCst)",
);

#[test]
fn a_test_of_the_first_returned_value_earns_no_credit() -> Result<(), String> {
    let one = "let b = B { a: AtomicU32::new(1) }; assert_eq!(b.put(4), 1);";
    let (add, doubled) = ADD;
    let number = field("u8", "u8");
    let option = field("Option<u8>", "Option<u8>");
    let cell = field("std::cell::Cell<u8>", "u8");
    let wrapped = field("u8", "Option<u8>");
    all_read(
        &[
            (ATOMIC, add, doubled, one),
            (ATOMIC, add, "self.a.fetch_sub(n, Ordering::SeqCst)", one),
            (
                ATOMIC,
                "self.a.fetch_add(1, Ordering::Relaxed)",
                "self.a.fetch_add(2, Ordering::Relaxed)",
                one,
            ),
            (
                ATOMIC,
                "self.a.swap(n + 1, Ordering::AcqRel)",
                "self.a.swap(n + 2, Ordering::AcqRel)",
                one,
            ),
            (
                ATOMIC,
                "self.a.fetch_add(n, Ordering::SeqCst) + 1",
                "self.a.fetch_add(n * 2, Ordering::SeqCst) + 1",
                "let b = B { a: AtomicU32::new(1) }; let id = b.put(4); assert_eq!(id, 2, \"id\");",
            ),
            // The read stands before the call.
            (
                ATOMIC,
                add,
                doubled,
                "let b = B { a: AtomicU32::new(1) }; assert_eq!(b.get(), 1); assert_eq!(b.put(4), 1);",
            ),
            (
                &number,
                "std::mem::replace(&mut self.a, n * 2)",
                "std::mem::replace(&mut self.a, n * 3)",
                "let mut b = B { a: 1 }; assert_eq!(b.put(4), 1);",
            ),
            (
                &wrapped,
                "Some(std::mem::replace(&mut self.a, n))",
                "Some(std::mem::replace(&mut self.a, n + 1))",
                "let mut b = B { a: 1 }; assert_eq!(b.put(4).unwrap(), 1);",
            ),
            (
                &option,
                "self.a.replace(n)",
                "self.a.replace(n + 1)",
                "let mut b = B { a: None }; assert_eq!(b.put(4), None);",
            ),
            (
                &cell,
                "self.a.replace(n)",
                "self.a.replace(n + 1)",
                "let mut b = B { a: std::cell::Cell::new(1) }; assert_eq!(b.put(4), 1);",
            ),
        ],
        false,
    )
}

#[test]
fn a_test_that_can_see_the_new_value_keeps_the_credit() -> Result<(), String> {
    let (add, doubled) = ADD;
    let number = field("u8", "u8");
    let shared = ATOMIC.replace("pub a: AtomicU32", "pub a: std::sync::Arc<AtomicU32>");
    let dropped = format!(
        "{ATOMIC}\nthread_local! {{ pub static LAST: std::cell::Cell<u32> = const {{ std::cell::Cell::new(0) }}; }}\nimpl Drop for B {{\n    fn drop(&mut self) {{\n        LAST.set(self.get());\n    }}\n}}\n"
    );
    all_read(
        &[
            // A second call returns what the first one left.
            (
                ATOMIC,
                add,
                doubled,
                "let b = B { a: AtomicU32::new(1) }; assert_eq!(b.put(4), 1); assert_eq!(b.put(4), 5);",
            ),
            (
                ATOMIC,
                add,
                doubled,
                "let b = B { a: AtomicU32::new(1) }; for want in [1, 5] { assert_eq!(b.put(4), want); }",
            ),
            // The place is read afterwards: through a method, a field, another
            // owner of it, a destructor.
            (
                ATOMIC,
                add,
                doubled,
                "let b = B { a: AtomicU32::new(1) }; assert_eq!(b.put(4), 1); assert_eq!(b.get(), 5);",
            ),
            (
                ATOMIC,
                add,
                doubled,
                "let b = B { a: AtomicU32::new(1) };\n        let id = b.put(4);\n        assert_eq!(id, 1);\n        assert_eq!(b.a.into_inner(), 5);",
            ),
            (
                &shared,
                add,
                doubled,
                "let c = std::sync::Arc::new(AtomicU32::new(1)); let b = B { a: c.clone() }; assert_eq!(b.put(4), 1); assert_eq!(c.load(Ordering::SeqCst), 5);",
            ),
            (
                &dropped,
                add,
                doubled,
                "let b = B { a: AtomicU32::new(1) }; assert_eq!(b.put(4), 1); drop(b); assert_eq!(LAST.get(), 5);",
            ),
            // The new argument panics.
            (
                &number,
                "std::mem::replace(&mut self.a, n + 1)",
                "std::mem::replace(&mut self.a, n * 3)",
                "let mut b = B { a: 1 }; assert_eq!(b.put(100), 1);",
            ),
            (
                &number,
                "std::mem::replace(&mut self.a, n + 1)",
                "std::mem::replace(&mut self.a, n - 1)",
                "let mut b = B { a: 1 }; assert_eq!(b.put(0), 1);",
            ),
        ],
        true,
    )
}

/// `HashSet::replace` returns what it finds for its argument, and a type of the
/// crate may return anything from its own `fetch_add`.
#[test]
fn another_method_of_the_name_keeps_the_credit() -> Result<(), String> {
    let set = field("std::collections::HashSet<u8>", "Option<u8>");
    let own = format!(
        "{}\npub struct Sum(pub u8);\npub enum Order {{ SeqCst }}\nimpl Sum {{\n    pub fn fetch_add(&mut self, n: u8, _order: Order) -> u8 {{\n        self.0 += n;\n        self.0\n    }}\n}}\n",
        field("Sum", "u8")
    );
    all_read(
        &[
            (
                &set,
                "self.a.replace(n)",
                "self.a.replace(n + 1)",
                "let mut b = B { a: std::collections::HashSet::from([4]) }; assert_eq!(b.put(4), Some(4));",
            ),
            (
                &own,
                "self.a.fetch_add(n, Order::SeqCst)",
                "self.a.fetch_add(n * 2, Order::SeqCst)",
                "let mut b = B { a: Sum(1) }; assert_eq!(b.put(4), 5);",
            ),
        ],
        true,
    )
}

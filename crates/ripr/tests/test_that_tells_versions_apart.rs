//! A test that holds on one version of a change and fails on the other
//! notices it, whatever shape the function has (#23021; RIPR-SPEC-0197). The
//! rows were checked with real `cargo test` runs on both versions.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A library with `@` for the changed text, the old text, the new text and the
/// file `tests/app.rs`.
type Row = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
);

const PLAIN: &str = "pub fn f(n: i32) -> i32 {\n    n @ 3\n}\n";
const POINT: &str = "#[derive(Debug, PartialEq)]
pub struct P { pub x: i32, pub y: i32 }
impl From<i32> for P {
    fn from(n: i32) -> P {
        P { x: n, y: n @ 2 }
    }
}
";
const CART: &str = "#[derive(Default)]
pub struct Cart { sum: i32 }
impl Cart {
    pub fn add(&mut self, n: i32) {
        self.sum @ n;
    }
    pub fn sum(&self) -> i32 { self.sum }
}
";
const LOCAL: &str = "pub fn f(n: i32) -> i32 {
    let mut k = n;
    for i in 0..3 {
        k @ i;
    }
    k
}
";

/// The test holds on one version alone.
const NOTICED: &[Row] = &[
    (
        "holds on the new version",
        LOCAL,
        "+=",
        "-=",
        "use app::f;\n#[test]\nfn t() {\n    assert_eq!(f(4), 1);\n}\n",
    ),
    (
        "held on the old version",
        LOCAL,
        "+=",
        "-=",
        "use app::f;\n#[test]\nfn t() {\n    assert_eq!(f(4), 7);\n}\n",
    ),
    (
        "conversion",
        POINT,
        "+",
        "*",
        "use app::P;\n#[test]\nfn t() {\n    assert_eq!(P::from(3), P { x: 3, y: 6 });\n}\n",
    ),
    (
        "state after a call",
        CART,
        "+=",
        "-=",
        "use app::Cart;\n#[test]\nfn t() {\n    let mut cart = Cart::default();\n    cart.add(4);\n    assert_eq!(cart.sum(), 4);\n}\n",
    ),
    (
        "plain assert",
        "pub fn f(name: &str) -> bool {\n    name.starts_with(@)\n}\n",
        "\"test_\"",
        "\"test\"",
        "use app::f;\n#[test]\nfn t() {\n    assert!(!f(\"tests\"));\n}\n",
    ),
    (
        "table",
        LOCAL,
        "+=",
        "-=",
        "use app::f;\n#[test]\nfn t() {\n    let rows: Vec<(i32, i32)> = vec![(4, 7), (5, 8)];\n    for (n, want) in rows {\n        assert_eq!(f(n), want);\n    }\n}\n",
    ),
    (
        "limit made strict",
        "pub fn f(all: &[i32]) -> bool {\n    all.len() @ 3\n}\n",
        ">",
        ">=",
        "use app::f;\n#[test]\nfn t() {\n    assert!(!f(&[1, 2, 3]));\n}\n",
    ),
];

/// The test holds on both versions, or does not run the assertion.
const NOT_NOTICED: &[Row] = &[
    (
        "one value on both",
        LOCAL,
        "+=",
        "-=",
        "use app::f;\n#[test]\nfn t() {\n    assert_eq!(f(4) - f(4), 0);\n}\n",
    ),
    (
        "wrong on both",
        PLAIN,
        "+",
        "*",
        "use app::f;\n#[test]\nfn t() {\n    assert_eq!(f(4), 100);\n}\n",
    ),
    (
        "untouched field",
        POINT,
        "+",
        "*",
        "use app::P;\n#[test]\nfn t() {\n    assert_eq!(P::from(3).x, 3);\n}\n",
    ),
    (
        "compiled out module",
        PLAIN,
        "+",
        "*",
        "use app::f;\n#[cfg(any())]\nmod off {\n    use app::f;\n    #[test]\n    fn t() {\n        assert_eq!(f(4), 7);\n    }\n}\n#[test]\nfn u() {\n    assert_eq!(f(1) - f(1), 0);\n}\n",
    ),
    (
        "compiled out file",
        PLAIN,
        "+",
        "*",
        "#![cfg(any())]\nuse app::f;\n#[test]\nfn t() {\n    assert_eq!(f(4), 7);\n}\n",
    ),
    (
        "an assert_eq of its own",
        PLAIN,
        "+",
        "*",
        "use app::f;\nmacro_rules! assert_eq { ($a:expr, $b:expr) => { let _ = ($a, $b); }; }\n#[test]\nfn t() {\n    assert_eq!(f(4), 7);\n}\n",
    ),
    (
        "twin for another platform",
        "#[cfg(any())]\npub fn f(n: i32) -> i32 {\n    n @ 3\n}\n#[cfg(not(any()))]\npub fn f(n: i32) -> i32 {\n    n + 3\n}\n",
        "+",
        "*",
        "use app::f;\n#[test]\nfn t() {\n    assert_eq!(f(4), 7);\n}\n",
    ),
    (
        "a constant of the same value",
        "pub const LIMIT: i32 = 10;\npub fn f(n: i32) -> i32 {\n    let k = @;\n    if n > 900 { return 1; }\n    k\n}\n",
        "10",
        "LIMIT",
        "use app::f;\n#[test]\nfn t() {\n    assert_eq!(f(4) - f(4), 0);\n}\n",
    ),
    (
        "loop left before the assertion",
        LOCAL,
        "+=",
        "-=",
        "use app::f;\n#[test]\nfn t() {\n    for (n, want) in [(4, 7), (5, 8)] {\n        if n > 0 { break; }\n        assert_eq!(f(n), want);\n    }\n}\n",
    ),
    (
        "moved limit, order asserted",
        "pub fn f(n: i32) -> i32 {\n    let k = n @ 3;\n    k + 1\n}\n",
        "+",
        "*",
        "use app::f;\n#[test]\nfn t() {\n    assert!(f(4) > 2);\n}\n",
    ),
];

fn is_credited(&(_, library, old, new, test): &Row) -> Result<bool, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-versions-apart-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let changed = library
        .lines()
        .position(|line| line.contains('@'))
        .ok_or("no line holds the change")?;
    let line = library.lines().nth(changed).unwrap_or_default();
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{at} +{at} @@\n-{}\n+{}\n",
        line.replace('@', old),
        line.replace('@', new),
        at = changed + 1,
    );
    let library = library.replace('@', new);
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
    for directory in ["src", "tests"] {
        std::fs::create_dir_all(scratch.0.join(directory)).map_err(|error| error.to_string())?;
    }
    for (relative, text) in [
        ("Cargo.toml", manifest),
        ("src/lib.rs", library.as_str()),
        ("tests/app.rs", test),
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
    if output.findings.is_empty() {
        return Err("no finding".to_string());
    }
    Ok(output
        .findings
        .iter()
        .any(|finding| finding.class == ExposureClass::Exposed))
}

fn rows_read_otherwise(rows: &[Row], credited: bool) -> Result<Vec<&'static str>, String> {
    let mut wrong = Vec::new();
    for row in rows {
        if is_credited(row).map_err(|error| format!("{}: {error}", row.0))? != credited {
            wrong.push(row.0);
        }
    }
    Ok(wrong)
}

#[test]
fn a_test_that_holds_on_one_version_alone_is_credited() -> Result<(), String> {
    assert_eq!(rows_read_otherwise(NOTICED, true)?, Vec::<&str>::new());
    Ok(())
}

#[test]
fn a_test_that_does_not_tell_the_versions_apart_is_not() -> Result<(), String> {
    assert_eq!(rows_read_otherwise(NOT_NOTICED, false)?, Vec::<&str>::new());
    Ok(())
}

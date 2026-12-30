//! `assert!(price(50) == 3)` fails exactly when `assert_eq!(price(50), 3)`
//! does, so a changed condition is judged alike under both (#21408,
//! RIPR-SPEC-0197 "Lone-equality pins"). The changed boundary is `n >= 50`,
//! now `n > 50`: only the input 50 separates the two versions.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str =
    "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n";

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the changed predicate of `price` when its one test holds
/// `body`, after the items `before`.
fn class_with(before: &str, body: &str) -> Result<ExposureClass, String> {
    class_of_edit(
        "pub fn price(n: i32) -> i32 {\n    if @@ {\n        2\n    } else {\n        3\n    }\n}\n",
        ("n >= 50", "n > 50"),
        &format!("use demo::price;\n{before}\n#[test]\nfn price_boundary() {{\n    {body}\n}}\n"),
    )
}

/// The class of the one changed predicate when the condition `@@` of `source`
/// goes from `old` to `new` and `tests/pin.rs` holds `test`.
fn class_of_edit(
    source: &str,
    (old, new): (&str, &str),
    test: &str,
) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-lone-equality-twin-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    // `create_dir` refuses a path that already exists, a symlink included,
    // so the fixture never writes through a directory it did not create.
    std::fs::create_dir(&root)
        .map_err(|error| format!("create fixture root {}: {error}", root.display()))?;
    let fixture = Fixture(root);
    let line = source
        .lines()
        .position(|line| line.contains("@@"))
        .ok_or("the source has no edited line")?;
    let text = source.lines().nth(line).ok_or("no edited line")?;
    let current = source.replace("@@", new);
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{at},1 +{at},1 @@\n-{}\n+{}\n",
        text.replace("@@", old),
        text.replace("@@", new),
        at = line + 1,
    );
    for (relative, text) in [
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", current.as_str()),
        ("tests/pin.rs", test),
        ("diff.patch", diff.as_str()),
    ] {
        let path = fixture.0.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("create {}: {error}", parent.display()))?;
        }
        std::fs::write(&path, text)
            .map_err(|error| format!("write {}: {error}", path.display()))?;
    }
    let output = check_workspace(CheckInput {
        root: fixture.0.clone(),
        diff_file: Some(fixture.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|error| format!("check fixture: {error}"))?;
    let mut classes = output
        .findings
        .iter()
        .filter(|finding| finding.probe.family == ProbeFamily::Predicate)
        .map(|finding| finding.class.clone());
    match (classes.next(), classes.next()) {
        (Some(class), None) => Ok(class),
        other => Err(format!("one predicate finding: {other:?}")),
    }
}

#[test]
fn a_lone_equality_is_credited_like_its_assert_eq_twin() -> Result<(), String> {
    for (asserted, twin) in [
        ("assert!(price(50) == 3);", "assert_eq!(price(50), 3);"),
        ("assert!(3 == price(50));", "assert_eq!(3, price(50));"),
        (
            "assert!(price(50) == 3, \"at the limit\");",
            "assert_eq!(price(50), 3, \"at the limit\");",
        ),
        (
            "let got = price(50);\n    assert!(got == 3);",
            "let got = price(50);\n    assert_eq!(got, 3);",
        ),
        (
            "for (n, want) in [(49, 3), (50, 3), (51, 2)] {\n        assert!(price(n) == want);\n    }",
            "for (n, want) in [(49, 3), (50, 3), (51, 2)] {\n        assert_eq!(price(n), want);\n    }",
        ),
    ] {
        assert_eq!(class_with("", twin)?, ExposureClass::Exposed, "{twin}");
        assert_eq!(
            class_with("", asserted)?,
            ExposureClass::Exposed,
            "{asserted}"
        );
    }
    Ok(())
}

/// `if got != 3 { return Err(..) }` in a test that returns a `Result`.
#[test]
fn a_terminal_error_guard_is_credited_like_its_twin() -> Result<(), String> {
    let guarded = |before: &str| {
        format!(
            "}}\n{before}\n#[test]\nfn price_guarded() -> Result<(), String> {{\n    let got = price(50);\n    if got != 3 {{\n        return Err(format!(\"got {{got}}\"));\n    }}\n    Ok(())\n}}\nfn end() {{"
        )
    };
    assert_eq!(class_with("", &guarded(""))?, ExposureClass::Exposed);
    // `Err` of the file is another function, so the guard may pass.
    let shadow = "fn Err(_: String) -> Result<(), String> {\n    Ok(())\n}";
    assert_ne!(class_with("", &guarded(shadow))?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_comparison_that_passes_on_both_versions_is_not_credited() -> Result<(), String> {
    for (before, body) in [
        // The input does not separate the versions.
        ("", "assert!(price(49) == 3);"),
        ("", "assert!(price(49) == 3);\n    assert!(price(51) == 2);"),
        // The boundary call is compared with itself, or its value dropped.
        ("", "assert!(price(50) == price(50));"),
        ("", "assert!(price(50) * 0 == 0);"),
        ("", "assert!(price(50) == 3 || price(49) == 3);"),
        // Another call holds the boundary value.
        ("", "let _ = price(50);\n    assert!(price(49) == 3);"),
        // A comparison that leaves nothing to fail.
        ("", "let _ = price(50) == 3;"),
        // The macro of that name checks nothing.
        (
            "macro_rules! assert {\n    ($($any:tt)*) => {};\n}",
            "assert!(price(50) == 3);",
        ),
    ] {
        assert_ne!(
            class_with(before, body)?,
            ExposureClass::Exposed,
            "{before} {body}"
        );
    }
    Ok(())
}

/// Where the condition is not read, `assert!(f(..) == v)` earns no more than
/// the relational check it is written as. Each test passes on both versions.
#[test]
fn an_unread_condition_does_not_raise_the_grade() -> Result<(), String> {
    for (parameters, old, new, call) in [
        (
            "x: f64, n: i32",
            "n > 50 && x > 0.5",
            "n >= 50 && x > 0.5",
            "f(0.1, 50)",
        ),
        (
            "i: i32, n: i32",
            "n > 50 && i.abs() > 2",
            "n >= 50 && i.abs() > 2",
            "f(1, 50)",
        ),
        (
            "i: i32, n: i32",
            "n == 50 && i.abs_diff(4) > 2",
            "n <= 50 && i.abs_diff(4) > 2",
            "f(2, 50)",
        ),
    ] {
        let class = class_of_edit(
            &format!(
                "pub fn f({parameters}) -> i32 {{\n    if @@ {{\n        1\n    }} else {{\n        2\n    }}\n}}\n"
            ),
            (old, new),
            &format!("use demo::f;\n#[test]\nfn holds() {{\n    assert!({call} == 2);\n}}\n"),
        )?;
        assert_eq!(class, ExposureClass::WeaklyExposed, "{old} to {new}");
    }
    Ok(())
}

/// A test that expects what the old branch returns fails when the new one
/// returns another value. It passes when both return one value, and that is
/// not known where the new one is computed.
#[test]
fn a_test_that_expects_the_old_branch_notices_another_value() -> Result<(), String> {
    const TYPES: &str = "#[derive(Debug, PartialEq)]\npub enum Kind {\n    Small,\n    Large,\n}\npub struct Point {\n    pub ok: bool,\n    pub a: i32,\n}\n";
    const AT_LIMIT: (&str, &str) = ("n > 50 && p.ok", "n >= 50 && p.ok");
    let class = |signature: &str,
                 (taken, passed): (&str, &str),
                 edit: (&str, &str),
                 assertion: &str| {
        class_of_edit(
            &format!(
                "{TYPES}pub fn f({signature} {{\n    if @@ {{\n        {taken}\n    }}{passed}\n}}\n"
            ),
            edit,
            &format!(
                "use demo::{{Kind, Point, f}};\n#[test]\nfn holds() {{\n    let _ = (Kind::Small, Point {{ ok: true, a: 1 }});\n    {assertion}\n}}\n"
            ),
        )
    };
    for (signature, branches, edit, assertion) in [
        (
            "b: bool, n: i32) -> i32",
            ("1", " else { 2 }"),
            ("n == 50 && b", "n == 50 && !b"),
            "assert_eq!(f(true, 50), 1);",
        ),
        (
            "p: &Point, n: i32) -> Result<i32, &'static str>",
            ("Ok(3)", " else { Err(\"no\") }"),
            ("n > 50 || !p.ok", "n == 50 || !p.ok"),
            "assert_eq!(f(&Point { ok: true, a: 1 }, 50), Err(\"no\"));",
        ),
        (
            "v: &[i32], n: i32) -> i32",
            ("1", " else { 2 }"),
            ("n > 50 || v.is_empty()", "n <= 50 || v.is_empty()"),
            "assert_eq!(f(&[1], 50), 2);",
        ),
        (
            "p: &Point, n: i32) -> Kind",
            ("return Kind::Small;", "\n    Kind::Large"),
            AT_LIMIT,
            "assert_eq!(f(&Point { ok: true, a: 1 }, 50), Kind::Large);",
        ),
        (
            "p: &Point, n: i32) -> Option<i32>",
            ("return None;", "\n    Some(4)"),
            AT_LIMIT,
            "assert_eq!(f(&Point { ok: true, a: 1 }, 50), Some(4));",
        ),
    ] {
        assert_eq!(
            class(signature, branches, edit, assertion)?,
            ExposureClass::Exposed,
            "{edit:?} {assertion}"
        );
    }
    for branches in [
        // Both branches return the expected value.
        ("return Some(4);", "\n    Some(4)"),
        // The new branch computes it.
        ("Some(p.a + 3)", " else { Some(4) }"),
    ] {
        let class = class(
            "p: &Point, n: i32) -> Option<i32>",
            branches,
            AT_LIMIT,
            "assert_eq!(f(&Point { ok: true, a: 1 }, 50), Some(4));",
        )?;
        assert_ne!(class, ExposureClass::Exposed, "{branches:?}");
    }
    Ok(())
}

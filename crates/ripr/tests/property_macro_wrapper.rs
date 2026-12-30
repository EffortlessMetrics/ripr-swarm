//! #21352: ripr can't read a test behind a file's own wrapper around
//! `quickcheck!`, so the finding is `static_unknown`, as with the macro itself.
use ripr::domain::StaticLimitKind;
use ripr::{CheckInput, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

/// The findings on the changed condition of `library`.
fn check(name: &str, library: &str, test: &str) -> Result<Vec<Finding>, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("property_macro_wrapper")
        .join(name);
    let line = library
        .lines()
        .position(|line| line.contains(" > 3"))
        .ok_or("no changed line")?;
    let new = library.lines().nth(line).ok_or("no changed line")?;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{at},1 +{at},1 @@\n-{old}\n+{new}\n",
        at = line + 1,
        old = new.replace("> 3", "> 2"),
    );
    for (path, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
        ),
        ("src/lib.rs", library),
        ("tests/values.rs", test),
        ("diff.patch", diff.as_str()),
    ] {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().ok_or("no parent")?).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| e.to_string())?;
    }
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    if report.findings.is_empty() {
        return Err(format!("{name}: no finding on the changed line"));
    }
    Ok(report.findings)
}

const SCALE: &str = "pub fn large(x: i32) -> bool {\n    x > 3\n}\n";

/// A wrapper is as opaque as the macro it wraps, but only where it hands its
/// input on.
fn check_wrappers(table: &str, cases: &str) -> Result<(), String> {
    for (at, case) in cases.split("\n\n").enumerate() {
        let (expected, test) = case.split_once('\n').ok_or("no test")?;
        // `PROPERTY` holds a call of the changed function.
        let test = test
            .replace("PASSES", "($($c:tt)*) => { quickcheck! { $($c)* } };")
            .replace(
                "PROPERTY",
                "fn p(x: i32) -> bool { subject::large(x) == (x > 3) }",
            );
        let findings = check(&format!("{table}_{at}"), SCALE, &test)?;
        let expected = match expected {
            "// opaque" => (
                "static_unknown",
                Some(StaticLimitKind::RustMacroReachUnresolved),
            ),
            _ => ("no_static_path", None),
        };
        for finding in &findings {
            let found = (finding.class.as_str(), finding.static_limit_kind);
            assert_eq!(found, expected, "{test}");
        }
    }
    Ok(())
}

/// The second case is shaped like indexmap's `quickcheck_limit!`.
#[test]
fn the_arm_that_runs_must_hand_its_input_to_the_property_macro() -> Result<(), String> {
    check_wrappers(
        "arm",
        r#"// opaque
macro_rules! limited { PASSES }
limited! { PROPERTY }

// opaque
macro_rules! limited {
    (@as_items $($i:item)*) => ($($i)*);
    { $(fn $n:ident($a:ident: $t:ty) -> $r:ty { $($code:tt)* })* } => (
        quickcheck::quickcheck! { $(#[test] fn $n() { fn run($a: $t) -> $r { $($code)* } })* }
    )
}
limited! { PROPERTY }

// opaque
macro_rules! limited { (skip $($c:tt)*) => {}; (qc $($c:tt)*) => { quickcheck! { $($c)* } }; }
limited! { qc PROPERTY }

// not
macro_rules! limited { (skip $($c:tt)*) => {}; (qc $($c:tt)*) => { quickcheck! { $($c)* } }; }
limited! { skip PROPERTY }

// not
macro_rules! limited { ($($c:tt)*) => { quickcheck! { fn other(x: i32) -> bool { x == x } } }; }
limited! { PROPERTY }

// not
macro_rules! limited { (quickcheck! $($c:tt)*) => {}; }
limited! { quickcheck! PROPERTY }

// not
macro_rules! limited { (fn $n:ident $($c:tt)*) => {}; PASSES }
limited! { PROPERTY }"#,
    )
}

#[test]
fn the_definition_in_scope_at_the_call_decides() -> Result<(), String> {
    check_wrappers(
        "scope",
        r#"// not
macro_rules! limited { PASSES }
macro_rules! limited { ($($c:tt)*) => {}; }
limited! { PROPERTY }

// not
macro_rules! limited { ($($c:tt)*) => {}; }
limited! { PROPERTY }
macro_rules! limited { PASSES }

// not
macro_rules! limited { ($($c:tt)*) => {}; }
mod inner { macro_rules! limited { PASSES } }
limited! { PROPERTY }

// opaque
#[macro_use]
mod inner { macro_rules! limited { PASSES } }
limited! { PROPERTY }

// opaque
macro_rules! limited { PASSES }
mod inner { limited! { PROPERTY } }

// not
macro_rules! limited { ($($c:tt)*) => {}; }
#[cfg(feature = "off")]
macro_rules! limited { PASSES }
limited! { PROPERTY }"#,
    )
}

/// What the wrapper drops, or only quotes, cannot run the changed function.
#[test]
fn input_the_property_macro_may_never_run_is_no_witness() -> Result<(), String> {
    check_wrappers(
        "dropped",
        r#"// not
macro_rules! limited { ($skip:ident; $($c:tt)*) => { quickcheck! { $($c)* } }; }
limited! { large; fn p(x: i32) -> bool { x == x } }

// not
macro_rules! limited { ($skip:path; $($c:tt)*) => { quickcheck! { $($c)* } }; }
limited! { subject::large; fn p(x: i32) -> bool { x == x } }

// not
macro_rules! limited { ($skip:ty; $($c:tt)*) => { quickcheck! { $($c)* } }; }
limited! { large; fn p(x: i32) -> bool { x == x } }

// opaque
macro_rules! limited { ($run:path; $($c:tt)*) => { quickcheck! { fn q(x: i32) -> bool { $run(x) == (x > 3) } $($c)* } }; }
limited! { subject::large; fn p(x: i32) -> bool { x == x } }

// not
macro_rules! limited { ($($c:tt)*) => { const _: &str = stringify!(quickcheck! { $($c)* }); }; }
limited! { PROPERTY }

// not
macro_rules! limited { ($($c:tt)*) => { const _: &str = concat!("a", stringify!({ quickcheck! { $($c)* } })); }; }
limited! { PROPERTY }

// not
macro_rules! none { ($($c:tt)*) => {}; }
macro_rules! limited { ($($c:tt)*) => { none! { quickcheck! { $($c)* } } }; }
limited! { PROPERTY }

// not
macro_rules! limited { ($($c:tt)*) => { macro_rules! later { () => { quickcheck! { $($c)* } }; } }; }
limited! { PROPERTY }

// not
macro_rules! limited { ($($c:tt)*) => { #[cfg(windows)] quickcheck! { $($c)* } }; }
limited! { PROPERTY }

// not
macro_rules! limited { ($($c:tt)*) => { #[cfg(windows)] mod inner { quickcheck! { $($c)* } } }; }
limited! { PROPERTY }

// not
macro_rules! limited { PASSES }
#[cfg(windows)]
mod inner { limited! { PROPERTY } }

// opaque
macro_rules! limited { PASSES }
#[cfg(test)]
mod inner { #[allow(unused)] limited! { PROPERTY } }

// opaque
macro_rules! limited { ($($c:tt)*) => { mod inner { quickcheck! { $($c)* } } }; }
limited! { PROPERTY }"#,
    )
}

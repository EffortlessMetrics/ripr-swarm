//! A function may return early behind a condition the build fixes
//! (`if cfg!(debug_assertions) { return .. }`, `if TURBO { return .. }`).
//! The changed comparison below it then runs for no test, or RIPR cannot
//! tell whether it runs, so a test on both sides of the boundary is no
//! evidence about it (#21481).
//!
//! A crate holds one function per row; one diff changes every boundary.
//! The two versions of a `Hidden` row behave alike under `cargo test`.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir();
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        let path = root.join(format!(
            "ripr-build-fixed-return-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }

    fn write(&self, relative: &str, content: &str) -> Result<(), String> {
        let target = self.0.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, content).map_err(|error| error.to_string())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Expect {
    /// The changed line runs, and the test tells the versions apart.
    Credited,
    /// The changed line does not run, or RIPR cannot tell.
    Hidden,
}
use Expect::{Credited, Hidden};

/// Function name, the lines above the changed comparison, the lines below it.
type Row = (&'static str, &'static str, &'static str, Expect);

const ROWS: &[Row] = &[
    ("plain", "", "", Credited),
    (
        "debug",
        "if cfg!(debug_assertions) { return n == 3; }",
        "",
        Hidden,
    ),
    (
        "release",
        "if cfg!(not(debug_assertions)) { return n == 3; }",
        "",
        Credited,
    ),
    (
        "by_feature",
        "if cfg!(feature = \"fast\") { return n == 3; }",
        "",
        Hidden,
    ),
    (
        "platform",
        "if cfg!(any(unix, windows)) { return n == 3; }",
        "",
        Hidden,
    ),
    (
        "unit_test",
        "if cfg!(test) { return n == 3; }",
        "",
        Credited,
    ),
    (
        "not_unit_test",
        "if cfg!(not(test)) { return n == 3; }",
        "",
        Hidden,
    ),
    (
        "no_options",
        "if cfg!(any()) { return n == 3; }",
        "",
        Credited,
    ),
    ("miri", "if cfg!(miri) { return n == 3; }", "", Credited),
    (
        "negated",
        "if !cfg!(debug_assertions) { return n == 3; }",
        "",
        Credited,
    ),
    (
        "both",
        "if cfg!(debug_assertions) && n < 9 { return n == 3; }",
        "",
        Hidden,
    ),
    (
        "both_far",
        "if cfg!(debug_assertions) && n > 9 { return n == 30; }",
        "",
        Credited,
    ),
    (
        "either",
        "if n > 9 || cfg!(debug_assertions) { return n == 3; }",
        "",
        Hidden,
    ),
    (
        "no_return",
        "if cfg!(debug_assertions) { check(n); }",
        "",
        Credited,
    ),
    ("flag_on", "if ON { return n == 3; }", "", Hidden),
    ("flag_off", "if OFF { return n == 3; }", "", Credited),
    ("flag_built", "if BUILT { return n == 3; }", "", Hidden),
    ("inside_off", "if cfg!(miri) {", "} else { n == 3 }", Hidden),
    (
        "inside_on",
        "if cfg!(debug_assertions) {",
        "} else { n == 3 }",
        Credited,
    ),
    (
        "in_else",
        "if cfg!(debug_assertions) { n == 3 } else {",
        "}",
        Hidden,
    ),
    (
        "core_path",
        "if core::cfg!(debug_assertions) { return n == 3; }",
        "",
        Hidden,
    ),
    (
        "std_path",
        "if ::std::cfg!(debug_assertions) { return n == 3; }",
        "",
        Hidden,
    ),
    (
        "in_braces",
        "if cfg!{debug_assertions} { return n == 3; }",
        "",
        Hidden,
    ),
    (
        "in_brackets",
        "if cfg![debug_assertions] { return n == 3; }",
        "",
        Hidden,
    ),
    (
        "core_path_off",
        "if core::cfg!(not(debug_assertions)) { return n == 3; }",
        "",
        Credited,
    ),
    (
        "looped",
        "while cfg!(debug_assertions) { return n == 3; }",
        "",
        Hidden,
    ),
    (
        "looped_off",
        "while cfg!(miri) { return n == 3; }",
        "",
        Credited,
    ),
    (
        "looped_feature",
        "while cfg!(feature = \"fast\") { return n == 3; }",
        "",
        Hidden,
    ),
    (
        "flag_imported",
        "if IMPORTED { return n == 3; }",
        "",
        Credited,
    ),
    ("flag_static", "if PLAIN { return n == 3; }", "", Credited),
    (
        "flag_static_here",
        "static ON: bool = false; if ON { return n == 3; }",
        "",
        Credited,
    ),
    (
        "flag_const_here",
        "const HERE: bool = true; if HERE { return n == 3; }",
        "",
        Hidden,
    ),
];

const HEAD: &str = "\
const ON: bool = true;
const OFF: bool = false;
const BUILT: bool = cfg!(debug_assertions);
fn check(_n: i32) {}

// Names that belong to more than one item.
use set_a::IMPORTED;
mod set_a { pub static IMPORTED: bool = false; }
mod set_b { pub const IMPORTED: bool = true; pub const ON: bool = false; }
static PLAIN: bool = false;
pub struct Plan;
impl Plan { pub const PLAIN: bool = true; }
";

/// `src/lib.rs`, the diff that changes every `n < 3` to `n <= 3`, the tests,
/// and each row's changed line.
fn crate_files(rows: &[Row]) -> (String, String, String, Vec<usize>) {
    let mut lib = HEAD.to_string();
    let mut tests = String::new();
    let mut lines = Vec::new();
    let mut hunks = String::new();
    for (name, above, below, _) in rows {
        lib.push_str(&format!(
            "\npub fn {name}(n: i32) -> bool {{\n    {above}\n"
        ));
        let line = lib.lines().count() + 1;
        lib.push_str(&format!("    n <= 3\n    {below}\n}}\n"));
        hunks.push_str(&format!(
            "@@ -{line},1 +{line},1 @@\n-    n < 3\n+    n <= 3\n"
        ));
        lines.push(line);
        tests.push_str(&format!(
            "#[test]\nfn {name}_limits() {{\n    assert_eq!(demo::{name}(3), true);\n    assert_eq!(demo::{name}(4), false);\n}}\n\n"
        ));
    }
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n{hunks}"
    );
    (lib, diff, tests, lines)
}

const MANIFEST: &str = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[features]\ndefault = [\"fast\"]\nfast = []\n";

/// Each row's `(classification, whole finding)` for its predicate.
fn classes(unit_tests: bool) -> Result<Vec<(String, String)>, String> {
    classes_with(unit_tests, "", "")
}

/// [`classes`] with `profile` added to the manifest and `config` as the
/// crate's `.cargo/config.toml`.
fn classes_with(
    unit_tests: bool,
    profile: &str,
    config: &str,
) -> Result<Vec<(String, String)>, String> {
    let mut all = Vec::new();
    // Two crates, because one report leaves out findings past its byte budget.
    for rows in ROWS.chunks(ROWS.len().div_ceil(2)) {
        all.extend(crate_classes(rows, unit_tests, profile, config)?);
    }
    Ok(all)
}

fn crate_classes(
    rows: &[Row],
    unit_tests: bool,
    profile: &str,
    config: &str,
) -> Result<Vec<(String, String)>, String> {
    let scratch = Scratch::create()?;
    let (lib, diff, tests, lines) = crate_files(rows);
    scratch.write("Cargo.toml", &format!("{MANIFEST}\n{profile}"))?;
    if !config.is_empty() {
        scratch.write(".cargo/config.toml", config)?;
    }
    if unit_tests {
        let tests = tests.replace("demo::", "super::");
        scratch.write(
            "src/lib.rs",
            &format!("{lib}\n#[cfg(test)]\nmod tests {{\nuse super::ON;\n{tests}}}\n"),
        )?;
    } else {
        scratch.write("src/lib.rs", &lib)?;
        scratch.write("tests/limits.rs", &tests)?;
    }
    scratch.write("change.diff", &diff)?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    let findings = json["findings"].as_array().ok_or("missing findings")?;
    lines
        .iter()
        .map(|line| {
            findings
                .iter()
                .find(|finding| {
                    finding["probe"]["family"] == "predicate"
                        && finding["probe"]["line"] == *line
                        && finding["probe"]["expression"] == "n <= 3"
                })
                .and_then(|finding| {
                    let class = finding["classification"].as_str()?;
                    Some((class.to_string(), finding.to_string()))
                })
                .ok_or_else(|| format!("no predicate finding on line {line}"))
        })
        .collect()
}

fn mismatches(
    unit_tests: bool,
    wanted_for: impl Fn(&str, Expect) -> Expect,
) -> Result<Vec<String>, String> {
    Ok(ROWS
        .iter()
        .zip(classes(unit_tests)?)
        .filter_map(|((name, _, _, expected), (class, _))| {
            let wanted = wanted_for(name, *expected);
            let credited = class == "exposed";
            (credited != (wanted == Credited))
                .then(|| format!("{name}: {class}, wanted {wanted:?}"))
        })
        .collect())
}

#[test]
fn an_integration_test_is_credited_only_where_the_changed_line_runs() -> Result<(), String> {
    assert_eq!(
        mismatches(false, |_, expected| expected)?,
        Vec::<String>::new()
    );
    Ok(())
}

/// Beside the owner, `cfg!(test)` is on.
#[test]
fn a_unit_test_reads_the_test_option_the_other_way() -> Result<(), String> {
    let wanted_for = |name: &str, expected| match name {
        "unit_test" => Hidden,
        "not_unit_test" => Credited,
        _ => expected,
    };
    assert_eq!(mismatches(true, wanted_for)?, Vec::<String>::new());
    Ok(())
}

#[test]
fn an_open_option_is_named_as_the_reason() -> Result<(), String> {
    let findings = classes(false)?;
    for ((name, ..), (_, finding)) in ROWS.iter().zip(&findings) {
        assert_eq!(
            finding.contains("depends on how the crate is built"),
            matches!(*name, "by_feature" | "platform" | "looped_feature"),
            "{name}: {finding}"
        );
    }
    Ok(())
}

/// A manifest or a Cargo configuration may turn `debug_assertions` off for
/// the test build. Neither side of such a guard is certain then.
#[test]
fn a_changed_test_profile_leaves_the_option_open() -> Result<(), String> {
    let off = "debug-assertions = false";
    for (profile, config) in [
        (format!("[profile.test]\n{off}"), String::new()),
        (format!("[profile.dev]\n{off}"), String::new()),
        (format!("[profile.dev.package.demo]\n{off}"), String::new()),
        (String::new(), format!("[profile.test]\n{off}")),
        (
            String::new(),
            "[build]\nrustflags = [\"-Cdebug-assertions=off\"]".to_string(),
        ),
    ] {
        let findings = classes_with(false, &profile, &config)?;
        for ((name, ..), (class, finding)) in ROWS.iter().zip(&findings) {
            if matches!(*name, "debug" | "release" | "negated" | "flag_built") {
                assert_ne!(class, "exposed", "{name} under {profile}{config}");
                assert!(
                    finding.contains("depends on how the crate is built"),
                    "{name} under {profile}{config}: {finding}"
                );
            }
        }
    }
    Ok(())
}

/// A setting that repeats the default, or one for another profile or
/// option, changes nothing.
#[test]
fn a_test_profile_that_keeps_the_option_reads_as_the_default() -> Result<(), String> {
    let default = classes(false)?;
    for profile in [
        "[profile.test]\ndebug-assertions = true",
        "[profile.test]\noverflow-checks = false",
        "[profile.release]\ndebug-assertions = false",
    ] {
        for ((name, ..), (now, before)) in ROWS
            .iter()
            .zip(classes_with(false, profile, "")?.iter().zip(&default))
        {
            assert_eq!(now.0, before.0, "{name} under {profile}");
        }
    }
    Ok(())
}

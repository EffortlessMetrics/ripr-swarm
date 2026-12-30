//! #21839, #21910: at the limit of a clamp both sides give the same result, so
//! ripr neither asks for a test there nor credits one.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

static FIXTURE_COUNTER: AtomicU64 = AtomicU64::new(0);

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write(root: &Path, path: &str, text: &str) -> Result<(), String> {
    let path = root.join(path);
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    }
    std::fs::write(&path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

fn ripr(root: &Path, args: &[&str]) -> Result<(String, String), String> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(args)
        .args(["--root", "."])
        .current_dir(root)
        .output()
        .map_err(|error| format!("spawn ripr {args:?}: {error}"))?;
    Ok((
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

/// A repository whose last commit changes `path` from `old` to `new`.
fn changed(files: &[(&str, &str)], path: &str, old: &str, new: &str) -> Result<Fixture, String> {
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-clamp-limit-{}-{}",
        std::process::id(),
        FIXTURE_COUNTER.fetch_add(1, Ordering::Relaxed)
    )));
    let root = fixture.0.as_path();
    for (name, text) in files {
        write(root, name, text)?;
    }
    write(root, path, old)?;
    fixture_git_ok(root, &["init", "-q", "--initial-branch=main"])?;
    for (key, value) in [
        ("user.email", "clamp@t.st"),
        ("user.name", "clamp"),
        ("core.autocrlf", "false"),
        ("commit.gpgsign", "false"),
    ] {
        fixture_git_ok(root, &["config", key, value])?;
    }
    fixture_git_ok(root, &["add", "-A"])?;
    fixture_git_ok(root, &["commit", "-q", "-m", "base"])?;
    write(root, path, new)?;
    fixture_git_ok(root, &["commit", "-qam", "change"])?;
    Ok(fixture)
}

/// The class `ripr check` gives the comparison `expression`.
fn class_of(root: &Path, expression: &str) -> Result<String, String> {
    let (stdout, stderr) = ripr(
        root,
        &["check", "--base", "HEAD~1", "--quiet", "--format", "json"],
    )?;
    let report: serde_json::Value = serde_json::from_str(&stdout)
        .map_err(|error| format!("check JSON: {error}\n{stdout}\n{stderr}"))?;
    report["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|finding| {
            finding["probe"]["expression"]
                .as_str()
                .is_some_and(|text| text.trim() == expression)
        })
        .and_then(|finding| finding["classification"].as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("no finding for `{expression}`: {stdout}"))
}

const CARGO_TOML: &str = "[package]\nname = \"m\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
const RUST_OLD: &str = "pub fn width(min: usize) -> usize {\n    min\n}\n";

/// The class of `min > 20` and what `ripr repair` prints, for a guard that
/// returns `value` and a test at `input`.
fn rust_case(value: usize, input: usize) -> Result<(String, String), String> {
    let tests = format!(
        "#[test]\nfn small() {{\n    assert_eq!(m::width(2), 2);\n}}\n\n#[test]\nfn other() {{\n    assert_eq!(m::width({input}), {input});\n}}\n"
    );
    let new = format!(
        "pub fn width(min: usize) -> usize {{\n    if min > 20 {{\n        return {value};\n    }}\n    min\n}}\n"
    );
    let fixture = changed(
        &[
            (".gitignore", "/target\nCargo.lock\n"),
            ("Cargo.toml", CARGO_TOML),
            ("tests/t.rs", &tests),
        ],
        "src/lib.rs",
        RUST_OLD,
        &new,
    )?;
    let class = class_of(&fixture.0, "min > 20")?;
    let (stdout, stderr) = ripr(&fixture.0, &["repair"])?;
    Ok((class, format!("{stdout}{stderr}")))
}

#[test]
fn a_rust_clamp_asks_for_no_test_at_its_limit_and_credits_none() -> Result<(), String> {
    for input in [3, 20] {
        let (class, repair) = rust_case(20, input)?;
        assert_eq!(class, "infection_unknown", "a test at {input}");
        assert!(!repair.contains("equality boundary"), "{input}: {repair}");
    }
    // Controls: a guard that returns something else is on its boundary at 20.
    let (class, repair) = rust_case(7, 3)?;
    assert_eq!(class, "weakly_exposed");
    assert!(repair.contains("20 (equality boundary)"), "{repair}");
    let (class, _) = rust_case(7, 20)?;
    assert_eq!(class, "exposed");
    Ok(())
}

#[test]
fn a_python_clamp_starts_no_repair_at_its_limit() -> Result<(), String> {
    let gap = "gap:python:m.py:clamp:predicate_boundary:predicate:n>top";
    for (value, clamp) in [("top", true), ("0", false)] {
        let new =
            format!("def clamp(n, top):\n    if n > top:\n        return {value}\n    return n\n");
        for (test, at_the_limit) in [
            ("    assert clamp(4, 5) == 4\n", false),
            (
                "    assert clamp(4, 5) == 4\n    assert clamp(5, 5) == 5\n",
                true,
            ),
        ] {
            let fixture = changed(
                &[
                    (
                        "pyproject.toml",
                        "[tool.pytest.ini_options]\npythonpath = [\".\"]\n",
                    ),
                    (
                        "test_m.py",
                        &format!("from m import clamp\n\n\ndef test_clamp():\n{test}"),
                    ),
                ],
                "m.py",
                "def clamp(n, top):\n    return n\n",
                &new,
            )?;
            let class = class_of(&fixture.0, "if n > top:")?;
            // Neither test passes a value past `top`, the only one the edit
            // answers differently.
            assert_eq!(class, "weakly_exposed", "{new}{test}");
            if at_the_limit {
                continue;
            }
            let (stdout, stderr) = ripr(
                &fixture.0,
                &[
                    "agent", "repair", "--gap-id", gap, "--base", "HEAD~1", "--phase", "before",
                ],
            )?;
            let started = format!("{stdout}{stderr}");
            // `n == top` returns the same value before and after the edit.
            assert!(
                !started.contains("missing discriminator: n == top"),
                "{new}{started}"
            );
            assert!(
                clamp || started.contains("missing discriminator: n > top"),
                "{new}{started}"
            );
        }
    }
    Ok(())
}

/// The old comparison, the new one, the tested inputs, the class, and the
/// input asked for.
type Edit = (
    &'static str,
    &'static str,
    &'static [u32],
    &'static str,
    Option<&'static str>,
);

/// Limit edits of `if n > 20 { return 20; } n`.
const EDITS: [Edit; 9] = [
    ("n > 10", "n > 20", &[15], "exposed", None),
    ("n > 10", "n > 20", &[20, 15], "exposed", None),
    ("n > 30", "n > 20", &[25], "exposed", None),
    ("n < 20", "n > 20", &[20, 25], "exposed", None),
    // A real gap: no test lies where the two versions differ.
    ("n > 10", "n > 20", &[20], "weakly_exposed", Some("n == 1")),
    (
        "n > 10",
        "n > 20",
        &[10, 99],
        "weakly_exposed",
        Some("n == 1"),
    ),
    ("n > 30", "n > 20", &[20], "weakly_exposed", Some("n == 30")),
    ("n < 20", "n > 20", &[20], "weakly_exposed", Some("n == 21")),
    // Nothing tells these two versions apart.
    ("n > 20", "n >= 20", &[20, 25], "infection_unknown", None),
];

/// The class of the changed comparison and the inputs it asks for.
fn reading(root: &Path, expression: &str) -> Result<(String, Vec<String>), String> {
    let (stdout, _) = ripr(
        root,
        &["check", "--base", "HEAD~1", "--quiet", "--format", "json"],
    )?;
    let report: serde_json::Value =
        serde_json::from_str(&stdout).map_err(|error| format!("check JSON: {error}\n{stdout}"))?;
    let asked = report["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|finding| finding["activation"]["missing_discriminators"].as_array())
        .flatten()
        .filter_map(|missing| missing["value"].as_str().map(str::to_string))
        .collect();
    Ok((class_of(root, expression)?, asked))
}

fn assert_asked(asked: &[String], wanted: Option<&str>, case: &str) {
    match wanted {
        Some(wanted) => assert!(
            asked.iter().any(|value| value.starts_with(wanted)),
            "{case}: {asked:?}"
        ),
        None => assert!(asked.is_empty(), "{case}: {asked:?}"),
    }
}

#[test]
fn a_moved_rust_limit_is_read_between_the_two_limits() -> Result<(), String> {
    for (old, new, inputs, class, wanted) in EDITS {
        let owner = |condition: &str| {
            format!(
                "pub fn cap(n: u32) -> u32 {{\n    if {condition} {{\n        return 20;\n    }}\n    n\n}}\n"
            )
        };
        let tests: String = inputs
            .iter()
            .map(|input| {
                let value = if *input > 20 { 20 } else { *input };
                format!("#[test]\nfn at_{input}() {{\n    assert_eq!(cap({input}), {value});\n}}\n")
            })
            .collect();
        let fixture = changed(
            &[
                (".gitignore", "/target\nCargo.lock\n"),
                ("Cargo.toml", CARGO_TOML),
                ("tests/t.rs", &format!("use m::cap;\n\n{tests}")),
            ],
            "src/lib.rs",
            &owner(old),
            &owner(new),
        )?;
        let case = format!("{old} -> {new} at {inputs:?}");
        let (found, asked) = reading(&fixture.0, new)?;
        assert_eq!(found, class, "{case}");
        assert_asked(&asked, wanted, &case);
    }
    Ok(())
}

#[test]
fn a_moved_python_limit_is_read_between_the_two_limits() -> Result<(), String> {
    for clamp in ["return 20", "n = 20"] {
        for (old, new, inputs, class, wanted) in EDITS {
            // Python does not yet read a turned-round operator past the limit.
            if old == "n < 20" || old == "n > 20" {
                continue;
            }
            let owner = |condition: &str| {
                format!("def cap(n):\n    if {condition}:\n        {clamp}\n    return n\n")
            };
            let tests: String = inputs
                .iter()
                .map(|input| {
                    let value = if *input > 20 { 20 } else { *input };
                    format!("    assert cap({input}) == {value}\n")
                })
                .collect();
            let fixture = changed(
                &[
                    (
                        "pyproject.toml",
                        "[tool.pytest.ini_options]\npythonpath = [\".\"]\n",
                    ),
                    (
                        "test_m.py",
                        &format!("from m import cap\n\n\ndef test_cap():\n{tests}"),
                    ),
                ],
                "m.py",
                &owner(old),
                &owner(new),
            )?;
            let case = format!("{clamp}: {old} -> {new} at {inputs:?}");
            let (found, asked) = reading(&fixture.0, &format!("if {new}:"))?;
            assert_eq!(found, class, "{case}");
            assert_asked(&asked, wanted, &case);
        }
    }
    Ok(())
}

/// #6694: exact tests past the limit on both sides keep the credit of an edit
/// that only turns the comparison round or respells it, through a wrapper too.
#[test]
fn a_turned_or_respelled_rust_clamp_keeps_the_credit_of_tests_on_both_sides() -> Result<(), String>
{
    let owner = |condition: &str| {
        format!(
            "fn low<T: PartialOrd + Copy>(v: T, cap: T) -> T {{\n    if {condition} {{\n        cap\n    }} else {{\n        v\n    }}\n}}\n\npub fn low_ten(v: u32) -> u32 {{\n    low(v, 10)\n}}\n"
        )
    };
    for (old, new, inputs, class) in [
        ("v > cap", "cap < v", "11 10 3", "exposed"),
        ("v < cap", "v > cap", "11 10 3", "exposed"),
        // One side of the limit is not tested.
        ("v > cap", "cap < v", "11 10", "infection_unknown"),
        // Only the limit tells `>` from `>=`, and both sides agree there.
        ("v > cap", "v >= cap", "11 10 3", "infection_unknown"),
    ] {
        let tests: String = inputs
            .split(' ')
            .map(|input| {
                let value = if input == "11" { "10" } else { input };
                format!("    assert_eq!(low_ten({input}), {value});\n")
            })
            .collect();
        let fixture = changed(
            &[
                (".gitignore", "/target\nCargo.lock\n"),
                ("Cargo.toml", CARGO_TOML),
                (
                    "tests/t.rs",
                    &format!("use m::low_ten;\n\n#[test]\nfn t() {{\n{tests}}}\n"),
                ),
            ],
            "src/lib.rs",
            &owner(old),
            &owner(new),
        )?;
        let found = class_of(&fixture.0, new)?;
        assert_eq!(found, class, "{old} -> {new} at {inputs}");
    }
    Ok(())
}

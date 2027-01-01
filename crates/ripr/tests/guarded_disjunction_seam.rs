//! #20231: the whole-repo seam reading behind `ripr repair` credited a
//! boundary row for `price >= 100` inside `if flag || price >= 100` even
//! when the row passed `flag = true`, which takes the branch whatever the
//! comparison says. `ripr check` already withholds there (#20206); the seam
//! reading now applies the same rule, in either direction of the boundary
//! because a seam has no old operator.
//!
//! The rule only withholds, and only where every call of the owner is read
//! in full; any other shape keeps the seam reading it had.
//!
//! Static evidence only: no case here claims a runtime mutation outcome.

use ripr::app::repo_seam_inventory_input;
use ripr::{CheckInput, Mode, OutputFormat, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-guarded-disjunction-seam-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // The guard owns only a directory this call created, and owns it
        // before anything is written inside.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        std::fs::create_dir(scratch.0.join("src")).map_err(|error| error.to_string())?;
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const OWNER: &str = "pub fn even(x: u32) -> bool {\n    x % 2 == 0\n}\n\npub fn cut(price: u32, flag: bool) -> u32 {\n    if COND {\n        1\n    } else {\n        2\n    }\n}\n";

// The seam reading has no diff, so these tests build the whole-repo inventory
// input directly: a scratch crate need not sit inside a Git work tree.

/// The grip class of the seam whose expression is `comparison`, in a crate
/// whose owner condition is `condition` and whose one test runs `test_body`.
fn seam_grip(condition: &str, comparison: &str, test_body: &str) -> Result<String, String> {
    let scratch = Scratch::create()?;
    let manifest =
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
    std::fs::write(scratch.0.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(
        scratch.0.join("src/lib.rs"),
        OWNER.replace("COND", condition),
    )
    .map_err(|error| error.to_string())?;
    std::fs::create_dir(scratch.0.join("tests")).map_err(|error| error.to_string())?;
    std::fs::write(
        scratch.0.join("tests/t.rs"),
        format!("#[test]\nfn t() {{\n    {test_body}\n}}\n"),
    )
    .map_err(|error| error.to_string())?;
    let report = repo_seam_inventory_input(CheckInput {
        root: scratch.0.clone(),
        mode: Mode::Draft,
        format: OutputFormat::RepoExposureJson,
        ..CheckInput::default()
    });
    let json: Value =
        serde_json::from_str(&render_check(&report, &OutputFormat::RepoExposureJson)?)
            .map_err(|error| error.to_string())?;
    json["seams"]
        .as_array()
        .ok_or("missing seams")?
        .iter()
        .find(|seam| seam["expression"] == comparison)
        .and_then(|seam| seam["grip_class"].as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("no seam `{comparison}`: {json}"))
}

/// `(condition, comparison seam, test body)`.
type Case = (&'static str, &'static str, &'static str);

fn expect_grip(cases: &[Case], expected: &str) -> Result<(), String> {
    for (condition, comparison, test_body) in cases {
        let grip = seam_grip(condition, comparison, test_body)?;
        if grip != expected {
            return Err(format!(
                "expected {expected} for `{comparison}` in `{condition}` with `{test_body}`, found {grip}"
            ));
        }
    }
    Ok(())
}

#[test]
fn a_boundary_row_whose_value_is_let_bound_does_not_grip_the_seam() -> Result<(), String> {
    expect_grip(
        &[
            (
                "flag || price >= 100",
                "price >= 100",
                "let p = 100;\n    assert_eq!(app::cut(p, true), 1);",
            ),
            (
                "flag || price >= 100",
                "price >= 100",
                "let f = true;\n    let p = 100;\n    assert_eq!(app::cut(p, f), 1);",
            ),
            (
                "flag || price > 100",
                "price > 100",
                "let p = 100;\n    assert_eq!(app::cut(p, true), 1);",
            ),
        ],
        "activation_unknown",
    )
}

#[test]
fn a_let_bound_boundary_row_the_comparison_decides_keeps_its_grip() -> Result<(), String> {
    expect_grip(
        &[
            (
                "flag || price >= 100",
                "price >= 100",
                "let p = 100;\n    assert_eq!(app::cut(p, false), 1);",
            ),
            (
                "flag || price >= 100",
                "price >= 100",
                "let p = 100;\n    assert_eq!(app::cut(p, true), 1);\n    assert_eq!(app::cut(p, false), 1);",
            ),
        ],
        "strongly_gripped",
    )
}

#[test]
fn a_mutated_or_non_boundary_let_bound_row_keeps_its_seam_reading() -> Result<(), String> {
    expect_grip(
        &[(
            "flag || price >= 100",
            "price >= 100",
            "let mut p = 100;\n    p = 50;\n    assert_eq!(app::cut(p, true), 1);",
        )],
        "weakly_gripped",
    )?;
    expect_grip(
        &[(
            "flag || price >= 100",
            "price >= 100",
            "let p = 101;\n    assert_eq!(app::cut(p, true), 1);",
        )],
        "weakly_gripped",
    )
}

#[test]
fn a_boundary_row_another_operand_decides_does_not_grip_the_seam() -> Result<(), String> {
    expect_grip(
        &[
            (
                "flag || price >= 100",
                "price >= 100",
                "assert_eq!(app::cut(100, true), 1);",
            ),
            // A seam has no old operator: each direction and strictness of
            // the boundary reads the same way.
            (
                "flag || price > 100",
                "price > 100",
                "assert_eq!(app::cut(100, true), 1);",
            ),
            (
                "flag || price <= 100",
                "price <= 100",
                "assert_eq!(app::cut(100, true), 1);",
            ),
            // `!flag` is true for `false`.
            (
                "!flag || price >= 100",
                "price >= 100",
                "assert_eq!(app::cut(100, false), 1);",
            ),
            // A guard bound to its literal reads as the literal (#20206).
            (
                "flag || price >= 100",
                "price >= 100",
                "let f = true;\n    assert_eq!(app::cut(100, f), 1);",
            ),
        ],
        "activation_unknown",
    )
}

#[test]
fn a_boundary_row_the_comparison_decides_keeps_its_grip() -> Result<(), String> {
    expect_grip(
        &[
            (
                "flag || price >= 100",
                "price >= 100",
                "assert_eq!(app::cut(100, false), 1);",
            ),
            // One deciding call beside the row another operand decides.
            (
                "flag || price >= 100",
                "price >= 100",
                "assert_eq!(app::cut(100, true), 1);\n    assert_eq!(app::cut(100, false), 1);",
            ),
            (
                "flag || price <= 100",
                "price <= 100",
                "assert_eq!(app::cut(100, false), 1);",
            ),
            (
                "!flag || price >= 100",
                "price >= 100",
                "assert_eq!(app::cut(100, true), 1);",
            ),
        ],
        "strongly_gripped",
    )
}

#[test]
fn a_condition_the_rule_cannot_read_keeps_its_seam_reading() -> Result<(), String> {
    expect_grip(
        &[
            // An operand that is a call cannot be evaluated from the row.
            (
                "even(price) || price >= 100",
                "price >= 100",
                "assert_eq!(app::cut(100, true), 1);",
            ),
            (
                "flag || even(price) || price >= 100",
                "price >= 100",
                "assert_eq!(app::cut(100, true), 1);",
            ),
            // A guard that is neither a literal nor bound to one.
            (
                "flag || price >= 100",
                "price >= 100",
                "let f = 2 > 1;\n    assert_eq!(app::cut(100, f), 1);",
            ),
        ],
        "strongly_gripped",
    )?;
    // No row on the boundary: the reading it had, not a new one.
    expect_grip(
        &[(
            "flag || price >= 100",
            "price >= 100",
            "assert_eq!(app::cut(99, true), 1);",
        )],
        "weakly_gripped",
    )
}

/// A suite with no boundary row keeps its missing boundary value even when
/// a comment, a string or another crate's same-named function passes the
/// boundary value: the rule replaces a credited row and nothing else.
#[test]
fn a_suite_without_the_boundary_value_keeps_its_missing_boundary() -> Result<(), String> {
    expect_grip(
        &[
            (
                "flag || price >= 100",
                "price >= 100",
                "// cut(100, true)\n    assert_eq!(app::cut(5, false), 2);\n    assert_eq!(app::cut(200, false), 1);",
            ),
            (
                "flag || price >= 100",
                "price >= 100",
                "assert_eq!(app::cut(5, false), 2);\n    assert_eq!(app::cut(200, false), 1);",
            ),
            // Before the real call on its line.
            (
                "flag || price >= 100",
                "price >= 100",
                "/* cut(100, true) */ assert_eq!(app::cut(5, false), 2);\n    assert_eq!(app::cut(200, false), 1);",
            ),
            (
                "flag || price >= 100",
                "price >= 100",
                "let _m = \"cut(100, true)\"; assert_eq!(app::cut(5, false), 2);\n    assert_eq!(app::cut(200, false), 1);",
            ),
            // Another crate's function and method of the same name.
            (
                "flag || price >= 100",
                "price >= 100",
                "assert_eq!(app::cut(5, false), 2);\n    assert_eq!(app::cut(200, false), 1);\n    assert_eq!(otherdep::cut(100, true), 1);",
            ),
            (
                "flag || price >= 100",
                "price >= 100",
                "assert_eq!(app::cut(5, false), 2);\n    assert_eq!(app::cut(200, false), 1);\n    assert_eq!(otherdep::Helper::new().cut(100, true), 1);",
            ),
            (
                "flag || price >= 100",
                "price >= 100",
                "let h = otherdep::Helper::new();\n    assert_eq!(h.cut(100, true), 1);\n    assert_eq!(app::cut(5, false), 2);\n    assert_eq!(app::cut(200, false), 1);",
            ),
        ],
        "weakly_gripped",
    )
}

/// A same-file assertion helper's calls join the calling test, but not as
/// rows the seam observes, so they do not stand for the boundary value.
#[test]
fn a_boundary_call_only_in_a_helper_keeps_the_missing_boundary() -> Result<(), String> {
    expect_grip(
        &[(
            "flag || price >= 100",
            "price >= 100",
            "assert_eq!(app::cut(5, false), 2);\n    assert_eq!(app::cut(200, false), 1);\n    check_boundary();\n}\n\nfn check_boundary() {\n    assert_eq!(app::cut(100, true), 1);",
        )],
        "weakly_gripped",
    )
}

/// The #20206 fixture is the pair the issue reports: `check` reads the
/// boundary unresolved there, so the seam reading the repair route consults
/// must not call the comparison's boundary held.
#[test]
fn the_shared_fixture_seam_is_not_gripped() -> Result<(), String> {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/rust_guarded_disjunction_other_operand");
    let report = repo_seam_inventory_input(CheckInput {
        root: fixture.join("input"),
        mode: Mode::Draft,
        format: OutputFormat::RepoExposureJson,
        ..CheckInput::default()
    });
    let json: Value =
        serde_json::from_str(&render_check(&report, &OutputFormat::RepoExposureJson)?)
            .map_err(|error| error.to_string())?;
    let grip = json["seams"]
        .as_array()
        .ok_or("missing seams")?
        .iter()
        .find(|seam| seam["expression"] == "price_cents >= 10_000")
        .and_then(|seam| seam["grip_class"].as_str())
        .ok_or_else(|| format!("no comparison seam: {json}"))?;
    if grip != "activation_unknown" {
        return Err(format!("expected activation_unknown, found {grip}"));
    }
    Ok(())
}

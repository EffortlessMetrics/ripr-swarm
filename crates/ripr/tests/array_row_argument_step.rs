//! #20229: a loop over constant array rows whose owner argument takes one
//! more step to work out read `exposed` although every row gives the same
//! result on both versions. The equal-value fold now reads those rows; a
//! suite that tells the versions apart at any row keeps `exposed`.
//!
//! The owner is `pub fn cut(x: u32) -> u32 { x / 2 }`, changed to `x / 3`:
//! the versions agree at 0 and 1 and differ from 2 up.
//!
//! Static evidence only: no case here claims a runtime mutation outcome.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-array-row-argument-step-{}-{}",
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

fn class(test_body: &str) -> Result<String, String> {
    let scratch = Scratch::create()?;
    let manifest =
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,1 +2,1 @@\n-    x / 2\n+    x / 3\n";
    std::fs::write(scratch.0.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(
        scratch.0.join("src/lib.rs"),
        "pub fn cut(x: u32) -> u32 {\n    x / 3\n}\n\n#[allow(non_upper_case_globals)]\npub mod k {\n    pub const x: u32 = 6;\n}\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::create_dir(scratch.0.join("tests")).map_err(|error| error.to_string())?;
    std::fs::write(
        scratch.0.join("tests/t.rs"),
        format!("use app::cut;\n\n#[test]\nfn t() {{\n    {test_body}\n}}\n"),
    )
    .map_err(|error| error.to_string())?;
    let diff_file = scratch.0.join("change.diff");
    std::fs::write(&diff_file, diff).map_err(|error| error.to_string())?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(diff_file),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find_map(|finding| finding["classification"].as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("no finding: {json}"))
}

fn expect_class(bodies: &[&str], expected: &str) -> Result<(), String> {
    for body in bodies {
        let found = class(body)?;
        if found != expected {
            return Err(format!("expected {expected} for `{body}`, found {found}"));
        }
    }
    Ok(())
}

#[test]
fn rows_that_agree_on_both_versions_are_not_exposed() -> Result<(), String> {
    expect_class(
        &[
            // The form that was already read.
            "for x in [0, 1] { assert_eq!(cut(x), 0); }",
            // A loop that binds nothing around the call.
            "for x in [0, 1] { for _ in [0, 1, 2] { assert_eq!(cut(x), 0); } }",
            "for (x, w) in [(0, 0), (1, 0)] { for _ in [0, 1, 2] { assert_eq!(cut(x), w); } }",
            // Arithmetic on the row value.
            "for x in [0, 8] { assert_eq!(cut(x % 2), 0); }",
            // A literal bound over the loop's name.
            "for x in [0, 8] { let x = 1; assert_eq!(cut(x), 0); }",
            // One field of a tuple local.
            "for x in [0, 1] { let p = (x, 9); assert_eq!(cut(p.0), 0); }",
        ],
        "weakly_exposed",
    )
}

#[test]
fn a_row_that_tells_the_versions_apart_stays_exposed() -> Result<(), String> {
    expect_class(
        &[
            "for x in [0, 8] { assert_eq!(cut(x), x / 2); }",
            "for (x, w) in [(0, 0), (6, 3)] { for _ in [0, 1, 2] { assert_eq!(cut(x), w); } }",
            "for x in [0, 8] { assert_eq!(cut(x % 2 + 6), 3); }",
            "for x in [0, 8] { let x = 6; assert_eq!(cut(x), 3); }",
            "for x in [0, 6] { let p = (x, 9); assert_eq!(cut(p.0), [0, 3][(x / 6) as usize]); }",
        ],
        "exposed",
    )
}

/// The row reading does not follow these; the run of the whole test does
/// (#21085). Every input is 0 or 1, where the versions agree.
#[test]
fn a_step_that_only_the_whole_test_run_follows_is_not_exposed() -> Result<(), String> {
    expect_class(
        &[
            // The inner loop binds a name.
            "for x in [0, 1] { for k in [0, 1, 2] { let _ = k; assert_eq!(cut(x), 0); } }",
            // The row value is used twice in the argument.
            "for x in [0, 1] { assert_eq!(cut(x * x), 0); }",
            // A mutable local written after its `let`.
            "for x in [0, 8] { let mut x = 1; x += 0; assert_eq!(cut(x), 0); }",
            // A tuple local whose field is not a literal or a name.
            "for x in [0, 1] { let p = (x + 0, 9); assert_eq!(cut(p.0), 0); }",
            // An inner loop over values that are not literals.
            "for x in [0, 1] { for _ in [(), ()] { assert_eq!(cut(x), 0); } }",
            // A mutable local with no second use.
            "for x in [0, 8] { let mut x = 1; assert_eq!(cut(x), 0); }",
            // The local's block has closed: the loop's `x` is in force.
            "for x in [0, 1] { { let x = 0; } assert_eq!(cut(x), 0); }",
            // Row cells that are not plain decimal integers.
            "for x in [0u32, 1] { assert_eq!(cut(x % 2), 0); }",
            // A later binding of the name, in an inner block.
            "for x in [0, 8] { let x = 1; { let x = 6; let _ = x; } assert_eq!(cut(x), 0); }",
        ],
        "weakly_exposed",
    )
}

#[test]
fn a_step_the_reading_cannot_follow_keeps_its_verdict() -> Result<(), String> {
    expect_class(
        &[
            // A compiled-out tuple field moves the index: `p.0` is 6.
            "let p = (#[cfg(any())] 0, 6); assert_eq!(cut(p.0), 3);",
            // An import in the call's block supplies the name, not the loop.
            "{ use app::k::x; assert_eq!(cut(x % 9), 3); } for x in [0, 1] {}",
            "{ use app::k::x; let y = x; assert_eq!(cut(y), 3); } for x in [0, 1] {}",
            // An import the parser sees only as a macro's tokens.
            "let _v = vec![{ use app::k::x as z; z }]; for x in [0, 1] { assert_eq!(cut(x % 2), 0); }",
            // An attributed local.
            "for x in [0, 8] { #[allow(unused)] let x = 1; assert_eq!(cut(x), 0); }",
        ],
        "exposed",
    )
}

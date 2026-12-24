//! Public-API controls for the equal-value reading (#8659) when the owner
//! has another exit beside the changed one (#20528).
//!
//! `if n > 100 { return None; }` above `Some(n * 3)`, changed from
//! `Some(n * 2)`, passes `assert_eq!(bump(0), Some(0))` on both versions, so
//! the finding must not read `exposed`. An input that separates the versions
//! and reaches the changed expression keeps `exposed`. Every case writes a
//! small crate and reads the finding through `check_workspace`.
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
            "ripr-invisible-change-return-exit-{}-{}",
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

/// The `return_value` class of `owner` for one test holding `body`. The
/// owner's one changed expression is written `<<before=>after>>`.
fn class_of(owner: &str, body: &str) -> Result<String, String> {
    let (head, rest) = owner.split_once("<<").ok_or("no edit marker")?;
    let (edit, tail) = rest.split_once(">>").ok_or("no edit marker")?;
    let (before, after) = edit.split_once("=>").ok_or("no edit marker")?;
    let current = format!("{head}{after}{tail}");
    let baseline = format!("{head}{before}{tail}");
    let line = head.matches('\n').count();
    let (Some(old), Some(new)) = (baseline.lines().nth(line), current.lines().nth(line)) else {
        return Err("the edited line is missing".to_string());
    };
    let scratch = Scratch::create()?;
    let manifest =
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
    let lib = format!(
        "{current}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn t() {{\n        {body}\n    }}\n}}\n"
    );
    std::fs::write(scratch.0.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    let number = line + 1;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{number},1 +{number},1 @@\n-{old}\n+{new}\n"
    );
    let diff_file = scratch.0.join("change.diff");
    std::fs::write(&diff_file, diff).map_err(|error| error.to_string())?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(diff_file),
        mode: Mode::Fast,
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
        .find(|finding| finding["probe"]["family"] == "return_value")
        .and_then(|finding| finding["classification"].as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("no return_value finding: {json}"))
}

fn check(cases: &[(&str, &str)], expected: &str) -> Result<(), String> {
    for (owner, body) in cases {
        let class = class_of(owner, body)?;
        if class != expected {
            return Err(format!(
                "want {expected}, got {class}, for {body} on:\n{owner}"
            ));
        }
    }
    Ok(())
}

const GUARDED: &str = "pub fn bump(n: i32) -> Option<i32> {
    if n > 100 { return None; }
    Some(<<n * 2=>n * 3>>)
}";

const RETURNED: &str = "pub fn bump(n: i32) -> Option<i32> {
    if n < 100 {
        return Some(<<n * 2=>n * 3>>);
    }
    None
}";

const PLAIN: &str = "pub fn bump(n: i32) -> i32 {
    if n > 100 { return 7; }
    <<n * 2=>n * 3>>
}";

const RESULT: &str = "pub fn bump(n: i32) -> Result<i32, ()> {
    if n > 100 { return Err(()); }
    Ok(<<n * 2=>n * 3>>)
}";

const BRANCHES: &str = "pub fn bump(n: i32) -> Option<i32> {
    if n > 100 {
        None
    } else if n > 50 {
        Some(1)
    } else {
        Some(<<n * 2=>n * 3>>)
    }
}";

const OPAQUE_GUARD: &str = "fn check(n: i32) -> Option<()> {
    (n < 100).then_some(())
}
pub fn bump(n: i32) -> Option<i32> {
    check(n)?;
    Some(<<n * 2=>n * 3>>)
}";

const COMPARED: &str = "pub fn bump(n: i32) -> Option<bool> {
    if n > 100 { return None; }
    Some(<<n >= 0=>n > 0>>)
}";

#[test]
fn a_pin_where_both_versions_agree_is_not_exposed_beside_another_exit() -> Result<(), String> {
    check(
        &[
            (GUARDED, "assert_eq!(bump(0), Some(0));"),
            (GUARDED, "assert_eq!(bump(0).unwrap(), 0);"),
            (GUARDED, "assert_eq!(bump(0).expect(\"small\"), 0);"),
            (
                GUARDED,
                "let got = bump(0);\n        assert_eq!(got, Some(0));",
            ),
            (GUARDED, "let n = 0;\n        assert_eq!(bump(n), Some(0));"),
            (RETURNED, "assert_eq!(bump(0), Some(0));"),
            (PLAIN, "assert_eq!(bump(0), 0);"),
            (RESULT, "assert_eq!(bump(0), Ok(0));"),
            (BRANCHES, "assert_eq!(bump(0), Some(0));"),
            (OPAQUE_GUARD, "assert_eq!(bump(0), Some(0));"),
            (COMPARED, "assert_eq!(bump(5), Some(true));"),
        ],
        "weakly_exposed",
    )
}

#[test]
fn a_call_that_takes_the_other_exit_does_not_separate_the_versions() -> Result<(), String> {
    // `n * 2` and `n * 3` differ at 200 and 60, but the calls never return
    // them.
    check(
        &[
            (
                GUARDED,
                "assert_eq!(bump(200), None);\n        assert_eq!(bump(0), Some(0));",
            ),
            (
                BRANCHES,
                "assert_eq!(bump(60), Some(1));\n        assert_eq!(bump(0), Some(0));",
            ),
        ],
        "weakly_exposed",
    )
}

#[test]
fn a_pin_that_separates_the_versions_stays_exposed() -> Result<(), String> {
    check(
        &[
            (GUARDED, "assert_eq!(bump(2), Some(6));"),
            (GUARDED, "assert_eq!(bump(2).unwrap(), 6);"),
            (
                GUARDED,
                "assert_eq!(bump(200), None);\n        assert_eq!(bump(0), Some(0));\n        assert_eq!(bump(100), Some(300));",
            ),
            (RETURNED, "assert_eq!(bump(2), Some(6));"),
            (PLAIN, "assert_eq!(bump(2), 6);"),
            (RESULT, "assert_eq!(bump(2), Ok(6));"),
            (
                BRANCHES,
                "assert_eq!(bump(60), Some(1));\n        assert_eq!(bump(50), Some(150));",
            ),
            (OPAQUE_GUARD, "assert_eq!(bump(2), Some(6));"),
        ],
        "exposed",
    )
}

#[test]
fn an_expression_that_does_not_read_the_callers_value_keeps_its_credit() -> Result<(), String> {
    // Each owner changes or shadows `n` before the changed expression reads
    // it, so `bump(0)` returns 3 where the baseline returned 2.
    check(
        &[
            (
                "pub fn bump(n: i32) -> Option<i32> {
    if n > 100 { return None; }
    let n = n + 1;
    Some(<<n * 2=>n * 3>>)
}",
                "assert_eq!(bump(0), Some(3));",
            ),
            (
                "pub fn bump(mut n: i32) -> Option<i32> {
    if n > 100 { return None; }
    n += 1;
    Some(<<n * 2=>n * 3>>)
}",
                "assert_eq!(bump(0), Some(3));",
            ),
        ],
        "exposed",
    )
}

//! #20229: a function that calls itself read `exposed` from a test at which
//! both versions return the same value. The both-versions fold now runs each
//! version's own text again at such a call; a test that tells the versions
//! apart keeps `exposed`.
//!
//! Static evidence only: no case here claims a runtime mutation outcome.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// `n * cut(n - 1)` changed to `n + cut(n - 1)`: the versions agree at 0, 1
/// and 3 (6 on both) and differ at 2 and from 4 up.
const EARLY_RETURN: Owner = Owner {
    before: "pub fn cut(n: u32) -> u32 {\n    if n <= 1 {\n        return 1;\n    }\n",
    old: "    n * cut(n - 1)",
    new: "    n + cut(n - 1)",
    after: "}\n",
};
const BRANCHES: Owner = Owner {
    before: "pub fn cut(n: u32) -> u32 {\n    if n <= 1 {\n        1\n    } else {\n",
    old: "        n * cut(n - 1)",
    new: "        n + cut(n - 1)",
    after: "    }\n}\n",
};
/// Two exits and two calls of itself: the versions agree at 0, 1 and 2.
const TWO_CALLS: Owner = Owner {
    before: "pub fn cut(n: u32) -> u32 {\n    if n == 0 {\n        return 0;\n    }\n    if n <= 2 {\n        return 1;\n    }\n",
    old: "    cut(n - 1) + cut(n - 2)",
    new: "    cut(n - 1) + 2 * cut(n - 2)",
    after: "}\n",
};

struct Owner {
    before: &'static str,
    old: &'static str,
    new: &'static str,
    after: &'static str,
}

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-recursive-owner-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // The guard owns only a directory this call created, and owns it
        // before anything is written inside.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        for directory in ["src", "tests"] {
            std::fs::create_dir(scratch.0.join(directory)).map_err(|error| error.to_string())?;
        }
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn class(owner: &Owner, test_body: &str) -> Result<String, String> {
    let Owner {
        before,
        old,
        new,
        after,
    } = owner;
    let line = before.lines().count() + 1;
    let scratch = Scratch::create()?;
    let write = |path: &str, text: String| {
        std::fs::write(scratch.0.join(path), text).map_err(|error| error.to_string())
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n"
            .to_string(),
    )?;
    write("src/lib.rs", format!("{before}{new}\n{after}"))?;
    write(
        "tests/t.rs",
        format!("use app::cut;\n\n#[test]\nfn t() {{\n    {test_body}\n}}\n"),
    )?;
    write(
        "change.diff",
        format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-{old}\n+{new}\n"
        ),
    )?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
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

fn expect_class(cases: &[(&Owner, &str)], expected: &str) -> Result<(), String> {
    for (owner, body) in cases {
        let found = class(owner, body)?;
        if found != expected {
            return Err(format!(
                "expected {expected} for `{}` under `{body}`, found {found}",
                owner.new.trim()
            ));
        }
    }
    Ok(())
}

#[test]
fn inputs_that_agree_on_both_versions_are_not_exposed() -> Result<(), String> {
    expect_class(
        &[
            (&EARLY_RETURN, "assert_eq!(cut(1), 1);"),
            (&EARLY_RETURN, "for n in [0, 1] { assert_eq!(cut(n), 1); }"),
            // The changed line runs, and still gives 6 on both versions.
            (&EARLY_RETURN, "assert_eq!(cut(3), 6);"),
            (&BRANCHES, "assert_eq!(cut(1), 1);"),
            (&BRANCHES, "for n in [0, 1] { assert_eq!(cut(n), 1); }"),
            (&TWO_CALLS, "assert_eq!(cut(2), 1);"),
        ],
        "weakly_exposed",
    )
}

#[test]
fn an_input_that_tells_the_versions_apart_stays_exposed() -> Result<(), String> {
    expect_class(
        &[
            (&EARLY_RETURN, "assert_eq!(cut(4), 24);"),
            (
                &EARLY_RETURN,
                "for (n, w) in [(1, 1), (4, 24)] { assert_eq!(cut(n), w); }",
            ),
            (&BRANCHES, "assert_eq!(cut(4), 24);"),
            (&TWO_CALLS, "assert_eq!(cut(3), 2);"),
            (&TWO_CALLS, "assert_eq!(cut(6), 8);"),
        ],
        "exposed",
    )
}

/// Owners in a shape the fold must not run, so the reading stays what it
/// was. Reading past the attribute of the second would find an exit at 4 that
/// is not compiled, and lose a test that tells the versions apart.
#[test]
fn an_owner_the_fold_cannot_run_keeps_its_verdict() -> Result<(), String> {
    // The argument and the result have two integer types.
    const TWO_TYPES: Owner = Owner {
        before: "pub fn cut(n: u8) -> u32 {\n    if n <= 1 {\n        return 1;\n    }\n",
        old: "    2 * cut(n - 1)",
        new: "    3 * cut(n - 1)",
        after: "}\n",
    };
    // A compiled-out exit is not an exit.
    const GATED_EXIT: Owner = Owner {
        before: "pub fn cut(n: u32) -> u32 {\n    #[cfg(any())]\n    if n == 4 {\n        return 1;\n    }\n    if n <= 1 {\n        return 1;\n    }\n",
        old: "    n * cut(n - 1)",
        new: "    n + cut(n - 1)",
        after: "}\n",
    };
    // It calls itself until it overflows the stack, so it has no value.
    const NO_EXIT: Owner = Owner {
        before: "pub fn cut(n: u32) -> u32 {\n    if n == 0 {\n        return 1;\n    }\n",
        old: "    n * cut(n)",
        new: "    n + cut(n)",
        after: "}\n",
    };
    expect_class(
        &[
            (&TWO_TYPES, "assert_eq!(cut(1), 1);"),
            (&GATED_EXIT, "assert_eq!(cut(4), 24);"),
            (&NO_EXIT, "assert_eq!(cut(3), 1);"),
        ],
        "exposed",
    )
}

//! #20209: a Python test that always leaves through a compound statement
//! (`with`, `try`, `while True:`, a loop over a non-empty literal, or an
//! `if` on a literal comparison) never runs the assertion after it, so that
//! assertion is no discriminator and the test does not read `exposed`.

#![cfg(feature = "lang-python")]

use ripr::app::check_workspace_with_config;
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use ripr::{CheckInput, Mode, OutputFormat, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const OWNER: &str = "def clamp(n):\n    if n <= -1:\n        return \"low\"\n    return \"ok\"\n";
const DIFF: &str = "diff --git a/demo.py b/demo.py\n--- a/demo.py\n+++ b/demo.py\n@@ -1,4 +1,4 @@\n def clamp(n):\n-    if n < -1:\n+    if n <= -1:\n         return \"low\"\n     return \"ok\"\n";

/// The class of the one finding on `clamp` for a test body of `lines`.
fn clamp_class(lines: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-py-compound-exit-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let scratch = Scratch(root);
    let root = &scratch.0;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("ripr.toml"),
        "[languages]\nenabled = ['python']\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(root.join("demo.py"), OWNER).map_err(|error| error.to_string())?;
    let mut body = String::new();
    for line in lines.lines() {
        body.push_str("    ");
        body.push_str(line);
        body.push('\n');
    }
    std::fs::write(
        root.join("tests/test_demo.py"),
        format!(
            "import contextlib\nimport pytest\nfrom demo import clamp\n\n\ndef test_edge():\n{body}    assert clamp(-1) == \"low\"\n"
        ),
    )
    .map_err(|error| error.to_string())?;
    let diff_file = root.join("change.diff");
    std::fs::write(&diff_file, DIFF).map_err(|error| error.to_string())?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let report = check_workspace_with_config(
        CheckInput {
            root: root.clone(),
            diff_file: Some(diff_file),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        },
        &config,
    )?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    let classes: Vec<String> = json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .filter_map(|finding| finding["classification"].as_str().map(str::to_string))
        .collect();
    match classes.as_slice() {
        [class] => Ok(class.clone()),
        other => Err(format!(
            "premise: one finding on clamp, got {other:?}: {json}"
        )),
    }
}

fn read(row: &str, exit: &str) -> Result<String, String> {
    clamp_class(&row.replace("EXIT", exit))
}

const EXITS: [&str; 2] = ["return", "pytest.skip(\"x\")"];

#[test]
fn a_compound_statement_that_always_leaves_reads_like_a_direct_exit() -> Result<(), String> {
    let live = read("pass", "")?;
    if live != "exposed" {
        return Err(format!(
            "premise: the live assertion reads exposed, got {live}"
        ));
    }
    for exit in EXITS {
        let direct = read("EXIT", exit)?;
        if direct == "exposed" {
            return Err(format!(
                "premise: a direct `{exit}` withholds credit, got {direct}"
            ));
        }
        for row in [
            "with open(\"/dev/null\"):\n    EXIT",
            "try:\n    EXIT\nexcept OSError:\n    pass",
            "while True:\n    EXIT",
            "for _ in \"a\":\n    EXIT",
            "if 1 == 1:\n    EXIT",
        ] {
            assert_eq!(read(row, exit)?, direct, "{row} with {exit}");
        }
    }
    Ok(())
}

#[test]
fn a_branch_that_may_run_or_a_swallowed_skip_keeps_its_reading() -> Result<(), String> {
    for exit in EXITS {
        // The condition is false, so the assertion runs and fails on the
        // old source.
        assert_eq!(read("if len(\"\"):\n    EXIT", exit)?, "exposed");
        // An always-taken top-level `if` keeps its earlier reading (#18853).
        assert_eq!(read("if 1:\n    EXIT", exit)?, "weakly_exposed");
        assert_eq!(
            read("flag = True\nif flag:\n    EXIT", exit)?,
            "weakly_exposed"
        );
    }
    // `suppress(BaseException)` swallows the skip, so the assertion runs;
    // a `return` still leaves through it.
    let suppress = "with contextlib.suppress(BaseException):\n    EXIT";
    assert_eq!(read(suppress, "pytest.skip(\"x\")")?, "exposed");
    assert_ne!(read(suppress, "return")?, "exposed");
    // #20211 review: a call before the exit raises into a handler or
    // manager that resumes, so the assertion after it runs.
    for row in [
        "try:\n    int(\"x\")\n    pytest.fail(\"no raise\")\nexcept ValueError:\n    pass",
        "with contextlib.suppress(ValueError):\n    int(\"x\")\n    return",
        "try:\n    return missing\nexcept NameError:\n    pass",
        "try:\n    pytest.skip(**1)\nexcept TypeError:\n    pass",
        "try:\n    for a, b in [1]:\n        return\nexcept TypeError:\n    pass",
        "with contextlib.suppress(TypeError) as (a, b):\n    return",
    ] {
        assert_eq!(read(row, "")?, "exposed", "{row}");
    }
    // The outcome opening the body under an `Exception`-family handler
    // still leaves.
    assert_ne!(
        read(
            "try:\n    pytest.skip(\"x\")\nexcept OSError:\n    pass",
            ""
        )?,
        "exposed"
    );
    Ok(())
}

//! #20225: when a class-building exception assertion gets no constructor
//! raise credit because other code in it runs first, the repair card and
//! next step name that code and say to leave only the class build under the
//! exception assertion, instead of asking for a `match=` change the other code
//! would still decide.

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

const OWNER: &str = "def check_retries(retries):\n    if retries < 0:\n        raise ValueError(\"retries must be non-negative\")\n\n\nclass Config:\n    def __init__(self, retries=3):\n        self.retries = retries\n        if self.retries < 0:\n            raise ValueError(\"retries must not be negative\")\n";
const DIFF: &str = "diff --git a/src/config.py b/src/config.py\n--- a/src/config.py\n+++ b/src/config.py\n@@ -7,4 +7,4 @@ class Config:\n     def __init__(self, retries=3):\n         self.retries = retries\n         if self.retries < 0:\n-            raise ValueError(\"retries must be non-negative\")\n+            raise ValueError(\"retries must not be negative\")\n";

struct Reading {
    class: String,
    next_step: String,
    shape: String,
    evidence: String,
}

/// The one finding for a pytest function whose `pytest.raises` block is `block`.
fn read(block: &str) -> Result<Reading, String> {
    read_test(&format!(
        "import contextlib\nimport os\nimport pytest\n\nfrom src.config import Config, check_retries\n\n\ndef test_negative():\n{}",
        indented(block, "    ")
    ))
}

/// The one finding for a unittest method whose exception assertion is `block`.
fn read_unittest(block: &str) -> Result<Reading, String> {
    read_test(&format!(
        "import contextlib\nimport os\nimport unittest\n\nfrom src.config import Config, check_retries\n\n\nclass ConfigTest(unittest.TestCase):\n    def test_negative(self):\n{}",
        indented(block, "        ")
    ))
}

fn indented(block: &str, indent: &str) -> String {
    block
        .lines()
        .map(|line| format!("{indent}{line}\n"))
        .collect()
}

/// The one finding for the test module `test`.
fn read_test(test: &str) -> Result<Reading, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-py-runs-first-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let root = &scratch.0;
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/__init__.py"), "").map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/config.py"), OWNER).map_err(|error| error.to_string())?;
    std::fs::write(root.join("tests/test_config.py"), test).map_err(|error| error.to_string())?;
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
    let findings = json["findings"].as_array().ok_or("missing findings")?;
    let [finding] = findings.as_slice() else {
        return Err(format!(
            "premise: one finding, got {}: {json}",
            findings.len()
        ));
    };
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    Ok(Reading {
        class: text(&finding["classification"]),
        next_step: text(&finding["recommended_next_step"]),
        shape: text(&finding["python_repair_card"]["recommended_test_shape"]),
        evidence: text(&finding["python_repair_card"]["current_test_evidence"]),
    })
}

#[test]
fn code_that_runs_before_the_class_build_is_named_on_the_card() -> Result<(), String> {
    for (block, named) in [
        (
            "with pytest.raises(ValueError, match=\"retries must be non-negative\"):\n    check_retries(-1); Config(retries=-1)",
            "another statement in its exception assertion's body",
        ),
        (
            "with pytest.raises(ValueError, match=\"retries must be non-negative\"):\n    check_retries(-1)\n    Config(retries=-1)",
            "another statement in its exception assertion's body",
        ),
        (
            "with pytest.raises(ValueError, match=\"retries must be non-negative\"), contextlib.nullcontext(check_retries(-1)):\n    Config(retries=-1)",
            "another item on its `with` line",
        ),
        (
            "with pytest.raises(ValueError, match=\"retries must be non-negative\"):\n    Config(retries=-len(os.sep))",
            "an argument of its class build",
        ),
    ] {
        let reading = read(block)?;
        if reading.class != "weakly_exposed" {
            return Err(format!("premise: {block} reads {}", reading.class));
        }
        if !reading.evidence.contains(named)
            || !reading
                .shape
                .starts_with("Leave only the class build under the exception assertion")
            || !reading
                .next_step
                .contains("not shown to reach the constructor")
        {
            return Err(format!(
                "{block}: card should name {named}; evidence {:?}, shape {:?}, next step {:?}",
                reading.evidence, reading.shape, reading.next_step
            ));
        }
    }
    Ok(())
}

#[test]
fn a_unittest_test_is_not_told_about_pytest_raises() -> Result<(), String> {
    for (block, named) in [
        (
            "with self.assertRaisesRegex(ValueError, \"retries must be non-negative\"):\n    check_retries(-1)\n    Config(retries=-1)",
            "another statement in its exception assertion's body",
        ),
        (
            "with self.assertRaisesRegex(ValueError, \"retries must be non-negative\"), contextlib.nullcontext(check_retries(-1)):\n    Config(retries=-1)",
            "another item on its `with` line",
        ),
        (
            "with self.assertRaisesRegex(ValueError, \"retries must be non-negative\"):\n    Config(retries=-len(os.sep))",
            "an argument of its class build",
        ),
    ] {
        let reading = read_unittest(block)?;
        if reading.class != "weakly_exposed" || !reading.evidence.contains(named) {
            return Err(format!(
                "premise: {block} reads {} and names {named}; evidence {:?}",
                reading.class, reading.evidence
            ));
        }
        for text in [&reading.next_step, &reading.shape, &reading.evidence] {
            if text.contains("pytest.raises") {
                return Err(format!("{block}: the test has no `pytest.raises`: {text}"));
            }
        }
    }
    Ok(())
}

/// Code that is followed to the constructor needs no card: the old message
/// matched and the new one does not.
#[test]
fn a_build_whose_argument_is_followed_is_exposed() -> Result<(), String> {
    for body in [
        "Config(retries=int(\"-1\"))",
        "n = -1\n    Config(retries=n)",
    ] {
        let match_text = "\"retries must be non-negative\"";
        for reading in [
            read(&format!(
                "with pytest.raises(ValueError, match={match_text}):\n    {body}"
            ))?,
            read_unittest(&format!(
                "with self.assertRaisesRegex(ValueError, {match_text}):\n    {body}"
            ))?,
        ] {
            if reading.class != "exposed" {
                return Err(format!("{body} reads {}", reading.class));
            }
        }
    }
    Ok(())
}

#[test]
fn a_build_alone_under_the_assertion_keeps_the_strengthen_shape() -> Result<(), String> {
    // The build is alone under `pytest.raises`; its `match=` accepts both
    // messages, so strengthening that assertion is the repair.
    let reading =
        read("with pytest.raises(ValueError, match=\"retries\"):\n    Config(retries=-1)")?;
    if reading.class != "weakly_exposed" {
        return Err(format!("premise: reads {}", reading.class));
    }
    if reading.shape.contains("Leave only the class build")
        || reading
            .next_step
            .contains("not shown to reach the constructor")
    {
        return Err(format!(
            "a lone build has nothing to move out; shape {:?}, next step {:?}",
            reading.shape, reading.next_step
        ));
    }
    Ok(())
}

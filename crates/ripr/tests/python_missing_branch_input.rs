//! Input-first repair guidance for the two Python examples in #10705.
#![cfg(feature = "lang-python")]

use serde_json::Value;
use std::{error::Error, fs, process::Command};

struct Edit {
    owner: &'static str,
    source: &'static str,
    new: &'static str,
    old: &'static str,
}

const RAISE: Edit = Edit {
    owner: "ratio",
    source: "def ratio(a, b):\n    if b == 0:\n        raise ValueError(\"nope\")\n    return a / b\n",
    new: "\"nope\"",
    old: "\"zero\"",
};
const FALLBACK: Edit = Edit {
    owner: "choose",
    source: "def choose(value):\n    return value or 20\n",
    new: "or 20",
    old: "or 10",
};

fn check(edit: &Edit, tests: &str) -> Result<(Value, String), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    fs::create_dir(root.path().join("tests"))?;
    fs::write(
        root.path().join("ripr.toml"),
        "[languages]\nenabled = [\"python\"]\n",
    )?;
    fs::write(root.path().join("pricing.py"), edit.source)?;
    fs::write(
        root.path().join("tests/test_pricing.py"),
        format!(
            "import pytest\nfrom pricing import {}\n\n{tests}\n",
            edit.owner
        ),
    )?;
    let lines = edit.source.lines().count();
    let mut diff = format!(
        "diff --git a/pricing.py b/pricing.py\n--- a/pricing.py\n+++ b/pricing.py\n@@ -1,{lines} +1,{lines} @@\n"
    );
    for line in edit.source.lines() {
        if line.contains(edit.new) {
            diff.push_str(&format!("-{}\n+{line}\n", line.replace(edit.new, edit.old)));
        } else {
            diff.push_str(&format!(" {line}\n"));
        }
    }
    fs::write(root.path().join("change.diff"), diff)?;
    let render = |format: &str| -> Result<String, Box<dyn Error>> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(root.path())
            .args([
                "check",
                "--root",
                ".",
                "--diff",
                "change.diff",
                "--format",
                format,
            ])
            .output()?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(String::from_utf8(output.stdout)?)
    };
    let report = serde_json::from_str::<Value>(&render("json")?)?;
    let findings = report["findings"].as_array().ok_or("missing findings")?;
    assert_eq!(findings.len(), 1, "{findings:?}");
    Ok((findings[0].clone(), render("human")?))
}

#[test]
fn skipped_inputs_lead_the_explanation_and_repair() -> Result<(), Box<dyn Error>> {
    for (edit, tests, input, oracle) in [
        (
            &RAISE,
            "def test_ratio():\n    assert ratio(4, 2) == 2",
            "b == 0",
            "pytest.raises(ValueError, match=\"nope\")",
        ),
        (
            &FALLBACK,
            "def test_choose():\n    assert choose(3) == 3",
            "such as `0`",
            "returned value",
        ),
    ] {
        let (finding, human) = check(edit, tests)?;
        assert_eq!(finding["classification"], "weakly_exposed");
        assert_eq!(finding["ripr"]["infect"]["state"], "weak");
        let cap = human
            .lines()
            .find(|line| line.contains("Why capped:"))
            .ok_or("missing Why capped")?;
        assert!(
            cap.contains("no observed call supplies the changed boundary input"),
            "{cap}"
        );
        assert!(!cap.contains("weak or smoke assertion"), "{cap}");

        let why = human
            .lines()
            .find(|line| line.contains("Why weak:"))
            .ok_or("missing Why weak")?;
        assert!(
            why.contains("changed")
                && (why.contains("No observed call") || why.contains("none takes")),
            "{why}"
        );
        let card = &finding["python_repair_card"];
        assert!(
            card["missing_discriminator"]
                .as_str()
                .is_some_and(|value| value.contains(input)),
            "{card}"
        );
        assert_eq!(
            card["missing_discriminator"],
            finding["missing_discriminators"][0]["value"]
        );
        assert_eq!(
            card["recommended_test_shape"],
            finding["recommended_next_step"]
        );
        let shape = card["recommended_test_shape"]
            .as_str()
            .ok_or("missing test shape")?;
        assert!(
            shape.starts_with("Add a test case") && shape.contains(input),
            "{shape}"
        );
        assert!(
            card["suggested_assertion"]
                .as_str()
                .is_some_and(|value| value.contains(oracle)),
            "{card}"
        );
    }
    Ok(())
}

#[test]
fn entering_or_unread_calls_do_not_claim_every_input_skips_the_change() -> Result<(), Box<dyn Error>>
{
    for (edit, tests, credit) in [
        (
            &RAISE,
            "def test_ratio():\n    with pytest.raises(ValueError, match=\"nope\"):\n        ratio(4, 0)",
            Some("exposed"),
        ),
        (
            &RAISE,
            "def test_ratio():\n    assert ratio(4, 2) == 2\n\ndef test_error():\n    with pytest.raises(ValueError):\n        ratio(4, 0)",
            None,
        ),
        (
            &RAISE,
            "def test_ratio():\n    assert ratio(4, 2) == 2\n\ndef test_other(divisor):\n    ratio(4, divisor)",
            None,
        ),
        (
            &FALLBACK,
            "def test_choose():\n    assert choose(0) == 20",
            Some("exposed"),
        ),
        (
            &FALLBACK,
            "def test_choose():\n    assert choose(3) == 3\n\ndef test_other():\n    choose(0)",
            None,
        ),
        (
            &FALLBACK,
            "def test_choose():\n    assert choose(3) == 3\n\ndef test_other(value):\n    choose(value)",
            None,
        ),
    ] {
        let (finding, human) = check(edit, tests)?;
        if let Some(expected) = credit {
            assert_eq!(finding["classification"], expected, "{human}");
        }
        let evidence = finding["evidence"].as_array().ok_or("missing evidence")?;
        assert!(
            !evidence
                .iter()
                .filter_map(Value::as_str)
                .any(|line| line.starts_with("missing_activation_input:")),
            "{tests}\n{human}"
        );
        assert!(
            !human.contains("No observed call")
                && !human.contains("none takes the changed fallback"),
            "{tests}\n{human}"
        );
    }
    Ok(())
}

#[test]
fn an_impossible_guard_is_not_a_missing_input() -> Result<(), Box<dyn Error>> {
    let impossible = Edit {
        source: "def ratio(a, b):\n    if b == 0 and b == 1:\n        raise ValueError(\"nope\")\n    return a / b\n",
        ..RAISE
    };
    let (finding, human) = check(
        &impossible,
        "def test_ratio():\n    assert ratio(4, 2) == 2",
    )?;
    assert!(!human.contains("No observed call"), "{human}");
    assert!(
        !finding["recommended_next_step"]
            .as_str()
            .is_some_and(|step| step.contains("an input where")),
        "{finding}"
    );
    Ok(())
}

#[test]
fn an_equivalent_fallback_is_not_a_missing_input() -> Result<(), Box<dyn Error>> {
    let equivalent = Edit {
        source: "def choose(value):\n    return value or 10\n",
        new: "or 10",
        old: "or 10.0",
        ..FALLBACK
    };
    let (finding, human) = check(&equivalent, "def test_choose():\n    assert choose(3) == 3")?;
    assert!(
        !human.contains("none takes the changed fallback"),
        "{human}"
    );
    assert!(
        !finding["recommended_next_step"]
            .as_str()
            .is_some_and(|step| step.contains("a falsey")),
        "{finding}"
    );
    Ok(())
}

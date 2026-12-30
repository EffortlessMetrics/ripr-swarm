//! #22302: parametrize rows with statically readable opaque collection lengths
//! unlock Python guided length-boundary repair without blocking on unread rows.
#![cfg(feature = "lang-python")]

use ripr::app::{CheckInput, Mode, OutputFormat, check_workspace_with_config, render_check};
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "def natural_list(item_list):\n    if len(item_list) == 1:\n        return item_list[0]\n    elif len(item_list) >= 5:\n        return \"many\"\n    return \", \".join(item_list)\n";

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-python-parametrize-length-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        std::fs::create_dir(scratch.0.join("tests")).map_err(|error| error.to_string())?;
        Ok(scratch)
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        std::fs::write(self.0.join(name), text).map_err(|error| error.to_string())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn imports(body: &str) -> String {
    format!("import pytest\nfrom lists import natural_list\n\n{body}")
}

fn findings_of(owner: &str, diff: &str, tests: &str) -> Result<Vec<Value>, String> {
    let scratch = Scratch::create()?;
    scratch.write("lists.py", owner)?;
    scratch.write("tests/__init__.py", "")?;
    scratch.write("tests/test_lists.py", &imports(tests))?;
    scratch.write("change.diff", diff)?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::Python];
    let report = check_workspace_with_config(
        CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(scratch.0.join("change.diff")),
            mode: Mode::Fast,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        },
        &config,
    )?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    json["findings"]
        .as_array()
        .cloned()
        .ok_or_else(|| format!("missing findings: {json}"))
}

fn length_boundary_finding(tests: &str) -> Result<Value, String> {
    let line = OWNER
        .lines()
        .position(|line| line.contains("elif len(item_list) >= 5"))
        .map(|index| index + 1)
        .ok_or("owner fixture missing boundary arm")?;
    let diff = format!(
        "diff --git a/lists.py b/lists.py\n--- a/lists.py\n+++ b/lists.py\n@@ -{line},1 +{line},1 @@\n-    elif len(item_list) > 5:\n+    elif len(item_list) >= 5:\n"
    );
    let findings = findings_of(OWNER, &diff, tests)?;
    let [finding] = findings.as_slice() else {
        return Err(format!("expected one finding: {findings:?}"));
    };
    Ok(finding.clone())
}

fn class(finding: &Value) -> &str {
    finding["classification"].as_str().unwrap_or("")
}

fn has_repair_card(finding: &Value) -> bool {
    finding
        .get("python_repair_card")
        .is_some_and(|card| !card.is_null())
}

fn missing_lines(finding: &Value) -> Vec<String> {
    finding["missing"]
        .as_array()
        .map(|lines| {
            lines
                .iter()
                .filter_map(|line| line.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn discriminators(finding: &Value) -> Vec<String> {
    finding["missing_discriminators"]
        .as_array()
        .map(|facts| {
            facts
                .iter()
                .filter_map(|fact| fact["value"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn dict_keys_parametrize_row_starts_guided_repair_for_length_boundary() -> Result<(), String> {
    let tests = "@pytest.mark.parametrize(\"items, expected\", [\n    ([\"a\"], \"a\"),\n    ({\"one\": 1, \"two\": 2}.keys(), \"one and two\"),\n    ([\"a\", \"b\", \"c\"], \"a, b and c\"),\n])\ndef test_natural_list(items, expected):\n    assert natural_list(items) == expected\n";
    let finding = length_boundary_finding(tests)?;
    assert_eq!(class(&finding), "weakly_exposed");
    assert!(
        discriminators(&finding)
            .iter()
            .any(|d| d.contains("len(item_list) == 5")),
        "{:?}",
        discriminators(&finding)
    );
    assert!(has_repair_card(&finding));
    assert!(
        !missing_lines(&finding)
            .iter()
            .any(|line| line.contains("unresolved inputs")),
        "{:?}",
        missing_lines(&finding)
    );
    Ok(())
}

#[test]
fn generator_parametrize_row_starts_guided_repair() -> Result<(), String> {
    let tests = "@pytest.mark.parametrize(\"items, expected\", [\n    ([\"a\"], \"a\"),\n    ((x for x in [\"one\", \"two\"]), \"one and two\"),\n    ([\"a\", \"b\", \"c\"], \"a, b and c\"),\n])\ndef test_natural_list(items, expected):\n    assert natural_list(items) == expected\n";
    let finding = length_boundary_finding(tests)?;
    assert_eq!(class(&finding), "weakly_exposed");
    assert!(has_repair_card(&finding));
    Ok(())
}

#[test]
fn starred_parametrize_dict_keys_row_does_not_false_promote_exposed() -> Result<(), String> {
    // `natural_list(*test_args)` does not place the dict-keys parametrize length on
    // the boundary under `ripr check`, but must stay below `exposed`.
    let tests = "@pytest.mark.parametrize(\"test_args, expected\", [\n    ([[\"a\"]], \"a\"),\n    ([{\"one\": 1, \"two\": 2}.keys()], \"one and two\"),\n    ([[\"a\", \"b\", \"c\"]], \"a, b and c\"),\n])\ndef test_natural_list(test_args, expected):\n    assert natural_list(*test_args) == expected\n";
    let finding = length_boundary_finding(tests)?;
    assert_eq!(class(&finding), "weakly_exposed");
    assert_ne!(class(&finding), "exposed");
    Ok(())
}

#[test]
fn escaped_string_set_parametrize_row_withholds_repair() -> Result<(), String> {
    let tests = "@pytest.mark.parametrize(\"items, expected\", [\n    ([\"a\"], \"a\"),\n    ({\"a\", \"\\x61\"}, \"a\"),\n    ([\"a\", \"b\", \"c\"], \"a, b and c\"),\n])\ndef test_natural_list(items, expected):\n    assert natural_list(items) == expected\n";
    let finding = length_boundary_finding(tests)?;
    assert_eq!(class(&finding), "weakly_exposed");
    assert!(!has_repair_card(&finding));
    assert!(
        missing_lines(&finding).iter().any(|line| {
            line.contains("unresolved inputs")
                || line.contains("cannot bind")
                || line.contains("binds a literal argument")
        }),
        "{:?}",
        missing_lines(&finding)
    );
    Ok(())
}

#[test]
fn filtered_generator_and_opaque_rows_still_withhold_repair() -> Result<(), String> {
    for tests in [
        "@pytest.mark.parametrize(\"items, expected\", [\n    ([\"a\"], \"a\"),\n    ((x for x in [1, 2, 3] if x > 0), \"x\"),\n])\ndef test_filtered(items, expected):\n    assert natural_list(items) == expected\n",
        "@pytest.mark.parametrize(\"items, expected\", [\n    ([\"a\"], \"a\"),\n    (opaque(), \"x\"),\n])\ndef test_call(items, expected):\n    assert natural_list(items) == expected\n",
        "ITEMS = [1, 2]\n\n@pytest.mark.parametrize(\"items, expected\", [\n    ([\"a\"], \"a\"),\n    (ITEMS, \"x\"),\n])\ndef test_name(items, expected):\n    assert natural_list(items) == expected\n",
        "@pytest.mark.parametrize(\"items, expected\", [\n    ([\"a\"], \"a\"),\n    ({**{\"a\": 1}}.keys(), \"x\"),\n])\ndef test_unpack(items, expected):\n    assert natural_list(items) == expected\n",
    ] {
        let finding = length_boundary_finding(tests)?;
        assert_eq!(class(&finding), "weakly_exposed", "{tests}");
        assert!(!has_repair_card(&finding), "{tests}");
        assert!(
            missing_lines(&finding).iter().any(|line| {
                line.contains("unresolved inputs")
                    || line.contains("cannot bind")
                    || line.contains("binds a literal argument")
                    || line.contains("computed operand")
            }),
            "{:?}",
            missing_lines(&finding)
        );
    }
    Ok(())
}

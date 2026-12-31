//! #12824: `recommendation.nearest_test_to_imitate` names only a test with a
//! credited oracle. A related test at strength `none` is still named as the
//! place to work (`canonical_item.related_test`, `related_tests[]`), never as
//! a model assertion.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

const MANIFEST: &str =
    "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n";

/// The #12722 subject: `parse_pinned`'s `Ok(n)` seam has only the no-oracle
/// `masked_odd` beside it, while its `Err(..)` seam has a strong pin.
const MASKED_ODD: &str = include_str!(
    "../../../fixtures/evidence-promotion-honesty-corpus/repo-exposure-subjects/adapter-fed-error/src/lib.rs"
);

fn evidence_records(
    label: &str,
    library: &str,
    integration_test: Option<&str>,
) -> Result<Vec<Value>, String> {
    let root = std::env::temp_dir().join(format!("ripr-imitate-{label}-{}", std::process::id()));
    let report = repo_exposure(&root, library, integration_test);
    let _ = std::fs::remove_dir_all(&root);
    report?
        .get("seams")
        .and_then(Value::as_array)
        .ok_or("report has no seams")?
        .iter()
        .map(|seam| {
            seam.get("evidence_record")
                .cloned()
                .ok_or_else(|| "seam has no evidence record".to_string())
        })
        .collect()
}

fn repo_exposure(
    root: &Path,
    library: &str,
    integration_test: Option<&str>,
) -> Result<Value, String> {
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(root.join("Cargo.toml"), MANIFEST).map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), library).map_err(|error| error.to_string())?;
    if let Some(source) = integration_test {
        std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
        std::fs::write(root.join("tests/lone.rs"), source).map_err(|error| error.to_string())?;
    }
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--root"])
        .arg(root)
        .args(["--mode", "draft", "--format", "repo-exposure-json"])
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    serde_json::from_slice(&output.stdout).map_err(|error| format!("parse repo exposure: {error}"))
}

fn record<'a>(records: &'a [Value], owner: &str, expression: &str) -> Result<&'a Value, String> {
    records
        .iter()
        .find(|record| {
            record["owner"]
                .as_str()
                .is_some_and(|name| name.ends_with(owner))
                && record["raw_findings"][0]["expression"].as_str() == Some(expression)
        })
        .ok_or_else(|| format!("no record for {owner} `{expression}`: {records:?}"))
}

#[test]
fn a_test_with_no_credited_oracle_is_a_place_to_work_not_a_model() -> Result<(), String> {
    let records = evidence_records("masked-odd", MASKED_ODD, None)?;

    let no_oracle = record(&records, "parse_pinned", "Ok(n)")?;
    assert_eq!(
        no_oracle["recommendation"]["nearest_test_to_imitate"],
        Value::Null
    );
    assert_eq!(
        no_oracle["canonical_item"]["related_test"]["name"],
        "masked_odd"
    );
    let rows = no_oracle["related_tests"]
        .as_array()
        .ok_or("no related_tests")?;
    assert!(
        rows.iter()
            .any(|row| row["name"] == "masked_odd" && row["oracle_strength"] == "none"),
        "{rows:?}"
    );

    // Controls: a credited oracle is offered as before, strong or weak.
    let strong = &record(&records, "parse_pinned", "Err(Fault::Even)")?["recommendation"]["nearest_test_to_imitate"];
    assert_eq!(strong["name"], "pinned_even");
    assert_eq!(strong["oracle_strength"], "strong");
    let weak =
        &record(&records, "parse_masked", "Ok(n)")?["recommendation"]["nearest_test_to_imitate"];
    assert_eq!(weak["name"], "masked_odd");
    assert_eq!(weak["oracle_strength"], "weak");
    Ok(())
}

#[test]
fn a_test_that_asserts_nothing_is_skipped_for_one_that_asserts() -> Result<(), String> {
    let records = evidence_records(
        "assertionless",
        "pub fn lone(n: u32) -> u32 {\n    n + 1\n}\n\
         pub fn both(n: u32) -> u32 {\n    n + 2\n}\n\
         #[cfg(test)]\nmod tests {\n    use super::*;\n\
         #[test]\n    fn lone_runs() {\n        let _ = lone(1);\n    }\n\
         #[test]\n    fn both_runs() {\n        let _ = both(1);\n    }\n\
         #[test]\n    fn both_checks() {\n        assert!(both(1) > 0);\n    }\n}\n",
        None,
    )?;

    let lone = record(&records, "lone", "n + 1")?;
    assert_eq!(
        lone["recommendation"]["nearest_test_to_imitate"],
        Value::Null
    );
    assert_eq!(lone["canonical_item"]["related_test"]["name"], "lone_runs");
    let lone_rows = lone["related_tests"].as_array().ok_or("no related_tests")?;
    assert!(
        lone_rows
            .iter()
            .any(|row| row["name"] == "lone_runs" && row["oracle_strength"] == "none"),
        "{lone_rows:?}"
    );

    let both = record(&records, "both", "n + 2")?;
    assert_eq!(
        both["recommendation"]["nearest_test_to_imitate"]["name"],
        "both_checks"
    );
    assert_eq!(
        both["canonical_item"]["related_test"]["name"],
        "both_checks"
    );
    Ok(())
}

#[test]
fn a_weaker_model_elsewhere_does_not_move_the_place_to_work() -> Result<(), String> {
    let records = evidence_records(
        "elsewhere",
        "pub fn lone(n: u32) -> u32 {\n    n + 1\n}\n\
         #[cfg(test)]\nmod tests {\n    use super::*;\n\
         #[test]\n    fn lone_runs() {\n        let _ = lone(1);\n    }\n}\n",
        Some(
            "#[test]\nfn lone_looks_positive() {\n    let value = 2;\n    assert!(value > 0);\n}\n",
        ),
    )?;

    let lone = record(&records, "lone", "n + 1")?;
    assert_eq!(
        lone["recommendation"]["nearest_test_to_imitate"]["name"],
        "lone_looks_positive"
    );
    assert_eq!(lone["canonical_item"]["related_test"]["name"], "lone_runs");
    assert_eq!(lone["canonical_item"]["related_test"]["file"], "src/lib.rs");
    Ok(())
}

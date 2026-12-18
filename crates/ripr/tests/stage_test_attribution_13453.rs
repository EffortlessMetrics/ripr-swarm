//! Producer-backed stage test attribution on structured `evidence_stages` (#13453).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use std::path::Path;

fn check_fixture(name: &str) -> Result<ripr::CheckOutput, String> {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name);
    check_workspace(CheckInput {
        root: fixture.join("input"),
        diff_file: Some(fixture.join("diff.patch")),
        mode: Mode::Fast,
        ..CheckInput::default()
    })
}

fn evidence_stages<'a>(finding: &'a serde_json::Value) -> Result<&'a serde_json::Value, String> {
    finding
        .get("evidence_stages")
        .ok_or_else(|| "evidence_stages missing".to_string())
}

#[test]
fn boundary_gap_witness_emits_discriminate_stage_attribution() -> Result<(), String> {
    let output = check_fixture("boundary_gap")?;
    assert_eq!(output.findings.len(), 1);
    assert!(
        !output.findings[0]
            .ripr
            .reveal
            .discriminate
            .attributed_tests
            .is_empty(),
        "producer must record discriminate attribution"
    );
    let json: serde_json::Value =
        serde_json::from_str(&render_check(&output, &OutputFormat::Json)?)
            .map_err(|error| error.to_string())?;
    let finding = &json["findings"][0];
    let stages = evidence_stages(finding)?
        .as_array()
        .ok_or("stages not array")?;
    let discriminate = stages
        .iter()
        .find(|row| row["stage"] == "discriminate")
        .ok_or("discriminate row missing")?;
    let tests = discriminate
        .get("tests")
        .and_then(serde_json::Value::as_array)
        .ok_or("discriminate tests missing")?;
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0]["role"], "establishing");
    assert!(tests[0].get("related_test_index").is_some(), "{tests:?}");
    let observe = stages
        .iter()
        .find(|row| row["stage"] == "observe")
        .ok_or("observe row missing")?;
    assert!(
        observe
            .get("tests")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|rows| rows.len() >= 1),
        "{observe}"
    );
    Ok(())
}

#[test]
fn rust_slice_table_try_exit_does_not_project_no_call_path_attribution() -> Result<(), String> {
    let output = check_fixture("rust_slice_table_try_exit")?;
    assert_eq!(output.findings.len(), 1);
    let json: serde_json::Value =
        serde_json::from_str(&render_check(&output, &OutputFormat::Json)?)
            .map_err(|error| error.to_string())?;
    let finding = &json["findings"][0];
    let stages = evidence_stages(finding)?
        .as_array()
        .ok_or("stages not array")?;
    let discriminate = stages
        .iter()
        .find(|row| row["stage"] == "discriminate")
        .ok_or("discriminate row missing")?;
    let observe = stages
        .iter()
        .find(|row| row["stage"] == "observe")
        .ok_or("observe row missing")?;
    assert!(
        discriminate.get("tests").is_none(),
        "discriminate must not borrow decision-set rows: {discriminate}"
    );
    assert!(
        observe.get("tests").is_none(),
        "observe must not borrow decision-set rows: {observe}"
    );
    let related = finding["related_tests"]
        .as_array()
        .ok_or("related_tests missing")?;
    let no_call_path_indexes = related
        .iter()
        .enumerate()
        .filter_map(|(index, row)| (row["miss"] == "no_call_path").then_some(index))
        .collect::<Vec<_>>();
    assert!(
        !no_call_path_indexes.is_empty(),
        "fixture control must include no_call_path"
    );
    for row in stages {
        if let Some(tests) = row.get("tests").and_then(serde_json::Value::as_array) {
            for test in tests {
                if let Some(index) = test.get("related_test_index").and_then(|v| v.as_u64()) {
                    assert!(
                        !no_call_path_indexes.contains(&(index as usize)),
                        "no_call_path row projected onto {:?}: {test}",
                        row["stage"]
                    );
                }
            }
        }
    }
    Ok(())
}

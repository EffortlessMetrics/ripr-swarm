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

fn evidence_stages(finding: &serde_json::Value) -> Result<&serde_json::Value, String> {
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
            .is_some_and(|rows| !rows.is_empty()),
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

/// The test names the discriminate stage carries for one changed line
/// (`old` to `new`) under `tests`, each `(name, assertion)` in file order.
fn discriminate_names(
    case: &str,
    owner: &str,
    (old, new): (&str, &str),
    tests: &[(&str, &str)],
) -> Result<Vec<String>, String> {
    let root = std::env::temp_dir().join(format!("ripr-13453-{}-{case}", std::process::id()));
    let named = write_and_check(&root, owner, (old, new), tests);
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    named
}

fn write_and_check(
    root: &Path,
    owner: &str,
    (old, new): (&str, &str),
    tests: &[(&str, &str)],
) -> Result<Vec<String>, String> {
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        let parent = path.parent().ok_or("no parent")?;
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        std::fs::write(&path, text).map_err(|error| error.to_string())
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write("src/lib.rs", owner)?;
    let body = tests
        .iter()
        .map(|(name, assertion)| format!("#[test]\nfn {name}() {{\n    {assertion}\n}}\n"))
        .collect::<String>();
    write("tests/t.rs", &format!("use app::d;\n\n{body}"))?;
    let line = owner
        .lines()
        .position(|line| line == new)
        .ok_or("changed line missing")?
        + 1;
    write(
        "change.patch",
        &format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line} +{line} @@\n-{old}\n+{new}\n"
        ),
    )?;
    let output = check_workspace(CheckInput {
        root: root.to_path_buf(),
        diff_file: Some(root.join("change.patch")),
        mode: Mode::Fast,
        ..CheckInput::default()
    })?;
    let finding = output.findings.first().ok_or("no finding")?;
    let reveal = &finding.ripr.reveal;
    if reveal.discriminate.state != ripr::domain::StageState::Yes {
        return Err(format!("control must read yes: {:?}", reveal.discriminate));
    }
    Ok(reveal
        .discriminate
        .attributed_tests
        .iter()
        .map(|row| row.identity.name.clone())
        .collect())
}

/// Two strong exact assertions tie, and only one of them notices the change.
/// The stage never names the other one, whichever comes first in the file.
#[test]
fn a_test_that_passes_on_both_versions_is_never_named_for_discriminate() -> Result<(), String> {
    let boundary = "pub fn d(a: u32) -> u32 {\n    if a >= 50 { 5 } else { 0 }\n}\n";
    let boundary_change = (
        "    if a > 50 { 5 } else { 0 }",
        "    if a >= 50 { 5 } else { 0 }",
    );
    let value = "pub fn d(a: u32) -> u32 {\n    a + 2\n}\n";
    let value_change = ("    a * 2", "    a + 2");
    let rows = [
        (
            "boundary",
            boundary,
            boundary_change,
            ("same", "assert_eq!(d(10), 0);"),
            ("notices", "assert_eq!(d(50), 5);"),
        ),
        (
            "value",
            value,
            value_change,
            ("same", "assert_eq!(d(2), 4);"),
            ("notices", "assert_eq!(d(3), 5);"),
        ),
    ];
    for (case, owner, change, same, notices) in rows {
        for (order, tests) in [
            ("same-first", [same, notices]),
            ("notices-first", [notices, same]),
        ] {
            let named = discriminate_names(&format!("{case}-{order}"), owner, change, &tests)?;
            assert!(
                !named.iter().any(|name| name == "same"),
                "{case} {order}: {named:?}"
            );
        }
        let alone = discriminate_names(&format!("{case}-alone"), owner, change, &[notices])?;
        assert_eq!(alone, ["notices"], "{case}: the only strong row is named");
    }
    Ok(())
}

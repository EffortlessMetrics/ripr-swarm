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

/// Neither `boundary_gap` test reaches the changed boundary, and both make a
/// strong exact assertion, so the stage names neither. Observe still names the
/// assertions that read the owner's value.
#[test]
fn boundary_gap_names_its_tests_for_observe_and_none_for_discriminate() -> Result<(), String> {
    let output = check_fixture("boundary_gap")?;
    assert_eq!(output.findings.len(), 1);
    let json: serde_json::Value =
        serde_json::from_str(&render_check(&output, &OutputFormat::Json)?)
            .map_err(|error| error.to_string())?;
    let finding = &json["findings"][0];
    let stages = evidence_stages(finding)?
        .as_array()
        .ok_or("stages not array")?;
    let stage = |name: &str| {
        stages
            .iter()
            .find(|row| row["stage"] == name)
            .ok_or_else(|| format!("{name} row missing"))
    };
    let discriminate = stage("discriminate")?;
    assert_eq!(discriminate["state"], "yes");
    assert!(discriminate.get("tests").is_none(), "{discriminate}");
    let observe = stage("observe")?;
    let tests = observe
        .get("tests")
        .and_then(serde_json::Value::as_array)
        .ok_or("observe tests missing")?;
    assert_eq!(tests.len(), 2, "{observe}");
    for test in tests {
        assert_eq!(test["role"], "establishing");
        assert!(test.get("related_test_index").is_some(), "{test}");
    }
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
    change: (&str, &str),
    tests: &[(&str, &str)],
) -> Result<Vec<String>, String> {
    discriminate_names_after(case, owner, &[change], tests)
}

/// [`discriminate_names`] for several changed lines of one owner.
fn discriminate_names_after(
    case: &str,
    owner: &str,
    changes: &[(&str, &str)],
    tests: &[(&str, &str)],
) -> Result<Vec<String>, String> {
    let root = std::env::temp_dir().join(format!("ripr-13453-{}-{case}", std::process::id()));
    let named = write_and_check(&root, owner, changes, tests);
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    named
}

fn write_and_check(
    root: &Path,
    owner: &str,
    changes: &[(&str, &str)],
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
    let mut patch =
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n".to_string();
    for (old, new) in changes {
        let line = owner
            .lines()
            .position(|line| line == *new)
            .ok_or("changed line missing")?
            + 1;
        patch.push_str(&format!("@@ -{line} +{line} @@\n-{old}\n+{new}\n"));
    }
    write("change.patch", &patch)?;
    let output = check_workspace(CheckInput {
        root: root.to_path_buf(),
        diff_file: Some(root.join("change.patch")),
        mode: Mode::Fast,
        ..CheckInput::default()
    })?;
    let credited = output
        .findings
        .iter()
        .map(|finding| &finding.ripr.reveal.discriminate)
        .filter(|discriminate| discriminate.state == ripr::domain::StageState::Yes)
        .collect::<Vec<_>>();
    if credited.is_empty() {
        return Err(format!("control must read yes: {:?}", output.findings));
    }
    Ok(credited
        .iter()
        .flat_map(|discriminate| &discriminate.attributed_tests)
        .map(|row| row.identity.name.clone())
        .collect())
}

/// Two strong exact assertions tie, and only one of them notices the change.
/// The stage names that one, whichever comes first in the file.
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
            assert_eq!(named, ["notices"], "{case} {order}");
        }
        let alone = discriminate_names(&format!("{case}-alone"), owner, change, &[notices])?;
        assert_eq!(alone, ["notices"], "{case}: the row that notices is named");
    }
    Ok(())
}

/// Being the only strong confirmed assertion does not show that it notices the
/// change. In each shape `d(2)` is 4 before and after, and the test that does
/// fail on the old code, if any, is one ripr does not evaluate.
#[test]
fn the_only_strong_assertion_is_not_named_when_it_passes_on_both_versions() -> Result<(), String> {
    let owner = "pub fn d(a: i32) -> i32 {\n    a + 2\n}\n";
    let change = ("    a * 2", "    a + 2");
    let same = ("same", "assert_eq!(d(2), 4);");
    let shapes: [(&str, &[(&str, &str)]); 3] = [
        ("only", &[same]),
        ("beside-relational", &[("less", "assert!(d(3) < 6);"), same]),
        (
            "beside-helper",
            &[
                same,
                (
                    "helper",
                    "fn h(x: i32) -> i32 { d(x) }\n    assert_eq!(h(3), 5);",
                ),
            ],
        ),
    ];
    for (case, tests) in shapes {
        let named = discriminate_names(&format!("agrees-{case}"), owner, change, tests)?;
        assert!(named.is_empty(), "{case}: {named:?}");
    }
    Ok(())
}

/// An integer sign test is credited when its answer differs between the two
/// versions. Only one that holds on the change can notice a later slip back.
#[test]
fn a_sign_test_is_named_only_when_it_holds_on_the_change() -> Result<(), String> {
    let owner = "pub fn d(a: i32) -> i32 {\n    if a >= 100 { 2 } else { 1 }\n}\n";
    let change = (
        "    if a > 100 { 2 } else { 1 }",
        "    if a >= 100 { 2 } else { 1 }",
    );
    for (case, assertion, holds) in [
        ("positive", "assert!((d(100) - 1).is_positive());", true),
        ("negated", "assert!(!(d(100) - 2).is_negative());", true),
        (
            "equals-false",
            "assert_eq!((d(100) - 2).is_negative(), false);",
            true,
        ),
        ("fails", "assert!((d(100) - 2).is_negative());", false),
        (
            "fails-negated",
            "assert!(!(d(100) - 1).is_positive());",
            false,
        ),
        (
            "fails-equals",
            "assert_eq!((d(100) - 2).is_negative(), true);",
            false,
        ),
    ] {
        let named = discriminate_names(
            &format!("sign-{case}"),
            owner,
            change,
            &[("sign", assertion)],
        )?;
        let expected: &[&str] = if holds { &["sign"] } else { &[] };
        assert_eq!(named, expected, "{case}");
    }
    Ok(())
}

/// Two edits in one function: the old `d(50)` was 5 as well, through the other
/// edit, so neither test notices. With the first edit alone both do.
#[test]
fn a_second_edit_in_the_function_names_nothing() -> Result<(), String> {
    let owner = "pub fn d(a: i32) -> i32 {\n    if a >= 50 {\n        5\n    } else {\n        0\n    }\n}\n";
    let changes = [
        ("    if a > 50 {", "    if a >= 50 {"),
        ("        5", "        0"),
    ];
    let exact = ("exact", "assert_eq!(d(50), 5);");
    let sign = ("sign", "assert!((d(50) - 1).is_positive());");
    for (name, test) in [("exact", exact), ("sign", sign)] {
        let one = discriminate_names(&format!("one-edit-{name}"), owner, changes[0], &[test])?;
        assert_eq!(one, [name]);
        let two = discriminate_names_after(&format!("two-edits-{name}"), owner, &changes, &[test])?;
        assert!(two.is_empty(), "{name}: {two:?}");
    }
    Ok(())
}

//! "A related test already reaches the boundary input ... weak check" must be
//! about one test: the one that supplied the boundary value has to hold the
//! weak oracle (#10671). Static evidence only.
use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

const CLAIM: &str = "A related test already reaches the boundary input";

/// Boundary input, no credited oracle.
const BARE_BOUNDARY: &str =
    "#[test]\nfn boundary_without_oracle() {\n    let _ = discount(100);\n}\n";
/// Weak oracle, input off the boundary.
const WEAK_OFF_BOUNDARY: &str =
    "#[test]\nfn weak_off_boundary() {\n    assert!(discount(50) > 0);\n}\n";
/// Boundary input under a weak oracle.
const WEAK_ON_BOUNDARY: &str =
    "#[test]\nfn weak_on_boundary() {\n    assert!(discount(100) > 0);\n}\n";
/// `off_boundary` weak tests whose names sort ahead of the weak boundary test.
fn behind_off_boundary_rows(off_boundary: usize) -> String {
    let mut tests: String = (1..=off_boundary)
        .map(|i| {
            format!("#[test]\nfn a{i}_off_boundary() {{\n    assert!(discount(5{i}) > 0);\n}}\n\n")
        })
        .collect();
    tests.push_str("#[test]\nfn z_weak_on_boundary() {\n    assert!(discount(100) > 0);\n}\n");
    tests
}

#[test]
fn boundary_wording_needs_the_weak_oracle_on_the_boundary_test() -> Result<(), String> {
    let root_dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("weak_oracle_owning_test");
    // (name, test files, whether the boundary-observed wording is expected)
    let cases: [(&str, Vec<String>, bool); 7] = [
        (
            "split_across_tests",
            vec![format!("{BARE_BOUNDARY}\n{WEAK_OFF_BOUNDARY}")],
            false,
        ),
        // Same line layout in two files.
        (
            "split_across_files",
            vec![BARE_BOUNDARY.to_string(), WEAK_OFF_BOUNDARY.to_string()],
            false,
        ),
        // Pins the file comparison: t1's assertion-free test spans the same
        // lines, so matching on the line alone would pull it in and refuse.
        // (`split_across_files` above passes either way: widening the match
        // only adds tests that must also hold a weak row.)
        (
            "same_test_beside_same_line_test_in_another_file",
            vec![WEAK_ON_BOUNDARY.to_string(), BARE_BOUNDARY.to_string()],
            true,
        ),
        ("same_test", vec![WEAK_ON_BOUNDARY.to_string()], true),
        (
            "same_test_beside_another_weak",
            vec![format!("{WEAK_OFF_BOUNDARY}\n{WEAK_ON_BOUNDARY}")],
            true,
        ),
        // The eighth row is still listed; the ninth falls outside the cap, so
        // the step must not speak of a test the output does not list.
        (
            "boundary_test_is_last_listed_row",
            vec![behind_off_boundary_rows(7)],
            true,
        ),
        (
            "boundary_test_past_row_cap",
            vec![behind_off_boundary_rows(8)],
            false,
        ),
    ];
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,1 +2,1 @@\n-    if total > 100 { total - 10 } else { total }\n+    if total >= 100 { total - 10 } else { total }\n";
    let mut wrong = Vec::new();
    for (name, files, expected) in cases {
        let root = root_dir.join(name);
        std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(root.join("tests")).map_err(|e| e.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(
            root.join("src/lib.rs"),
            "pub fn discount(total: u32) -> u32 {\n    if total >= 100 { total - 10 } else { total }\n}\n",
        )
        .map_err(|e| e.to_string())?;
        for (index, tests) in files.iter().enumerate() {
            std::fs::write(
                root.join(format!("tests/t{index}.rs")),
                format!("use subject::discount;\n\n{tests}"),
            )
            .map_err(|e| e.to_string())?;
        }
        std::fs::write(root.join("diff.patch"), diff).map_err(|e| e.to_string())?;
        let report = check_workspace(CheckInput {
            root: root.clone(),
            diff_file: Some(root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let findings: Vec<_> = report
            .findings
            .iter()
            .filter(|f| f.probe.family.as_str() == "predicate")
            .collect();
        let [finding] = findings.as_slice() else {
            wrong.push(format!("{name}: {} predicate findings", findings.len()));
            continue;
        };
        if name == "boundary_test_past_row_cap" {
            let listed = finding
                .related_tests
                .iter()
                .any(|test| test.name == "z_weak_on_boundary");
            if listed || finding.related_tests_matched_total != Some(9) {
                wrong.push(format!(
                    "{name}: listed={listed} total={:?}",
                    finding.related_tests_matched_total
                ));
            }
        }
        if name == "same_test_beside_same_line_test_in_another_file" {
            // The subject: two listed tests on the same line of different files.
            let rows = &finding.related_tests;
            let same_line_other_file = matches!(
                rows.as_slice(),
                [a, b] if a.line == b.line && a.file != b.file
            );
            if !same_line_other_file {
                wrong.push(format!(
                    "{name}: rows are not two same-line tests: {rows:?}"
                ));
            }
        }
        if name == "boundary_test_is_last_listed_row" {
            let rows = &finding.related_tests;
            let last = rows.last().map(|test| test.name.as_str());
            if rows.len() != 8 || last != Some("z_weak_on_boundary") {
                wrong.push(format!("{name}: {} rows, last {last:?}", rows.len()));
            }
        }
        let step = finding.recommended_next_step.as_deref().unwrap_or_default();
        if finding.class.as_str() != "weakly_exposed"
            || step.starts_with(CLAIM) != expected
            || finding.boundary_input_observed_with_weak_oracle() != expected
        {
            wrong.push(format!("{name}: {} {step}", finding.class.as_str()));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    Ok(())
}

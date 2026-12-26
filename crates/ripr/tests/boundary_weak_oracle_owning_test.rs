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

#[test]
fn boundary_wording_needs_the_weak_oracle_on_the_boundary_test() -> Result<(), String> {
    let root_dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("weak_oracle_owning_test");
    // (name, test files, whether the boundary-observed wording is expected)
    let cases: [(&str, Vec<String>, bool); 4] = [
        (
            "split_across_tests",
            vec![format!("{BARE_BOUNDARY}\n{WEAK_OFF_BOUNDARY}")],
            false,
        ),
        // Same line layout in two files: a bare line number would confuse them.
        (
            "split_across_files",
            vec![BARE_BOUNDARY.to_string(), WEAK_OFF_BOUNDARY.to_string()],
            false,
        ),
        ("same_test", vec![WEAK_ON_BOUNDARY.to_string()], true),
        (
            "same_test_beside_another_weak",
            vec![format!("{WEAK_OFF_BOUNDARY}\n{WEAK_ON_BOUNDARY}")],
            true,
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

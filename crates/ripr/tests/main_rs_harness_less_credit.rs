//! #19999: tests under a `tests/<name>/main.rs` root that a renamed
//! harness-less table, `autotests = false` or `#![no_main]` keeps from
//! running must not read `exposed`.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "pub fn gate(input: u32) -> bool {\n    input >= 10\n}\n";
const STRONG: &str = "#[test]\nfn strong() {\n    assert_eq!(pkg::gate(10), true);\n    assert_eq!(pkg::gate(9), false);\n}\n";
const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\nindex 0000000..1111111 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn gate(input: u32) -> bool {\n-    input > 10\n+    input >= 10\n }\n";

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn gate_finding(repo: &TempRepo) -> Result<ripr::Finding, String> {
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|error| format!("check: {error}"))?;
    output
        .findings
        .into_iter()
        .find(|finding| finding.probe.expression.contains("input >= 10"))
        .ok_or_else(|| "no finding for `input >= 10`".to_string())
}

fn repo(manifest_extra: &str, files: &[(&str, &str)]) -> Result<TempRepo, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-main-rs-19999-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let write = |path: &str, text: &str| -> Result<(), String> {
        let path = root.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("dir {path:?}: {error}"))?;
        }
        std::fs::write(&path, text).map_err(|error| format!("write {path:?}: {error}"))
    };
    write(
        "Cargo.toml",
        &format!(
            "[package]\nname = \"pkg\"\nversion = \"0.1.0\"\nedition = \"2021\"\n{manifest_extra}\n[workspace]\n"
        ),
    )?;
    write("src/lib.rs", OWNER)?;
    for (path, text) in files {
        write(path, text)?;
    }
    write("diff.patch", DIFF)?;
    Ok(TempRepo { root })
}

fn assert_not_exposed(
    manifest_extra: &str,
    files: &[(&str, &str)],
    label: &str,
) -> Result<(), String> {
    let finding = gate_finding(&repo(manifest_extra, files)?)?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "{label} must not read exposed: {finding:?}"
    );
    assert!(
        finding
            .related_tests
            .iter()
            .all(|related| related.oracle.is_none()),
        "{label} must carry no related-test oracle: {:?}",
        finding.related_tests
    );
    Ok(())
}

#[test]
fn renamed_harness_less_table_on_main_rs_does_not_expose() -> Result<(), String> {
    assert_not_exposed(
        "\n[[test]]\nname = \"mm\"\npath = \"tests/m/main.rs\"\nharness = false\n",
        &[
            ("tests/m/main.rs", "mod c;\nfn main() {}\n"),
            ("tests/m/c.rs", STRONG),
        ],
        "renamed harness=false table",
    )
}

#[test]
fn renamed_test_false_table_on_main_rs_does_not_expose() -> Result<(), String> {
    assert_not_exposed(
        "\n[[test]]\nname = \"mm\"\npath = \"tests/m/main.rs\"\ntest = false\n",
        &[
            ("tests/m/main.rs", "mod c;\nfn main() {}\n"),
            ("tests/m/c.rs", STRONG),
        ],
        "renamed test=false table",
    )
}

#[test]
fn renamed_unmet_required_features_table_on_main_rs_does_not_expose() -> Result<(), String> {
    assert_not_exposed(
        "\n[features]\nnope = []\n\n[[test]]\nname = \"mm\"\npath = \"tests/m/main.rs\"\nrequired-features = [\"nope\"]\n",
        &[
            ("tests/m/main.rs", "mod c;\nfn main() {}\n"),
            ("tests/m/c.rs", STRONG),
        ],
        "renamed unmet required-features table",
    )
}

#[test]
fn autotests_false_main_rs_does_not_expose() -> Result<(), String> {
    assert_not_exposed(
        "autotests = false\n",
        &[("tests/c/main.rs", STRONG)],
        "autotests=false tests/c/main.rs",
    )
}

#[test]
fn no_main_root_does_not_expose() -> Result<(), String> {
    assert_not_exposed(
        "",
        &[
            ("tests/b.rs", "#![no_main]\n#[path = \"h/c.rs\"]\nmod c;\n"),
            ("tests/h/c.rs", STRONG),
        ],
        "#![no_main] root",
    )
}

#[test]
fn autotests_false_main_rs_submodule_does_not_expose() -> Result<(), String> {
    assert_not_exposed(
        "autotests = false\n",
        &[
            ("tests/m/main.rs", "mod c;\nfn main() {}\n"),
            ("tests/m/c.rs", STRONG),
        ],
        "autotests=false tests/m/main.rs submodule",
    )
}

#[test]
fn no_main_root_holding_tests_does_not_expose() -> Result<(), String> {
    assert_not_exposed(
        "",
        &[(
            "tests/b.rs",
            "#![no_main]\n#[test]\nfn strong() {\n    assert_eq!(pkg::gate(10), true);\n    assert_eq!(pkg::gate(9), false);\n}\n",
        )],
        "#![no_main] root holding the test",
    )
}

#[test]
fn renamed_met_required_features_table_on_main_rs_still_exposes() -> Result<(), String> {
    let finding = gate_finding(&repo(
        "\n[features]\ndefault = [\"special\"]\nspecial = []\n\n[[test]]\nname = \"mm\"\npath = \"tests/m/main.rs\"\nrequired-features = [\"special\"]\n",
        &[
            ("tests/m/main.rs", "mod c;\nfn main() {}\n"),
            ("tests/m/c.rs", STRONG),
        ],
    )?)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn plain_main_rs_root_still_exposes() -> Result<(), String> {
    let finding = gate_finding(&repo("", &[("tests/c/main.rs", STRONG)])?)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn renamed_harness_table_on_main_rs_still_exposes() -> Result<(), String> {
    let finding = gate_finding(&repo(
        "\n[[test]]\nname = \"mm\"\npath = \"tests/m/main.rs\"\n",
        &[
            ("tests/m/main.rs", "mod c;\nfn main() {}\n"),
            ("tests/m/c.rs", STRONG),
        ],
    )?)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn declared_main_rs_under_autotests_false_still_exposes() -> Result<(), String> {
    let finding = gate_finding(&repo(
        "autotests = false\n\n[[test]]\nname = \"c\"\npath = \"tests/c/main.rs\"\n",
        &[("tests/c/main.rs", STRONG)],
    )?)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn plain_path_loaded_root_still_exposes() -> Result<(), String> {
    let finding = gate_finding(&repo(
        "",
        &[
            ("tests/b.rs", "#[path = \"h/c.rs\"]\nmod c;\n"),
            ("tests/h/c.rs", STRONG),
        ],
    )?)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

//! #6646: trybuild pass files selected by a qualified runner contribute
//! assertion oracles; compile-fail stderr pins do not.
use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(std::path::PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn isolated_scratch(label: &str) -> Scratch {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    Scratch(std::env::temp_dir().join(format!(
        "ripr-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )))
}

fn materialize_trybuild_subject(root: &Path) -> Result<(), String> {
    std::fs::create_dir_all(root.join(".git")).map_err(|error| error.to_string())?;
    const PACKAGE_MANIFEST: &str = concat!(
        include_str!(
            "../../../fixtures/rust-verdict-corpus/subjects/authored-lib-trybuild/Cargo.toml"
        ),
        "\n[workspace]\nmembers = [\".\"]\nresolver = \"2\"\n"
    );
    let files = [
        ("Cargo.toml", PACKAGE_MANIFEST),
        (
            "src/lib.rs",
            include_str!(
                "../../../fixtures/rust-verdict-corpus/subjects/authored-lib-trybuild/src/lib.rs.txt"
            ),
        ),
        (
            "tests/ui.rs",
            include_str!(
                "../../../fixtures/rust-verdict-corpus/subjects/authored-lib-trybuild/tests/ui.rs.txt"
            ),
        ),
        (
            "tests/ui/pass_parity.rs",
            include_str!(
                "../../../fixtures/rust-verdict-corpus/subjects/authored-lib-trybuild/tests/ui/pass_parity.rs.txt"
            ),
        ),
        (
            "tests/ui/fail_frame_len.rs",
            include_str!(
                "../../../fixtures/rust-verdict-corpus/subjects/authored-lib-trybuild/tests/ui/fail_frame_len.rs.txt"
            ),
        ),
        (
            "tests/ui/fail_frame_len.stderr",
            include_str!(
                "../../../fixtures/rust-verdict-corpus/subjects/authored-lib-trybuild/tests/ui/fail_frame_len.stderr"
            ),
        ),
        (
            "tests/ui/fail_port_type.rs",
            include_str!(
                "../../../fixtures/rust-verdict-corpus/subjects/authored-lib-trybuild/tests/ui/fail_port_type.rs.txt"
            ),
        ),
        (
            "tests/ui/fail_port_type.stderr",
            include_str!(
                "../../../fixtures/rust-verdict-corpus/subjects/authored-lib-trybuild/tests/ui/fail_port_type.stderr"
            ),
        ),
    ];
    for (relative, contents) in files {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(path, contents).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn owner_finding(root: &Path, diff_text: &str, owner: &str) -> Result<Value, String> {
    findings(root, diff_text)?
        .into_iter()
        .find(|finding| {
            finding["canonical_gap"]["owner"] == owner && finding["probe"]["expression"].is_string()
        })
        .ok_or_else(|| format!("missing {owner} finding"))
}

fn findings(root: &Path, diff_text: &str) -> Result<Vec<Value>, String> {
    let diff = root.join("change.diff");
    std::fs::write(&diff, diff_text).map_err(|error| error.to_string())?;
    let report = check_workspace(CheckInput {
        root: root.to_path_buf(),
        diff_file: Some(diff),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    json["findings"]
        .as_array()
        .cloned()
        .ok_or_else(|| "missing findings".to_string())
}

#[test]
fn selected_trybuild_pass_file_credits_the_changed_owner() -> Result<(), String> {
    let scratch = isolated_scratch("trybuild-pass-credit");
    materialize_trybuild_subject(&scratch.0)?;
    let diff = include_str!(
        "../../../fixtures/rust-verdict-corpus/cases/lib-trybuild-pass-file-runs-assert.diff"
    );
    let finding = owner_finding(&scratch.0, diff, "parity_bit")?;
    if finding["classification"] == "no_static_path" {
        return Err(format!(
            "expected static reach from trybuild pass file, got {finding}"
        ));
    }
    if finding["ripr"]["reach"]["state"] != "yes" {
        return Err(format!(
            "trybuild pass selection must establish reach credit: {}",
            finding["ripr"]["reach"]
        ));
    }
    let related = finding["related_tests"]
        .as_array()
        .ok_or_else(|| "missing related_tests".to_string())?;
    if !related.iter().any(|row| {
        row["file"].as_str() == Some("tests/ui/pass_parity.rs")
            && row["relation_reason"] == "direct_owner_call"
    }) {
        return Err(format!(
            "pass fixture must appear as a related direct_owner_call: {related:?}"
        ));
    }
    Ok(())
}

#[test]
fn compile_fail_fixture_does_not_credit_runtime_behavior() -> Result<(), String> {
    let scratch = isolated_scratch("trybuild-compile-fail-control");
    materialize_trybuild_subject(&scratch.0)?;
    let diff = include_str!(
        "../../../fixtures/rust-verdict-corpus/cases/lib-trybuild-compile-fail-type-only.diff"
    );
    let finding = owner_finding(&scratch.0, diff, "default_port")?;
    if finding["classification"] != "no_static_path" {
        return Err(format!(
            "compile-fail stderr must not credit unrelated runtime behavior: {finding}"
        ));
    }
    if finding["ripr"]["reach"]["state"] == "yes" {
        return Err(format!(
            "compile-fail fixtures must not register pass-style reach: {finding}"
        ));
    }
    Ok(())
}

/// The related test files of a change to `discount`, whose only test is the
/// `tests/ui/pass_a.rs` that `runner` selects.
fn files_related_to_discount(
    label: &str,
    runner: &str,
    pass_file: &str,
) -> Result<Vec<String>, String> {
    let scratch = isolated_scratch(label);
    let root = &scratch.0;
    std::fs::create_dir_all(root.join(".git")).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(root.join("tests/ui")).map_err(|error| error.to_string())?;
    let runner =
        format!("#[test]\nfn ui() {{\n    let t = trybuild::TestCases::new();\n    {runner}\n}}\n");
    for (path, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dev-dependencies]\ntrybuild = \"1\"\n",
        ),
        (
            "src/lib.rs",
            "pub fn discount(x: i64) -> i64 {\n    if x > 100 {\n        x - 10\n    } else {\n        x\n    }\n}\n",
        ),
        ("tests/ui.rs", runner.as_str()),
        ("tests/ui/pass_a.rs", pass_file),
    ] {
        std::fs::write(root.join(path), text).map_err(|error| error.to_string())?;
    }
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn discount(x: i64) -> i64 {\n-    if x >= 100 {\n+    if x > 100 {\n         x - 10\n";
    let findings = findings(root, diff)?;
    let [finding] = findings.as_slice() else {
        return Err(format!("{label}: expected one finding, got {findings:?}"));
    };
    let related = finding["related_tests"].as_array().into_iter().flatten();
    Ok(related
        .filter_map(|test| test["file"].as_str().map(str::to_string))
        .collect())
}

const PASS_RUNNER: &str = "t.pass(\"tests/ui/pass_*.rs\");";

#[test]
fn the_word_test_in_a_selected_pass_file_keeps_its_credit() -> Result<(), String> {
    for (label, pass_file) in [
        (
            "trybuild-word-none",
            "fn main() {\n    assert_eq!(p::discount(100), 90);\n}\n",
        ),
        (
            "trybuild-word-local",
            "fn main() {\n    let latest = p::discount(100);\n    assert_eq!(latest, 90);\n}\n",
        ),
        (
            "trybuild-word-comment",
            "// a test of the limit\nfn main() {\n    assert_eq!(p::discount(100), 90);\n}\n",
        ),
    ] {
        let related = files_related_to_discount(label, PASS_RUNNER, pass_file)?;
        assert_eq!(related, ["tests/ui/pass_a.rs"], "{label}");
    }
    Ok(())
}

#[test]
fn a_file_trybuild_does_not_run_gets_no_credit_for_the_word_test() -> Result<(), String> {
    let body = "fn main() {\n    let latest = p::discount(100);\n    assert_eq!(latest, 90);\n}\n";
    let own_test =
        "fn main() {}\n\n#[test]\nfn limit() {\n    assert_eq!(p::discount(100), 90);\n}\n";
    for (label, runner, pass_file) in [
        (
            "trybuild-word-unselected",
            "t.pass(\"tests/ui/ok_*.rs\");",
            body,
        ),
        (
            "trybuild-word-compile-fail",
            "t.compile_fail(\"tests/ui/pass_*.rs\");",
            body,
        ),
        ("trybuild-word-own-test", PASS_RUNNER, own_test),
    ] {
        let related = files_related_to_discount(label, runner, pass_file)?;
        assert_eq!(related, Vec::<String>::new(), "{label}");
    }
    Ok(())
}

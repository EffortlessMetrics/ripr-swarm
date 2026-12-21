//! #6646: trybuild pass files selected by a qualified runner contribute
//! assertion oracles; compile-fail stderr pins do not.
use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(std::path::PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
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
        .ok_or_else(|| "missing findings".to_string())?
        .iter()
        .find(|finding| {
            finding["canonical_gap"]["owner"] == owner && finding["probe"]["expression"].is_string()
        })
        .cloned()
        .ok_or_else(|| format!("missing {owner} finding"))
}

#[test]
fn selected_trybuild_pass_file_credits_the_changed_owner() -> Result<(), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(PathBuf::from("/tmp").join(format!(
        "ripr-trybuild-pass-credit-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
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
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(PathBuf::from("/tmp").join(format!(
        "ripr-trybuild-compile-fail-control-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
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

#[test]
fn advisory_trybuild_fixture_disclosure_is_unchanged() -> Result<(), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(PathBuf::from("/tmp").join(format!(
        "ripr-trybuild-disclosure-still-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    materialize_trybuild_subject(&scratch.0)?;
    let diff = "diff --git a/tests/ui/pass_parity.rs b/tests/ui/pass_parity.rs\n--- a/tests/ui/pass_parity.rs\n+++ b/tests/ui/pass_parity.rs\n@@ -1,2 +1,2 @@\n fn main() {\n-    assert_eq!(lib_trybuild::parity_bit(0b1011), 1);\n+    assert_eq!(lib_trybuild::parity_bit(0b1011), 1);\n";
    let diff_path = scratch.0.join("fixture.diff");
    std::fs::write(&diff_path, diff).map_err(|error| error.to_string())?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .arg("check")
        .arg("--root")
        .arg(&scratch.0)
        .arg("--diff")
        .arg(&diff_path)
        .args(["--mode", "fast", "--format", "json"])
        .output()
        .map_err(|error| format!("spawn ripr check: {error}"))?;
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    if !stderr.contains(
        "changed trybuild fixture file(s) under tests/ui were not analyzed as test oracles",
    ) {
        return Err(format!(
            "disclosure line must remain advisory on stderr: {stderr}"
        ));
    }
    Ok(())
}

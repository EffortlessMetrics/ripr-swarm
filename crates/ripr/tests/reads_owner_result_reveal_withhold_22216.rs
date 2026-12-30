//! #22216 follow-up: `reads_owner_result` must not bypass reveal withhold rules
//! (untouched-field reads, non-observed match arms, etc.) via a blanket
//! `has_token_match` promotion on `DirectOwnerCall`.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn related_exposure(
    lib: &str,
    diff: &str,
    body: &str,
    pick: impl FnMut(&ripr::domain::Finding) -> bool,
) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = Scratch(std::env::temp_dir().join(format!(
        "ripr-reads-owner-reveal-withhold-22216-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    std::fs::create_dir_all(root.0.join("src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(root.0.join("tests")).map_err(|e| e.to_string())?;
    std::fs::write(
        root.0.join("Cargo.toml"),
        "[package]\nname = \"w\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(root.0.join("src/lib.rs"), lib).map_err(|e| e.to_string())?;
    std::fs::write(
        root.0.join("tests/t.rs"),
        format!("use w::*;\n\n#[test]\nfn t() {{\n    {body}\n}}\n"),
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(root.0.join("diff.patch"), diff).map_err(|e| e.to_string())?;
    let output = check_workspace(CheckInput {
        root: root.0.clone(),
        diff_file: Some(root.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|e| e.to_string())?;
    let findings = output.findings;
    let finding = findings
        .into_iter()
        .find(pick)
        .ok_or_else(|| "expected finding on the changed subject".to_string())?;
    Ok(finding.class)
}

fn assert_below_exposed(class: ExposureClass, label: &str) -> Result<(), String> {
    assert_ne!(
        class,
        ExposureClass::Exposed,
        "{label}: reads_owner_result must not bypass reveal withhold rules"
    );
    Ok(())
}

/// Retries change; assertion only reads the unchanged `name` field (#22216 review).
#[test]
fn build_name_field_only_withholds_retries_change() -> Result<(), String> {
    const LIB: &str = "#[derive(Debug, PartialEq)]\npub struct Config { pub retries: u32, pub name: String }\n\npub fn build(n: u32) -> Config {\n    Config {\n        retries: n + 1,\n        name: \"x\".into(),\n    }\n}\n";
    const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -5,7 +5,7 @@ pub struct Config { pub retries: u32, pub name: String }\n \n pub fn build(n: u32) -> Config {\n     Config {\n-        retries: n + 1,\n+        retries: 1 + n,\n         name: \"x\".into(),\n     }\n }\n";
    let class = related_exposure(LIB, DIFF, "assert_eq!(build(3).name, \"x\");", |f| {
        f.probe.family == ProbeFamily::FieldConstruction && f.probe.expression.contains("retries")
    })?;
    assert_below_exposed(class, "build_name_field")
}

/// Early-return path is asserted; the changed tail is not (#22216 review).
#[test]
fn own_true_assertion_withholds_changed_tail() -> Result<(), String> {
    const LIB: &str = "pub fn own(x: bool) -> String {\n    if x {\n        return format!(\"_{}\", \"a\");\n    }\n    format!(\"tail_{}\", \"z\")\n}\n";
    const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -3,5 +3,5 @@ pub fn own(x: bool) -> String {\n     if x {\n         return format!(\"_{}\", \"a\");\n     }\n-    format!(\"tail_{}\", \"z\")\n+    format!(\"tail_{}\", \"y\")\n }\n";
    let class = related_exposure(LIB, DIFF, "assert_eq!(own(true), \"_a\");", |f| {
        f.probe.family == ProbeFamily::CallDeletion
            && f.probe.owner.as_ref().is_some_and(|o| o.0.contains("own"))
    })?;
    assert_below_exposed(class, "own_true")
}

/// New match arm; assertion exercises only the added arm (#22216 review).
#[test]
fn own_match_arm_c_only_withholds_arm_edit() -> Result<(), String> {
    const LIB: &str = "#[derive(Debug, PartialEq)]\npub enum E { X }\npub fn own(s: &str) -> Result<(), E> {\n    match s {\n        \"b\" => Err(E::X),\n        _ => Err(E::X),\n    }\n}\n";
    const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -4,6 +4,7 @@ pub enum E { X }\n pub fn own(s: &str) -> Result<(), E> {\n     match s {\n         \"b\" => Err(E::X),\n+        \"c\" => Err(E::X),\n         _ => Err(E::X),\n     }\n }\n";
    let class = related_exposure(LIB, DIFF, "assert_eq!(own(\"c\"), Err(E::X));", |f| {
        f.probe.family == ProbeFamily::MatchArm
    })?;
    assert_below_exposed(class, "match_arm_c")
}

/// Constructor scaling hides the method multiplier change (#22216 review).
#[test]
fn size_parser_whole_value_withholds_multiplier_edit() -> Result<(), String> {
    const LIB: &str = "use std::str::FromStr;\n\n#[derive(Debug, PartialEq)]\npub struct Size(u64);\n\nimpl FromStr for Size {\n    type Err = ();\n    fn from_str(s: &str) -> Result<Self, Self::Err> {\n        Ok(Size(s.len() as u64 * 2))\n    }\n}\n\nimpl Size {\n    pub fn size(&self) -> u64 {\n        self.0 * 20\n    }\n}\n";
    const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -12,7 +12,7 @@ impl FromStr for Size {\n \n impl Size {\n     pub fn size(&self) -> u64 {\n-        self.0 * 20\n+        self.0 * 10\n     }\n }\n";
    let class = related_exposure(
        LIB,
        DIFF,
        "assert_eq!(\"m\".parse::<Size>().unwrap().size(), 40);",
        |f| f.probe.expression.contains("* 10") || f.probe.expression.contains("* 20"),
    )?;
    assert_below_exposed(class, "size_multiplier")
}

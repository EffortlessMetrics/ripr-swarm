#![cfg(feature = "lang-rust")]
//! #14820 production path: the real producer marks a changed owner that
//! nothing in the workspace calls, and `check --format agent` lists it as a
//! gap naming that owner. One non-test caller withholds the marker.
//! #14919: the human and JSON surfaces read the same run as a test gap too.

use ripr::{CheckInput, ExposureClass, Finding, OutputFormat, check_workspace, render_check};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

const SOURCE: &str =
    include_str!("../../../fixtures/rust_uncalled_owner_same_file_tests/input/src/lib.rs");
const MANIFEST: &str =
    include_str!("../../../fixtures/rust_uncalled_owner_same_file_tests/input/Cargo.toml");
const DIFF: &str = include_str!("../../../fixtures/rust_uncalled_owner_same_file_tests/diff.patch");
const MARKER: &str = "(unreferenced in workspace)";

struct Workspace(PathBuf);

impl Workspace {
    fn new(extra_source: &str) -> Result<Self, String> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-agent-unreferenced-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        let workspace = Self(root);
        workspace.write("Cargo.toml", MANIFEST)?;
        workspace.write("src/lib.rs", &format!("{SOURCE}{extra_source}"))?;
        workspace.write("diff.patch", DIFF)?;
        Ok(workspace)
    }

    fn write(&self, relative: &str, text: &str) -> Result<(), String> {
        std::fs::write(Path::new(&self.0).join(relative), text).map_err(|error| error.to_string())
    }

    fn agent(&self) -> Result<(String, Vec<Finding>), String> {
        let output = check_workspace(CheckInput {
            root: self.0.clone(),
            diff_file: Some(self.0.join("diff.patch")),
            ..CheckInput::default()
        })?;
        let text = render_check(&output, &OutputFormat::Agent)?;
        Ok((text, output.findings))
    }

    fn surfaces(&self) -> Result<[String; 3], String> {
        let output = check_workspace(CheckInput {
            root: self.0.clone(),
            diff_file: Some(self.0.join("diff.patch")),
            ..CheckInput::default()
        })?;
        // `canonical_next_action` is attached by the CLI JSON adapter, so the
        // JSON surface is read from the real binary on the same workspace.
        let cli = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(["check", "--format", "json", "--root"])
            .arg(&self.0)
            .arg("--diff")
            .arg(self.0.join("diff.patch"))
            .output()
            .map_err(|error| format!("spawn ripr check: {error}"))?;
        Ok([
            render_check(&output, &OutputFormat::Agent)?,
            render_check(&output, &OutputFormat::Human)?,
            String::from_utf8_lossy(&cli.stdout).into_owned(),
        ])
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn producer_marked_unreferenced_owner_reaches_the_agent_gap_row() -> Result<(), String> {
    let (text, findings) = Workspace::new("")?.agent()?;
    assert!(!findings.is_empty(), "{text}");
    assert!(
        findings
            .iter()
            .all(|finding| finding.class == ExposureClass::NoStaticPath
                && finding.ripr.reach.summary.ends_with(MARKER)
                && finding.is_unreferenced_no_static_path()),
        "{findings:#?}"
    );
    assert!(
        text.contains(&format!(" gaps={} ", findings.len())),
        "{text}"
    );
    assert!(
        text.contains(
            "missing=no test calls `untested_rounding`; assert its exact result in a new test|"
        ),
        "{text}"
    );
    assert!(!text.contains("\nstop="), "{text}");
    Ok(())
}

#[test]
fn a_non_test_caller_withholds_the_uncalled_owner_gap() -> Result<(), String> {
    let caller = "\npub fn rounded_total(cents: u32) -> u32 {\n    untested_rounding(cents)\n}\n";
    let (text, findings) = Workspace::new(caller)?.agent()?;
    assert!(!findings.is_empty(), "{text}");
    assert!(
        findings
            .iter()
            .all(|finding| !finding.is_unreferenced_no_static_path()
                && !finding.ripr.reach.summary.ends_with(MARKER)),
        "{findings:#?}"
    );
    // The caller sits beside the same-file tests, so ripr reads it as a weak
    // path; whatever the class, the uncalled-owner hint is withheld.
    assert!(!text.contains("no test calls"), "{text}");
    Ok(())
}

#[test]
fn agent_human_and_json_agree_the_uncalled_owner_is_a_gap() -> Result<(), String> {
    let [agent, human, json] = Workspace::new("")?.surfaces()?;
    assert!(
        agent.contains("no test calls `untested_rounding`"),
        "{agent}"
    );
    assert!(
        human.contains("State: a test gap to inspect or repair"),
        "{human}"
    );
    assert!(
        !human.contains("ripr cannot tell from reading the code"),
        "{human}"
    );
    let value: serde_json::Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    let stop = &value["canonical_next_action"]["stop"];
    assert_eq!(stop["case"], "top_gap", "{json}");
    Ok(())
}

#[test]
fn a_named_owner_keeps_its_static_limit_on_the_human_surface() -> Result<(), String> {
    // A comment naming the owner withholds the producer marker; the finding
    // is then an ordinary no-static-path limit everywhere (fail-closed).
    let mention = "\n// untested_rounding is exercised by the billing service\n";
    let [agent, human, json] = Workspace::new(mention)?.surfaces()?;
    assert!(!agent.contains("no test calls"), "{agent}");
    assert!(!human.contains("State: a test gap"), "{human}");
    assert!(
        human.contains("State: a possible test gap (no test path found)"),
        "{human}"
    );
    let value: serde_json::Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    assert_eq!(
        value["canonical_next_action"]["stop"]["case"], "static_limited",
        "{json}"
    );
    Ok(())
}

/// #17440: a main function calls the changed owner, so the owner is not
/// unreferenced. Only the complete workspace index distinguishes a first
/// Rust test from an unrelated existing test or an omitted test file.
#[test]
fn first_test_guidance_requires_an_empty_complete_rust_index() -> Result<(), String> {
    let workspace = Workspace::new("")?;
    let source = "fn main() { println!(\"{}\", discount(110)); }\n\nfn discount(amount: u32) -> u32 {\n    if amount > 100 { 10 } else { 0 }\n}\n";
    let patch = "diff --git a/src/main.rs b/src/main.rs\n--- a/src/main.rs\n+++ b/src/main.rs\n@@ -3,3 +3,3 @@\n fn discount(amount: u32) -> u32 {\n-    if amount > 90 { 10 } else { 0 }\n+    if amount > 100 { 10 } else { 0 }\n }\n";
    workspace.write("src/lib.rs", "")?;
    workspace.write("src/main.rs", source)?;
    workspace.write("diff.patch", patch)?;
    let run = |include_unchanged_tests| -> Result<_, String> {
        let output = check_workspace(CheckInput {
            root: workspace.0.clone(),
            diff_file: Some(workspace.0.join("diff.patch")),
            include_unchanged_tests,
            ..CheckInput::default()
        })?;
        if output.findings.is_empty() {
            return Err("expected a finding for the changed discount boundary".into());
        }
        render_check(&output, &OutputFormat::Human)
    };
    let first = run(true)?;
    if !first.contains("State: ripr found no Rust tests in the analyzed workspace")
        || !first.contains("write a first Rust test for `discount`")
        || first.contains("existing tests before adding")
        || first.contains("A test may already exercise")
    {
        return Err(format!("unexpected first-test guidance: {first}"));
    }
    for disabled_test in [
        "#[cfg(any())]\n#[test]\nfn hidden() {}\n",
        "mod helpers { #[cfg(any())] #[test] fn hidden() {} }\n",
    ] {
        workspace.write("src/lib.rs", disabled_test)?;
        let disabled = run(true)?;
        if disabled.contains("first Rust test") || disabled.contains("found no Rust tests") {
            return Err(format!("disabled test treated as absent: {disabled}"));
        }
    }
    workspace.write("src/lib.rs", "")?;
    std::fs::create_dir(workspace.0.join("benches")).map_err(|e| e.to_string())?;
    workspace.write("benches/price.rs", "fn main() {}\n")?;
    let bench = run(true)?;
    if bench.contains("first Rust test") || bench.contains("found no Rust tests") {
        return Err(format!("bench harness treated as absent: {bench}"));
    }
    std::fs::remove_file(workspace.0.join("benches/price.rs")).map_err(|e| e.to_string())?;
    std::fs::create_dir(workspace.0.join("tests")).map_err(|e| e.to_string())?;
    workspace.write("tests/unrelated.rs", "#[test]\nfn smoke() {}\n")?;
    for include_unchanged_tests in [true, false] {
        let existing = run(include_unchanged_tests)?;
        if existing.contains("found no Rust tests") || existing.contains("first Rust test") {
            return Err(format!(
                "existing or omitted test treated as absent: {existing}"
            ));
        }
    }
    Ok(())
}

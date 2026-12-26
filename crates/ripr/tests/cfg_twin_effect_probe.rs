//! #20366: a call or side-effect probe in a function that has a same-path
//! `cfg` twin asks the shared `owner_may_be_swapped` gate, as a returned
//! tail does (#15104, #15198). The twin a test build compiles out is in no
//! test binary, so a deleted call in it is noticed by no test, whichever
//! probe family reads the line. Found on `email_address`
//! (`impl From<EmailAddress> for String`, `feature = "zeroize"` twin).

use ripr::domain::StageState;
use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, patch: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-cfg-twin-effect-probe-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"cfg-twin-effect\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), lib)
            .map_err(|error| format!("write src/lib.rs failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), patch)
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root })
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        Ok(output.findings)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

/// A patch whose new side is `production` and whose old side held `removed`
/// as one more line just before line `before_line`.
fn patch_restoring_line(production: &str, before_line: usize, removed: &str) -> String {
    let lines: Vec<&str> = production.lines().collect();
    let total = lines.len();
    let mut body = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{} +1,{total} @@\n",
        total + 1
    );
    for (index, text) in lines.iter().enumerate() {
        if index + 1 == before_line {
            body.push_str(&format!("-{removed}\n"));
        }
        body.push_str(&format!(" {text}\n"));
    }
    body
}

/// The call and side-effect findings for the line deleted from `production`.
fn effect_findings(
    production: &str,
    tests: &str,
    before_line: usize,
    removed: &str,
) -> Result<Vec<Finding>, String> {
    let lib = format!("{production}\n{tests}");
    let patch = patch_restoring_line(production, before_line, removed);
    let findings = TempRepo::create(&lib, &patch)?.findings()?;
    let effects: Vec<Finding> = findings
        .iter()
        .filter(|finding| {
            matches!(
                finding.probe.family,
                ProbeFamily::CallDeletion | ProbeFamily::SideEffect
            )
        })
        .cloned()
        .collect();
    if effects.is_empty() {
        return Err(format!(
            "premise: a call_deletion or side_effect finding for the deleted line, got {findings:?}"
        ));
    }
    Ok(effects)
}

fn assert_credited(
    production: &str,
    tests: &str,
    before_line: usize,
    removed: &str,
) -> Result<(), String> {
    let effects = effect_findings(production, tests, before_line, removed)?;
    assert!(
        effects
            .iter()
            .any(|finding| finding.class == ExposureClass::Exposed),
        "{effects:?}"
    );
    for finding in &effects {
        assert!(
            !finding.ripr.propagate.summary.contains("cfg_gated_owner"),
            "{finding:?}"
        );
    }
    Ok(())
}

fn assert_not_credited(
    production: &str,
    tests: &str,
    before_line: usize,
    removed: &str,
) -> Result<(), String> {
    for finding in effect_findings(production, tests, before_line, removed)? {
        assert_eq!(
            finding.class,
            ExposureClass::PropagationUnknown,
            "{finding:?}"
        );
        assert_eq!(
            finding.ripr.propagate.state,
            StageState::Unknown,
            "{finding:?}"
        );
        assert!(
            finding.ripr.propagate.summary.contains("cfg_gated_owner"),
            "{finding:?}"
        );
        assert_eq!(finding.ripr.reach.state, StageState::Yes, "{finding:?}");
    }
    Ok(())
}

const PUSH_TESTS: &str = "
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pushes_twice() {
        let mut v = vec![];
        push_twice(&mut v, 4);
        assert_eq!(v, vec![4, 4]);
    }
}
";

const PUSH: &str = "    v.push(x);";

/// With no twin the deleted push is credited: the premise of every control
/// below.
#[test]
fn deleted_push_plain_control_keeps_credit() -> Result<(), String> {
    let production = "pub fn push_twice(v: &mut Vec<u32>, x: u32) {\n    v.push(x);\n}";
    assert_credited(production, PUSH_TESTS, 2, PUSH)
}

/// Main read this one `exposed`: the test runs the `cfg(test)` twin, which
/// still pushes twice.
#[test]
fn deleted_push_in_the_compiled_out_twin_is_not_credited() -> Result<(), String> {
    let production = "#[cfg(not(test))]\npub fn push_twice(v: &mut Vec<u32>, x: u32) {\n    v.push(x);\n}\n\n#[cfg(test)]\npub fn push_twice(v: &mut Vec<u32>, x: u32) {\n    v.push(x);\n    v.push(x);\n}";
    assert_not_credited(production, PUSH_TESTS, 3, PUSH)
}

/// A gate the reading cannot settle withholds the twin the tests do run as
/// well: which copy a test build holds is not established.
#[test]
fn deleted_push_in_a_target_gated_twin_is_not_credited() -> Result<(), String> {
    let production = "#[cfg(unix)]\npub fn push_twice(v: &mut Vec<u32>, x: u32) {\n    v.push(x);\n}\n\n#[cfg(not(unix))]\npub fn push_twice(v: &mut Vec<u32>, x: u32) {\n    v.push(x);\n    v.push(x);\n}";
    assert_not_credited(production, PUSH_TESTS, 3, PUSH)
}

/// A gated owner with no twin in its file: nothing can run in its place. A
/// same-named function on another path is not a twin, though the file spells
/// `fn push_twice` twice.
#[test]
fn deleted_push_without_a_same_path_twin_keeps_credit() -> Result<(), String> {
    let production = "#[cfg(unix)]\npub fn push_twice(v: &mut Vec<u32>, x: u32) {\n    v.push(x);\n}\n\npub mod other {\n    pub fn push_twice(v: &mut Vec<u32>, x: u32) {\n        v.push(x);\n        v.push(x);\n    }\n}";
    assert_credited(production, PUSH_TESTS, 3, PUSH)
}

/// The `email_address` shape: the `From` impl's gated copy loses its call.
#[test]
fn deleted_call_in_a_compiled_out_from_impl_twin_is_not_credited() -> Result<(), String> {
    let production = "#[derive(Clone)]\npub struct Email(String);\n\nimpl From<Email> for String {\n    #[cfg(test)]\n    fn from(email: Email) -> Self {\n        email.0\n    }\n\n    #[cfg(not(test))]\n    fn from(email: Email) -> Self {\n        Default::default()\n    }\n}";
    let tests = "
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn converts() {
        let email = Email(String::from(\"a@b.c\"));
        assert_eq!(String::from(email.clone()), String::from(\"a@b.c\"));
    }
}
";
    let lib = format!("{production}\n{tests}");
    let patch = "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -10,5 +10,5 @@\n     #[cfg(not(test))]\n     fn from(email: Email) -> Self {\n-        email.0.clone()\n+        Default::default()\n     }\n }\n";
    let findings = TempRepo::create(&lib, patch)?.findings()?;
    assert!(
        findings
            .iter()
            .any(|finding| finding.probe.family == ProbeFamily::CallDeletion),
        "premise: a call_deletion finding for the removed clone, got {findings:?}"
    );
    for finding in &findings {
        assert_eq!(
            finding.class,
            ExposureClass::PropagationUnknown,
            "{finding:?}"
        );
        assert!(
            finding.ripr.propagate.summary.contains("cfg_gated_owner"),
            "{finding:?}"
        );
    }
    Ok(())
}

//! #21216: `ripr gate check` reads `ripr.toml` from the change it judges. A
//! change that hides its own gap through that file keeps exit 0, because
//! configured scope never blocks, but the decision names what was hidden and
//! never reads `pass`.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

const EXCLUDE: &str = "[languages.rust]\ngenerated_file_patterns = [\"**/lib.rs\"]\n";
const SEVERITY: &str = "[severity.seams]\nweakly_gripped = \"off\"\n";
const OVERRIDE: &str =
    "[[overrides]]\npath = \"src/**\"\n[overrides.severity.seams]\nweakly_gripped = \"off\"\n";
const HARMLESS: &str = "[severity.seams]\nweakly_gripped = \"warning\"\n";

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Decision {
    exit: Option<i32>,
    document: Value,
}

impl Decision {
    fn status(&self) -> &str {
        self.document["status"].as_str().unwrap_or("<none>")
    }

    fn warns(&self, needle: &str) -> bool {
        self.document["warnings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|warning| warning.contains(needle))
    }

    /// Files of the decisions that severity settings switched off.
    fn switched_off(&self) -> Vec<&str> {
        self.document["decisions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|decision| decision["evidence"]["configured_off"] == true)
            .filter_map(|decision| decision["placement"]["path"].as_str())
            .collect()
    }
}

fn write(root: &Path, path: &str, text: &str) -> Result<(), String> {
    let path = root.join(path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("{parent:?}: {error}"))?;
    }
    std::fs::write(&path, text).map_err(|error| format!("{path:?}: {error}"))
}

fn commit(root: &Path, message: &str) -> Result<(), String> {
    fixture_git_ok(root, &["add", "-A"])?;
    fixture_git_ok(
        root,
        &[
            "-c",
            "user.name=RIPR test",
            "-c",
            "user.email=ripr@example.invalid",
            "commit",
            "-m",
            message,
        ],
    )
}

fn library(comparison: &str) -> String {
    format!(
        "pub fn surcharge(amount: u64) -> u64 {{\n    if amount {comparison} 100 {{ amount + 7 }} else {{ amount }}\n}}\n\n#[cfg(test)]\nmod tests {{\n    #[test]\n    fn extremes() {{\n        assert_eq!(super::surcharge(500), 507);\n        assert_eq!(super::surcharge(5), 5);\n    }}\n}}\n"
    )
}

/// Judges a change that moves the boundary of the crate in `member` without a
/// test for it. `before` and `after` are the `ripr.toml` at the repository top
/// on each side of the change.
fn judge(
    member: &str,
    before: Option<&str>,
    after: Option<&str>,
    mode: &str,
) -> Result<Decision, String> {
    judge_with_policy(member, before, after, mode, None)
}

/// A policy file handed to the gate: its flag, path and text, and whether the
/// base already has it.
struct Policy<'a> {
    flag: &'a str,
    path: &'a str,
    text: &'a str,
    on_base: bool,
}

fn judge_with_policy(
    member: &str,
    before: Option<&str>,
    after: Option<&str>,
    mode: &str,
    policy: Option<&Policy<'_>>,
) -> Result<Decision, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-gate-config-withheld-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let top = fixture.0.as_path();
    let root = top.join(member);
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(&root, "src/lib.rs", &library(">"))?;
    write(top, ".gitignore", "target/\n")?;
    if let Some(before) = before {
        write(top, "ripr.toml", before)?;
    }
    if let Some(policy) = policy.filter(|policy| policy.on_base) {
        write(&root, policy.path, policy.text)?;
    }
    fixture_git_ok(top, &["init"])?;
    fixture_git_ok(top, &["config", "core.autocrlf", "false"])?;
    commit(top, "base")?;
    write(&root, "src/lib.rs", &library(">="))?;
    match after {
        Some(after) => write(top, "ripr.toml", after)?,
        None if before.is_some() => std::fs::remove_file(top.join("ripr.toml"))
            .map_err(|error| format!("remove ripr.toml: {error}"))?,
        None => {}
    }
    if let Some(policy) = policy {
        write(&root, policy.path, policy.text)?;
    }
    commit(top, "move the boundary")?;

    let mut args = vec!["gate", "check", "--base", "HEAD~1", "--mode", mode];
    if mode == "calibrated-gate" {
        // The mode refuses to run without one.
        write(
            &root,
            "target/baseline.json",
            "{\"schema_version\":\"0.1\",\"tool\":\"ripr\",\"kind\":\"gate_baseline\",\"entries\":[]}",
        )?;
        args.extend(["--baseline", "target/baseline.json"]);
    }
    if let Some(policy) = policy {
        args.extend([policy.flag, policy.path]);
    }
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&root)
        .env("RIPR_CACHE_DIR", top.join("target/cache"))
        .args(&args)
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    let path = root.join("target/ripr/reports/gate-decision.json");
    let text = std::fs::read_to_string(&path).map_err(|error| {
        format!(
            "{path:?}: {error}\n{}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    Ok(Decision {
        exit: output.status.code(),
        document: serde_json::from_str(&text).map_err(|error| format!("{path:?}: {error}"))?,
    })
}

#[test]
fn a_gap_the_change_hides_through_ripr_toml_is_named_and_never_passes() -> Result<(), String> {
    // The subject: without any configuration this change blocks.
    let control = judge("", None, None, "acknowledgeable")?;
    assert_eq!(control.exit, Some(3), "{:#}", control.document);
    assert!(!control.warns("config_"), "{:#}", control.document);

    for mode in ["acknowledgeable", "calibrated-gate"] {
        let excluded = judge("", None, Some(EXCLUDE), mode)?;
        assert_eq!(excluded.exit, Some(0), "{mode}: {:#}", excluded.document);
        assert_eq!(excluded.status(), "advisory", "{mode}");
        assert!(
            excluded.warns("config_excluded_files") && excluded.warns("`src/lib.rs`"),
            "{mode}: {:#}",
            excluded.document
        );
        assert!(excluded.warns("range changes `ripr.toml`"), "{mode}");
    }

    for settings in [SEVERITY, OVERRIDE] {
        let off = judge("", None, Some(settings), "acknowledgeable")?;
        assert_eq!(off.exit, Some(0), "{:#}", off.document);
        assert_eq!(off.status(), "advisory", "{settings}");
        assert_eq!(off.switched_off(), ["src/lib.rs"], "{:#}", off.document);
        assert!(off.warns("range changes `ripr.toml`"), "{settings}");
    }
    Ok(())
}

#[test]
fn settings_already_on_the_base_name_the_gap_without_claiming_a_change() -> Result<(), String> {
    let off = judge("", Some(SEVERITY), Some(SEVERITY), "acknowledgeable")?;
    assert_eq!(off.status(), "advisory", "{:#}", off.document);
    assert_eq!(off.switched_off(), ["src/lib.rs"], "{:#}", off.document);
    assert!(!off.warns("config_changed_files"), "{:#}", off.document);

    let excluded = judge("", Some(EXCLUDE), Some(EXCLUDE), "acknowledgeable")?;
    assert_eq!(excluded.status(), "advisory", "{:#}", excluded.document);
    assert!(excluded.warns("config_excluded_files"));
    assert!(!excluded.warns("config_changed_files"));
    Ok(())
}

#[test]
fn a_settings_change_that_hides_nothing_still_blocks() -> Result<(), String> {
    for (before, after) in [(None, Some(HARMLESS)), (Some(SEVERITY), None)] {
        let decision = judge("", before, after, "acknowledgeable")?;
        assert_eq!(decision.exit, Some(3), "{:#}", decision.document);
        assert!(
            decision.warns("range changes `ripr.toml`"),
            "{:#}",
            decision.document
        );
    }
    Ok(())
}

#[test]
fn a_changed_ripr_toml_above_the_analyzed_root_is_named() -> Result<(), String> {
    let decision = judge("crates/demo", None, Some(SEVERITY), "acknowledgeable")?;
    assert_eq!(decision.switched_off(), ["src/lib.rs"]);
    assert!(
        decision.warns("range changes `../../ripr.toml`"),
        "{:#}",
        decision.document
    );
    let removed = judge("crates/demo", Some(SEVERITY), None, "acknowledgeable")?;
    assert_eq!(removed.exit, Some(3), "{:#}", removed.document);
    assert!(
        removed.warns("range changes `../../ripr.toml`"),
        "{:#}",
        removed.document
    );
    Ok(())
}

/// A policy file that comes with the change is named; the same file on the
/// base is not (#17514).
#[test]
fn a_policy_file_the_change_brings_is_named() -> Result<(), String> {
    const WARNING: &str = "the evaluated range changes a policy file this gate reads";
    let baseline =
        "{\"schema_version\":\"0.1\",\"tool\":\"ripr\",\"kind\":\"gate_baseline\",\"entries\":[]}";
    for (mode, flag, path, text) in [
        (
            "baseline-check",
            "--baseline",
            ".ripr/gate-baseline.json",
            baseline,
        ),
        (
            "acknowledgeable",
            "--suppression-policy",
            ".ripr/suppressions.toml",
            "schema_version = 1\n",
        ),
    ] {
        for (member, on_base) in [("", false), ("demo", false), ("", true)] {
            let policy = Policy {
                flag,
                path,
                text,
                on_base,
            };
            let decision = judge_with_policy(member, None, None, mode, Some(&policy))?;
            assert_ne!(decision.status(), "config_error", "{:#}", decision.document);
            assert_eq!(
                decision.warns(&format!("{WARNING}: `{flag} {path}`")),
                !on_base,
                "{member:?} {flag}: {:#}",
                decision.document
            );
            assert_eq!(decision.warns(WARNING), !on_base, "{member:?} {flag}");
        }
    }
    Ok(())
}

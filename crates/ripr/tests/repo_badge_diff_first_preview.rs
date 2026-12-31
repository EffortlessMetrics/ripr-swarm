//! #18309: the repo badge must not read a root whose only source languages are
//! diff-first previews (Python, TypeScript) as a clean `0 actionable` pass.
//! Repo mode emits no seams for those languages, so the badge resolves to the
//! existing `limited` public state, names the language in `preview_skipped`
//! and keeps the Rust verdict whenever the root holds Rust source.
//!
//! #20380 adds the other zero-seam roots with no verdict: nothing to analyze,
//! and Rust source that did not parse. #20511 checks that `repo-sarif` names
//! the diff-first languages too.
//!
//! #23536 holds a measured repo `ripr+` badge to the same projection: its
//! exposure half comes from the same walk, so the same roots are `limited`.
//!
//! #20382 checks that both repo badges and the repo exposure summary apply
//! `exposure_gap` suppressions and report the same counts and warnings.

use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

const RUST_LIB: &str =
    "pub fn over_threshold(amount: i32, threshold: i32) -> bool {\n    amount >= threshold\n}\n";
const RUST_TEST: &str = "use fx::over_threshold;\n\n#[test]\nfn boundary_is_inclusive() {\n    assert_eq!(over_threshold(5, 5), true);\n    assert_eq!(over_threshold(4, 5), false);\n}\n";
const PY_SOURCE: &str = "def discount(total, threshold):\n    if total >= threshold:\n        return total * 0.9\n    return total\n";
const PY_TEST: &str = "from pricing import discount\n\n\ndef test_discount():\n    assert discount(200, 100) == 180\n";
const TS_SOURCE: &str = "export function discount(total: number, threshold: number): number {\n  return total >= threshold ? total * 0.9 : total;\n}\n";

struct Fixture {
    base: PathBuf,
    root: PathBuf,
}

impl Fixture {
    fn new(label: &str) -> Result<Self, String> {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "ripr-badge-diff-first-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("project");
        fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        Ok(Self { base, root })
    }

    fn write(&self, rel: &str, text: &str) -> Result<(), String> {
        let path = self.root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(path, text).map_err(|e| e.to_string())
    }

    fn rust(&self) -> Result<(), String> {
        self.write(
            "Cargo.toml",
            "[package]\nname = \"fx\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
        )?;
        self.write("src/lib.rs", RUST_LIB)?;
        self.write("tests/boundary.rs", RUST_TEST)
    }

    fn python(&self) -> Result<(), String> {
        self.write("pricing.py", PY_SOURCE)?;
        self.write("tests/test_pricing.py", PY_TEST)
    }

    fn badge(&self, format: &str) -> Result<String, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(["check", "--root"])
            .arg(&self.root)
            .args(["--format", format])
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(format!(
                "ripr check --format {format} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn badge_json(&self) -> Result<Value, String> {
        let text = self.badge("repo-badge-json")?;
        serde_json::from_str(&text).map_err(|e| format!("badge json: {e}\n{text}"))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn skipped(badge: &Value) -> Vec<&str> {
    badge["preview_skipped"]
        .as_array()
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

#[test]
fn python_only_root_is_limited_not_a_clean_pass() -> Result<(), String> {
    let fx = Fixture::new("py")?;
    fx.python()?;
    let badge = fx.badge_json()?;
    assert_eq!(badge["counts"]["analyzed_seams"], 0, "{badge}");
    assert_ne!(badge["status"], "pass", "{badge}");
    assert_ne!(badge["color"], "brightgreen", "{badge}");
    assert_ne!(badge["message"], "0 actionable", "{badge}");
    assert_eq!(badge["public_projection"]["state"], "limited", "{badge}");
    assert_eq!(skipped(&badge), vec!["python"], "{badge}");
    let reason = badge["public_projection"]["limited_reason"]
        .as_str()
        .ok_or_else(|| format!("limited_reason missing: {badge}"))?;
    assert!(
        reason.contains("diff") && reason.contains("python"),
        "{reason}"
    );
    assert!(
        badge["public_projection"]["actionable_count"].is_null(),
        "{badge}"
    );
    Ok(())
}

#[test]
fn typescript_only_root_is_limited_not_a_clean_pass() -> Result<(), String> {
    let fx = Fixture::new("ts")?;
    fx.write("package.json", "{\"name\":\"fx\",\"version\":\"0.0.0\"}\n")?;
    fx.write("src/pricing.ts", TS_SOURCE)?;
    let badge = fx.badge_json()?;
    assert_eq!(badge["public_projection"]["state"], "limited", "{badge}");
    assert_ne!(badge["status"], "pass", "{badge}");
    assert_eq!(skipped(&badge), vec!["typescript"], "{badge}");
    Ok(())
}

#[test]
fn shields_for_python_only_root_is_limited() -> Result<(), String> {
    let fx = Fixture::new("py-shields")?;
    fx.python()?;
    let text = fx.badge("repo-badge-shields")?;
    assert!(text.contains("limited"), "{text}");
    assert!(!text.contains("0 actionable"), "{text}");
    Ok(())
}

#[test]
fn rust_only_root_with_analyzed_seams_keeps_clean_pass() -> Result<(), String> {
    let fx = Fixture::new("rust")?;
    fx.rust()?;
    let badge = fx.badge_json()?;
    let seams = badge["counts"]["analyzed_seams"].as_u64().unwrap_or(0);
    assert!(seams > 0, "fixture must analyze a Rust seam: {badge}");
    assert_eq!(badge["message"], "0 actionable", "{badge}");
    assert_eq!(badge["status"], "pass", "{badge}");
    assert_eq!(
        badge["public_projection"]["state"], "zero_actionable",
        "{badge}"
    );
    assert!(skipped(&badge).is_empty(), "{badge}");
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn mixed_rust_and_python_root_keeps_rust_verdict_and_names_python() -> Result<(), String> {
    let fx = Fixture::new("mixed")?;
    fx.rust()?;
    fx.python()?;
    let badge = fx.badge_json()?;
    let seams = badge["counts"]["analyzed_seams"].as_u64().unwrap_or(0);
    assert!(seams > 0, "fixture must analyze a Rust seam: {badge}");
    assert_eq!(
        badge["public_projection"]["state"], "zero_actionable",
        "{badge}"
    );
    assert_eq!(badge["status"], "pass", "{badge}");
    assert_eq!(skipped(&badge), vec!["python"], "{badge}");
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn rust_root_with_zero_seams_and_a_script_keeps_rust_verdict() -> Result<(), String> {
    // A Rust crate whose repo run analyzes no seam still owns the verdict;
    // a stray Python script is disclosed, not promoted to `limited`.
    let fx = Fixture::new("rust-zero")?;
    fx.write(
        "Cargo.toml",
        "[package]\nname = \"fx\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )?;
    fx.write("src/lib.rs", "pub const LIMIT: i32 = 1;\n")?;
    fx.python()?;
    let badge = fx.badge_json()?;
    assert_eq!(badge["counts"]["analyzed_seams"], 0, "{badge}");
    assert_eq!(
        badge["public_projection"]["state"], "zero_actionable",
        "{badge}"
    );
    assert_eq!(skipped(&badge), vec!["python"], "{badge}");
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn plus_badge_for_mixed_root_is_unchanged_by_the_preview_disclosure() -> Result<(), String> {
    // With no test-efficiency report the repo plus badge is the neutral
    // "needs test-efficiency" badge and carries no projection, so the
    // diff-first disclosure does not reach it (#18309 review). A measured
    // plus badge shares the repo badge's projection (#23536, below).
    let fx = Fixture::new("plus")?;
    fx.rust()?;
    fx.python()?;
    let text = fx.badge("repo-badge-plus-json")?;
    let badge: Value =
        serde_json::from_str(&text).map_err(|e| format!("plus badge json: {e}\n{text}"))?;
    assert!(skipped(&badge).is_empty(), "{badge}");
    assert!(!text.contains("preview-skipped"), "{badge}");
    Ok(())
}

const EMPTY_MANIFEST: &str =
    "[package]\nname = \"fx\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n";

fn assert_limited(fx: &Fixture, run_status: &str, reason: &str) -> Result<(), String> {
    let badge = fx.badge_json()?;
    assert_eq!(badge["counts"]["analyzed_seams"], 0, "{badge}");
    assert_eq!(badge["public_projection"]["state"], "limited", "{badge}");
    assert_eq!(
        badge["public_projection"]["run_status"], run_status,
        "{badge}"
    );
    assert_ne!(badge["status"], "pass", "{badge}");
    assert_ne!(badge["message"], "0 actionable", "{badge}");
    let text = badge["public_projection"]["limited_reason"]
        .as_str()
        .unwrap_or_default();
    assert!(text.contains(reason), "{badge}");
    let shields = fx.badge("repo-badge-shields")?;
    assert!(shields.contains("limited"), "{shields}");
    assert!(!shields.contains("brightgreen"), "{shields}");
    Ok(())
}

#[test]
fn root_with_no_source_is_limited_not_a_clean_pass() -> Result<(), String> {
    let fx = Fixture::new("empty")?;
    fx.write("README.md", "# Notes\n")?;
    assert_limited(&fx, "limited_no_analyzable_source", "no source file")
}

#[test]
fn go_only_root_is_limited_not_a_clean_pass() -> Result<(), String> {
    let fx = Fixture::new("go")?;
    fx.write("go.mod", "module fx\n")?;
    fx.write("main.go", "package main\n\nfunc main() {}\n")?;
    assert_limited(&fx, "limited_no_analyzable_source", "no source file")
}

#[test]
fn rust_root_that_does_not_parse_is_limited_until_it_does() -> Result<(), String> {
    let fx = Fixture::new("rust-broken")?;
    fx.write("Cargo.toml", EMPTY_MANIFEST)?;
    fx.write("src/lib.rs", "pub fn over(a: i32) -> bool { a >= }\n")?;
    assert_limited(&fx, "limited_unparsed_rust", "1 Rust file(s)")?;

    // The same crate with nothing to list and no parse error keeps the
    // Rust verdict.
    fx.write("src/lib.rs", "pub const LIMIT: i32 = 1;\n")?;
    let badge = fx.badge_json()?;
    assert_eq!(badge["counts"]["analyzed_seams"], 0, "{badge}");
    assert_eq!(
        badge["public_projection"]["state"], "zero_actionable",
        "{badge}"
    );
    Ok(())
}

const TEST_EFFICIENCY: &str = "{\"schema_version\":\"0.1\",\"tests\":[{\"name\":\"boundary_is_inclusive\",\"class\":\"strong_discriminator\",\"path\":\"tests/boundary.rs\",\"reached_owners\":[\"fx::over_threshold\"]}],\"metrics\":{\"tests_scanned\":1,\"reason_counts\":{}}}\n";

/// The measured repo `ripr+` badge for a root: native JSON and Shields.
fn measured_plus(fx: &Fixture) -> Result<(Value, String), String> {
    fx.write("target/ripr/reports/test-efficiency.json", TEST_EFFICIENCY)?;
    let text = fx.badge("repo-badge-plus-json")?;
    let badge: Value =
        serde_json::from_str(&text).map_err(|e| format!("plus badge json: {e}\n{text}"))?;
    assert_eq!(badge["kind"], "ripr_plus", "{badge}");
    assert_eq!(badge["counts"]["analyzed_tests"], 1, "{badge}");
    Ok((badge, fx.badge("repo-badge-plus-shields")?))
}

/// #23536: a measured `ripr+` badge over a walk with no verdict is `limited`,
/// with the plain badge's `run_status` and reason, in both formats.
fn assert_plus_limited(fx: &Fixture, run_status: &str, reason: &str) -> Result<Value, String> {
    let (badge, shields) = measured_plus(fx)?;
    assert_eq!(badge["counts"]["analyzed_seams"], 0, "{badge}");
    assert_eq!(badge["public_projection"]["state"], "limited", "{badge}");
    assert_eq!(
        badge["public_projection"]["run_status"], run_status,
        "{badge}"
    );
    assert_ne!(badge["status"], "pass", "{badge}");
    assert_ne!(badge["color"], "brightgreen", "{badge}");
    assert_ne!(badge["message"], "0 actionable", "{badge}");
    let text = badge["public_projection"]["limited_reason"]
        .as_str()
        .unwrap_or_default();
    assert!(text.contains(reason), "{badge}");
    assert!(shields.contains("\"ripr+\""), "{shields}");
    assert!(shields.contains("limited"), "{shields}");
    assert!(!shields.contains("brightgreen"), "{shields}");
    assert!(!shields.contains("0 actionable"), "{shields}");
    Ok(badge)
}

#[test]
fn measured_plus_badge_for_python_only_root_is_limited() -> Result<(), String> {
    let fx = Fixture::new("plus-py")?;
    fx.python()?;
    let badge = assert_plus_limited(&fx, "limited_diff_first_preview", "python")?;
    assert_eq!(skipped(&badge), vec!["python"], "{badge}");
    Ok(())
}

#[test]
fn measured_plus_badge_for_javascript_only_root_is_limited() -> Result<(), String> {
    let fx = Fixture::new("plus-js")?;
    fx.write("package.json", "{\"name\":\"fx\",\"version\":\"0.0.0\"}\n")?;
    fx.write(
        "pricing.js",
        "export function discount(total, threshold) {\n  return total >= threshold ? total * 0.9 : total;\n}\n",
    )?;
    // A `.js` file is read by the TypeScript adapter and named as such.
    let badge = assert_plus_limited(&fx, "limited_diff_first_preview", "typescript")?;
    assert_eq!(skipped(&badge), vec!["typescript"], "{badge}");
    Ok(())
}

#[test]
fn measured_plus_badge_for_root_with_no_source_is_limited() -> Result<(), String> {
    let fx = Fixture::new("plus-empty")?;
    fx.write("README.md", "# Notes\n")?;
    assert_plus_limited(&fx, "limited_no_analyzable_source", "no source file")?;
    Ok(())
}

#[test]
fn measured_plus_badge_for_unparsed_rust_is_limited() -> Result<(), String> {
    let fx = Fixture::new("plus-rust-broken")?;
    fx.write("Cargo.toml", EMPTY_MANIFEST)?;
    fx.write("src/lib.rs", "pub fn over(a: i32) -> bool { a >= }\n")?;
    assert_plus_limited(&fx, "limited_unparsed_rust", "1 Rust file(s)")?;
    Ok(())
}

#[test]
fn measured_plus_badge_for_rust_root_keeps_clean_pass() -> Result<(), String> {
    let fx = Fixture::new("plus-rust")?;
    fx.rust()?;
    let (badge, shields) = measured_plus(&fx)?;
    let seams = badge["counts"]["analyzed_seams"].as_u64().unwrap_or(0);
    assert!(seams > 0, "fixture must analyze a Rust seam: {badge}");
    assert_eq!(badge["message"], "0 actionable", "{badge}");
    assert_eq!(badge["status"], "pass", "{badge}");
    assert_eq!(
        badge["public_projection"]["state"], "zero_actionable",
        "{badge}"
    );
    assert_eq!(badge["public_projection"]["run_status"], "full", "{badge}");
    assert!(skipped(&badge).is_empty(), "{badge}");
    assert!(shields.contains("0 actionable"), "{shields}");
    Ok(())
}

#[test]
fn measured_plus_badge_for_rust_root_with_zero_seams_keeps_rust_verdict() -> Result<(), String> {
    let fx = Fixture::new("plus-rust-zero")?;
    fx.write("Cargo.toml", EMPTY_MANIFEST)?;
    fx.write("src/lib.rs", "pub const LIMIT: i32 = 1;\n")?;
    let (badge, _) = measured_plus(&fx)?;
    assert_eq!(badge["counts"]["analyzed_seams"], 0, "{badge}");
    assert_eq!(
        badge["public_projection"]["state"], "zero_actionable",
        "{badge}"
    );
    assert_eq!(badge["public_projection"]["run_status"], "full", "{badge}");
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn measured_plus_badge_for_mixed_root_keeps_rust_verdict_and_names_python() -> Result<(), String> {
    let fx = Fixture::new("plus-mixed")?;
    fx.rust()?;
    fx.python()?;
    let (badge, _) = measured_plus(&fx)?;
    assert_eq!(
        badge["public_projection"]["state"], "zero_actionable",
        "{badge}"
    );
    assert_eq!(badge["status"], "pass", "{badge}");
    assert_eq!(skipped(&badge), vec!["python"], "{badge}");
    Ok(())
}

/// The run of a `repo-sarif` document, and its warning notifications.
fn sarif_run(fx: &Fixture, format: &str) -> Result<(Value, Vec<Value>), String> {
    let text = fx.badge(format)?;
    let document: Value =
        serde_json::from_str(&text).map_err(|e| format!("{format}: {e}\n{text}"))?;
    let run = document["runs"][0].clone();
    let notifications = run["invocations"][0]["toolExecutionNotifications"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    Ok((run, notifications))
}

#[test]
fn repo_sarif_names_each_diff_first_language() -> Result<(), String> {
    let python = Fixture::new("sarif-py")?;
    python.python()?;
    let typescript = Fixture::new("sarif-ts")?;
    typescript.write("package.json", "{\"name\":\"fx\",\"version\":\"0.0.0\"}\n")?;
    typescript.write("src/pricing.ts", TS_SOURCE)?;
    for (fx, category, language) in [
        (&python, "python_diff_first", "Python"),
        (&typescript, "typescript_diff_first", "TypeScript"),
    ] {
        for format in ["repo-sarif", "repo-sarif-compact"] {
            let (run, notifications) = sarif_run(fx, format)?;
            assert_eq!(run["results"], Value::Array(Vec::new()), "{format}: {run}");
            assert_eq!(notifications.len(), 1, "{format}: {run}");
            let entry = &notifications[0];
            assert_eq!(entry["level"], "warning", "{format}: {run}");
            assert_eq!(
                entry["descriptor"]["id"], "language_diff_first",
                "{format}: {run}"
            );
            let text = entry["message"]["text"].as_str().unwrap_or_default();
            assert!(text.contains(language), "{format}: {text}");
            assert_eq!(
                run["tool"]["driver"]["notifications"][0]["id"], "language_diff_first",
                "{format}: {run}"
            );
            let limitation = &run["properties"]["limitations"][0];
            assert_eq!(limitation["category"], category, "{format}: {run}");
            assert!(limitation["repair_route"].is_string(), "{format}: {run}");
        }
    }
    Ok(())
}

#[test]
fn repo_sarif_for_a_rust_root_carries_no_language_notification() -> Result<(), String> {
    let fx = Fixture::new("sarif-rust")?;
    fx.rust()?;
    for format in ["repo-sarif", "repo-sarif-compact"] {
        let (run, notifications) = sarif_run(&fx, format)?;
        assert!(notifications.is_empty(), "{format}: {run}");
        assert!(run.get("invocations").is_none(), "{format}: {run}");
        assert!(
            run["properties"].get("limitations").is_none(),
            "{format}: {run}"
        );
    }
    Ok(())
}

/// One weakly tested boundary, so both repo badges count one gap.
fn one_gap(fx: &Fixture) -> Result<(), String> {
    fx.write("Cargo.toml", EMPTY_MANIFEST)?;
    fx.write(
        "src/lib.rs",
        "pub fn discount(amount: u32) -> u32 {\n    if amount >= 100 {\n        amount - 10\n    } else {\n        amount\n    }\n}\n",
    )?;
    fx.write(
        "tests/t.rs",
        "use fx::discount;\n\n#[test]\nfn smoke() {\n    assert!(discount(500) > 0);\n}\n",
    )
}

fn suppression(selector: &str) -> String {
    format!(
        "schema_version = 1\n\n[[suppressions]]\nkind = \"exposure_gap\"\n{selector}\nreason = \"accepted\"\nowner = \"me\"\n"
    )
}

/// The badge document, checked against the summary of the same tree.
fn badge_and_summary(fx: &Fixture) -> Result<Value, String> {
    let badge = fx.badge_json()?;
    let text = fx.badge("repo-exposure-summary-json")?;
    let summary: Value =
        serde_json::from_str(&text).map_err(|error| format!("summary: {error}: {text}"))?;
    for count in ["unsuppressed_exposure_gaps", "suppressed_exposure_gaps"] {
        assert_eq!(
            badge["counts"][count], summary["metrics"][count],
            "{count}: {badge} {summary}"
        );
        assert_eq!(
            summary["top_files"][0][count], summary["metrics"][count],
            "{count}: {summary}"
        );
    }
    let warnings = summary
        .get("warnings")
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));
    assert_eq!(badge["warnings"], warnings, "{badge} {summary}");
    Ok(badge)
}

#[test]
fn repo_badge_applies_exposure_gap_suppressions() -> Result<(), String> {
    let fx = Fixture::new("suppressed")?;
    one_gap(&fx)?;
    let before = badge_and_summary(&fx)?;
    let open = before["counts"]["unsuppressed_exposure_gaps"]
        .as_u64()
        .unwrap_or_default();
    assert!(open > 0, "fixture must hold an actionable gap: {before}");
    assert_eq!(before["counts"]["suppressed_exposure_gaps"], 0, "{before}");

    let manifest = ".ripr/suppressions.toml";
    fx.write(
        manifest,
        &suppression("path = \"src/lib.rs\"\nfunction = \"discount\""),
    )?;
    let after = badge_and_summary(&fx)?;
    assert_eq!(after["warnings"], serde_json::json!([]), "{after}");
    assert_eq!(after["counts"]["unsuppressed_exposure_gaps"], 0, "{after}");
    assert_eq!(after["counts"]["suppressed_exposure_gaps"], open, "{after}");
    assert_eq!(
        after["public_projection"]["state"], "zero_actionable",
        "{after}"
    );

    // Another function, an expired entry and a narrowed one apply to nothing.
    for (selector, warning) in [
        (
            "path = \"src/lib.rs\"\nfunction = \"other\"",
            "did not match",
        ),
        ("path = \"src/nope.rs\"", "`src/nope.rs` did not match"),
        ("finding_id = \"probe:gone\"", "`probe:gone` did not match"),
        // Its own reason is given once, not a second "did not match".
        ("finding_id = \"probe:gone:a.2\"", "collision ordinal"),
        (
            "path = \"src/lib.rs\"\nfunction = \"discount\"\nexpires = \"2020-01-01\"",
            "expired",
        ),
        (
            "path = \"src/lib.rs\"\nstatic_class = \"weakly_exposed\"",
            "static_class",
        ),
    ] {
        fx.write(manifest, &suppression(selector))?;
        let badge = badge_and_summary(&fx)?;
        assert_eq!(
            badge["counts"]["unsuppressed_exposure_gaps"], open,
            "{selector}: {badge}"
        );
        assert_eq!(
            badge["warnings"].as_array().map(Vec::len),
            Some(1),
            "{badge}"
        );
        assert!(
            badge["warnings"].to_string().contains(warning),
            "{selector}: {badge}"
        );
    }

    // A malformed manifest is refused, not ignored.
    fx.write(manifest, "schema_version = \n")?;
    let refused = fx.badge("repo-badge-json").err().unwrap_or_default();
    assert!(refused.contains("suppressions"), "{refused}");
    Ok(())
}

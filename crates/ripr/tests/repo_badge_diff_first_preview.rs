//! #18309: the repo badge must not read a root whose only source languages are
//! diff-first previews (Python, TypeScript) as a clean `0 actionable` pass.
//! Repo mode emits no seams for those languages, so the badge resolves to the
//! existing `limited` public state, names the language in `preview_skipped`
//! and keeps the Rust verdict whenever the root holds Rust source.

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

// A build without `lang-python` refuses a mixed Rust and Python root instead
// of rendering a badge for it.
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

// A build without `lang-python` refuses a mixed Rust and Python root instead
// of rendering a badge for it.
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

// A build without `lang-python` refuses a mixed Rust and Python root instead
// of rendering a badge for it.
#[cfg(feature = "lang-python")]
#[test]
fn plus_badge_for_mixed_root_is_unchanged_by_the_preview_disclosure() -> Result<(), String> {
    // The diff-first disclosure belongs to the repo badge projection only;
    // the repo plus badge keeps its own preview semantics (#18309 review).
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

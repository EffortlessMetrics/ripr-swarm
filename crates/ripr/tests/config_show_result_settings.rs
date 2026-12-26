//! `ripr config show` lists the settings that change analysis results, not
//! only the core ones (#20509): the configured default base, production-like
//! targets, test-harness registrations, the per-language tables,
//! `[typescript]`, `[perl]`, `[profiles.bun_ub]` and `[[overrides]]`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct ScratchDir(PathBuf);

impl Drop for ScratchDir {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    std::fs::write(path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

/// Runs `config show` (human, then JSON) in a scratch package holding `toml`.
fn show(toml: Option<&str>) -> Result<(String, serde_json::Value), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-config-show-settings-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _guard = ScratchDir(root.clone());
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"x\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\n",
    )?;
    write(&root.join("src/lib.rs"), "pub fn f() {}\n")?;
    write(&root.join("src/harness.rs"), "pub fn g() {}\n")?;
    if let Some(toml) = toml {
        write(&root.join("ripr.toml"), toml)?;
    }
    let run = |args: &[&str]| -> Result<String, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&root)
            .args(args)
            .output()
            .map_err(|error| format!("spawn ripr {args:?}: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "ripr {args:?} exited {:?}: {}",
                output.status.code(),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    };
    let human = run(&["config", "show", "--root", "."])?;
    let json = run(&["config", "show", "--root", ".", "--json"])?;
    let doc = serde_json::from_str(&json).map_err(|error| format!("show json: {error}"))?;
    Ok((human, doc))
}

const FULL: &str = r#"[analysis]
base_ref = "HEAD~2"
production_like_targets = ["src/harness.rs"]

[languages]
enabled = ["rust"]

[languages.rust]
generated_file_patterns = ["src/gen/**"]
handwritten_files = ["src/lib.rs"]

[typescript]
resolve_tsconfig_paths = false

[perl]
producer = "perl-ripr-facts"
timeout_ms = 1234
cache_dir = "target/perl-cache"

[[overrides]]
path = "src/gen/**"
severity.findings.weakly_exposed = "note"
oracles.snapshot_strength = "weak"
"#;

#[test]
fn configured_result_settings_are_listed_in_human_and_json() -> Result<(), String> {
    let (human, doc) = show(Some(FULL))?;
    for line in [
        "  base_ref: HEAD~2",
        "  production_like_targets: src/harness.rs",
        "Language settings:",
        "  rust.generated_file_patterns: src/gen/**",
        "  rust.handwritten_files: src/lib.rs",
        "TypeScript:",
        "  resolve_tsconfig_paths: false",
        "Perl:",
        "  producer: perl-ripr-facts",
        "  timeout_ms: 1234",
        "  cache_dir: target/perl-cache",
        "Overrides:",
        "  path src/gen/**: severity.findings.weakly_exposed=note, oracles.snapshot_strength=weak",
    ] {
        assert!(
            human.lines().any(|have| have == line),
            "missing `{line}` in:\n{human}"
        );
    }
    assert_eq!(doc["analysis"]["base_ref"], "HEAD~2", "{doc}");
    assert_eq!(
        doc["analysis"]["production_like_targets"],
        serde_json::json!(["src/harness.rs"])
    );
    assert_eq!(
        doc["languages"]["settings"]["rust"]["generated_file_patterns"],
        serde_json::json!(["src/gen/**"])
    );
    assert_eq!(doc["typescript"]["resolve_tsconfig_paths"], false);
    assert_eq!(doc["perl"]["producer"], "perl-ripr-facts");
    assert_eq!(doc["perl"]["timeout_ms"], 1234);
    assert_eq!(doc["perl"]["cache_dir"], "target/perl-cache");
    assert_eq!(
        doc["overrides"],
        serde_json::json!([{
            "selector": { "kind": "path", "value": "src/gen/**" },
            "settings": {
                "severity.findings.weakly_exposed": "note",
                "oracles.snapshot_strength": "weak",
            },
        }])
    );
    Ok(())
}

#[test]
fn an_unset_file_says_the_base_is_unset_and_prints_no_empty_sections() -> Result<(), String> {
    let (human, doc) = show(None)?;
    assert!(
        human
            .lines()
            .any(|line| line.starts_with("  base_ref: not set")),
        "{human}"
    );
    for heading in ["Language settings:", "Perl:", "Profiles:", "Overrides:"] {
        assert!(
            !human.lines().any(|line| line == heading),
            "unexpected `{heading}` in:\n{human}"
        );
    }
    assert!(
        human
            .lines()
            .any(|line| line == "  resolve_tsconfig_paths: true"),
        "{human}"
    );
    // JSON keeps every key so a consumer needs no presence checks.
    assert!(doc["analysis"]["base_ref"].is_null(), "{doc}");
    assert_eq!(
        doc["analysis"]["production_like_targets"],
        serde_json::json!([])
    );
    assert_eq!(doc["analysis"]["test_harnesses"], serde_json::json!([]));
    assert!(doc["perl"]["producer"].is_null(), "{doc}");
    assert_eq!(doc["perl"]["timeout_ms"], 30000);
    assert!(doc["profiles"]["bun_ub"].is_null(), "{doc}");
    assert_eq!(doc["overrides"], serde_json::json!([]));
    Ok(())
}

#[test]
fn a_repo_perl_executable_is_shown_with_whether_it_is_used() -> Result<(), String> {
    let (human, doc) = show(Some(
        "[perl]\nproducer = \"perl-ripr-facts\"\nexecutable = \"tools/exporter\"\n",
    ))?;
    assert!(
        human.lines().any(|line| line
            == "  executable: tools/exporter (not used: set RIPR_ALLOW_REPO_PERL_EXECUTABLE=1 to allow it)"),
        "{human}"
    );
    assert_eq!(doc["perl"]["executable"], "tools/exporter");
    assert_eq!(doc["perl"]["executable_allowed"], false);
    Ok(())
}

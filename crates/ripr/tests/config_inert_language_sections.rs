//! A `ripr.toml` section for a language that an explicit `languages.enabled`
//! list leaves out has no effect (#17526). The load still succeeds, but
//! `ripr config validate` names the section and both repairs instead of
//! printing a bare "valid". Without an explicit list detection picks the
//! languages, so the same section draws no warning.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct ScratchDir(PathBuf);

impl Drop for ScratchDir {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

/// Runs `config validate` on `toml` and returns its exit code and stdout.
fn validate(toml: &str) -> Result<(Option<i32>, String), String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-config-inert-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _guard = ScratchDir(dir.clone());
    std::fs::create_dir_all(&dir).map_err(|error| format!("create scratch dir: {error}"))?;
    std::fs::write(dir.join("ripr.toml"), toml)
        .map_err(|error| format!("write ripr.toml: {error}"))?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&dir)
        .args(["config", "validate", "--root", "."])
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    Ok((
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
    ))
}

fn warning(section: &str, language: &str) -> String {
    // An adapter this build lacks cannot be listed (#20845).
    let missing = match language {
        "rust" if !cfg!(feature = "lang-rust") => Some("lang-rust"),
        "python" if !cfg!(feature = "lang-python") => Some("lang-python"),
        "typescript" if !cfg!(feature = "lang-typescript") => Some("lang-typescript"),
        "perl" if !cfg!(feature = "lang-perl") => Some("lang-perl"),
        _ => None,
    };
    if missing == Some("lang-perl") {
        return format!(
            "warning: {section} has no effect because languages.enabled does not list `perl`, and this ripr binary was built without Cargo feature `lang-perl`, so this build cannot analyze `perl` even when it is listed; remove the key; no released ripr setup analyzes Perl yet"
        );
    }
    if let Some(feature) = missing {
        return format!(
            "warning: {section} has no effect because languages.enabled does not list `{language}`, and this ripr binary was built without Cargo feature `{feature}`, so this build cannot analyze `{language}` even when it is listed; remove the section, or use a ripr build with that feature and list `{language}` in languages.enabled"
        );
    }
    format!(
        "warning: {section} has no effect because languages.enabled does not list `{language}`; add `{language}` to languages.enabled, or remove the section"
    )
}

#[test]
fn sections_for_unlisted_languages_are_named_as_inert() -> Result<(), String> {
    let mut failures = Vec::new();
    for (toml, sections) in [
        (
            "[languages]\nenabled = [\"rust\"]\n\n[typescript]\nresolve_tsconfig_paths = false\n",
            vec![("[typescript]", "typescript")],
        ),
        (
            "[languages]\nenabled = [\"rust\"]\n\n[languages.python]\nhandwritten_files = []\n\n[languages.typescript]\nhandwritten_files = []\n",
            vec![
                ("[languages.python]", "python"),
                ("[languages.typescript]", "typescript"),
            ],
        ),
        (
            "[languages]\nenabled = []\n\n[languages.rust]\ngenerated_file_patterns = [\"*.gen.rs\"]\n",
            vec![("[languages.rust]", "rust")],
        ),
        // #20507: only the producer key is named; `--perl-facts` can still
        // enable Perl and use the other `[perl]` keys.
        (
            "[languages]\nenabled = [\"rust\"]\n\n[perl]\nproducer = \"perl-ripr-facts\"\n",
            vec![("[perl] producer", "perl")],
        ),
    ] {
        let (code, stdout) = validate(toml)?;
        let expected: Vec<String> = sections
            .iter()
            .map(|(section, language)| warning(section, language))
            .collect();
        let warnings: Vec<&str> = stdout
            .lines()
            .filter(|line| line.starts_with("warning: "))
            // The empty list has its own warning (#17363), pinned in
            // `empty_enabled_languages_advisory.rs`.
            .filter(|line| !line.starts_with("warning: `[languages] enabled` is empty"))
            .collect();
        if code != Some(0) || !stdout.starts_with("✓ ripr.toml valid") || warnings != expected {
            failures.push(format!(
                "ripr.toml:\n{toml}expected exit 0 and {expected:?}, got {code:?}:\n{stdout}"
            ));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n---\n"))
    }
}

#[test]
fn listed_or_detected_languages_keep_their_sections_quiet() -> Result<(), String> {
    let mut failures = Vec::new();
    // A listed language must be compiled in, or the root file is refused.
    for (compiled, toml) in [
        // #20507: `[perl]` keys other than `producer` draw no warning.
        (
            true,
            "[languages]\nenabled = [\"rust\"]\n\n[perl]\ntimeout_ms = 1000\n",
        ),
        // No explicit list: the producer key is itself the opt-in.
        (true, "[perl]\nproducer = \"perl-ripr-facts\"\n"),
        // No explicit list: detection decides, so the section may apply.
        (
            true,
            "[typescript]\nresolve_tsconfig_paths = false\n\n[languages.python]\nhandwritten_files = []\n",
        ),
        // `javascript` enables the TypeScript adapter.
        (
            cfg!(feature = "lang-typescript"),
            "[languages]\nenabled = [\"rust\", \"javascript\"]\n\n[typescript]\nresolve_tsconfig_paths = false\n",
        ),
        (
            cfg!(feature = "lang-python"),
            "[languages]\nenabled = [\"rust\", \"python\"]\n\n[languages.python]\nhandwritten_files = []\n\n[languages.rust]\nhandwritten_files = []\n",
        ),
    ] {
        if !compiled {
            continue;
        }
        let (code, stdout) = validate(toml)?;
        if code != Some(0) || stdout.contains("warning:") {
            failures.push(format!(
                "ripr.toml:\n{toml}expected exit 0 and no warning, got {code:?}:\n{stdout}"
            ));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n---\n"))
    }
}

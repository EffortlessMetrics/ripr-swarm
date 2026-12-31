//! An explicit `languages.enabled` list that leaves `perl` out switches the
//! managed `[perl] producer` off (#20507): `ripr check` does not run the
//! exporter, the result carries no Perl limitation, and the load names the inert
//! key.
//! Without an explicit list the key itself is the opt-in, as before.
//!
//! This file is not feature-gated on `lang-perl`: the exporter used to be
//! spawned by every build, including ones that cannot analyze Perl.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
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

/// A build without the Perl adapter does not offer the list edit it would
/// refuse (#20845).
const INERT_WARNING: &str = if cfg!(feature = "lang-perl") {
    "[perl] producer has no effect because languages.enabled does not list `perl`; add `perl` to languages.enabled, or remove the section"
} else {
    "[perl] producer has no effect because languages.enabled does not list `perl`, and this ripr binary was built without Cargo feature `lang-perl`, so this build cannot analyze `perl` even when it is listed; remove the section, or use a ripr build with that feature and list `perl` in languages.enabled"
};

struct Run {
    exporter_ran: bool,
    /// The analysis outcome names Perl (an unavailable or failed language run).
    outcome_names_perl: bool,
    stderr: String,
}

/// Runs `ripr check --json` on the sample diff with `ripr.toml` set to
/// `toml` and a stand-in `perl-ripr-facts` on PATH that records its run and
/// fails.
fn check(toml: &str) -> Result<Run, String> {
    let scratch = std::env::temp_dir().join(format!(
        "ripr-perl-producer-list-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _guard = ScratchDir(scratch.clone());
    // The exporter lives outside the analyzed root: a PATH hit inside it is
    // refused before it runs (#17514).
    let root = scratch.join("repo");
    let bin = scratch.join("bin");
    let io = |what: &str, error: std::io::Error| format!("{what}: {error}");
    std::fs::create_dir_all(root.join("src")).map_err(|e| io("mkdir src", e))?;
    std::fs::create_dir_all(root.join("tests")).map_err(|e| io("mkdir tests", e))?;
    std::fs::create_dir_all(&bin).map_err(|e| io("mkdir bin", e))?;
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/sample");
    for file in ["example.diff", "src/lib.rs", "tests/pricing.rs"] {
        std::fs::copy(sample.join(file), root.join(file))
            .map_err(|e| io(&format!("copy {file}"), e))?;
    }
    std::fs::write(root.join("ripr.toml"), toml).map_err(|e| io("write ripr.toml", e))?;
    let marker = scratch.join("exporter-ran");
    let exporter = bin.join("perl-ripr-facts");
    std::fs::write(
        &exporter,
        format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
    )
    .map_err(|e| io("write exporter", e))?;
    std::fs::set_permissions(&exporter, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| io("chmod exporter", e))?;
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&root)
        .args(["check", "--root", ".", "--diff", "example.diff", "--json"])
        .env("PATH", path)
        .env_remove("RIPR_ALLOW_REPO_PERL_EXECUTABLE")
        .output()
        .map_err(|e| io("spawn ripr", e))?;
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let doc: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("check json: {error}\nstderr:\n{stderr}"))?;
    let outcome = &doc["analysis_outcome"];
    if !outcome.is_object() {
        return Err(format!("no analysis_outcome in {doc}"));
    }
    let outcome_names_perl = outcome.to_string().contains("perl");
    Ok(Run {
        exporter_ran: marker.exists(),
        outcome_names_perl,
        stderr,
    })
}

#[test]
fn a_language_list_without_perl_keeps_the_exporter_from_running() -> Result<(), String> {
    let run =
        check("[languages]\nenabled = [\"rust\"]\n\n[perl]\nproducer = \"perl-ripr-facts\"\n")?;
    assert!(
        !run.exporter_ran,
        "the exporter ran although the language list leaves perl out:\n{}",
        run.stderr
    );
    assert!(
        !run.outcome_names_perl,
        "a Rust-only run must not carry a Perl limitation:\n{}",
        run.stderr
    );
    assert!(run.stderr.contains(INERT_WARNING), "{}", run.stderr);
    assert!(
        !run.stderr.contains("Perl facts exporter failed"),
        "{}",
        run.stderr
    );
    Ok(())
}

#[test]
fn without_a_language_list_the_producer_key_still_opts_in() -> Result<(), String> {
    let run = check("[perl]\nproducer = \"perl-ripr-facts\"\n")?;
    assert!(
        run.exporter_ran,
        "the producer key alone must still run the exporter:\n{}",
        run.stderr
    );
    assert!(
        run.outcome_names_perl,
        "the failed export must stay on the record:\n{}",
        run.stderr
    );
    assert!(!run.stderr.contains(INERT_WARNING), "{}", run.stderr);
    Ok(())
}

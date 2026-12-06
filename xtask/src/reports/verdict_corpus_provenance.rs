//! Analyzer provenance committed beside verdict-corpus rows.
//!
//! The rows are observations, so the public receipt must say which analyzer
//! produced them. `analyzer.json` binds the row files to one clean committed
//! ripr revision; freshness validation refuses a missing or malformed binding,
//! a binding whose row digest no longer matches, or one whose analyzer inputs
//! have moved since the recorded revision.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
use std::process::Command;

use crate::normalize_path;

pub(crate) const ANALYZER_FILE: &str = "analyzer.json";
const SCHEMA: &str = "ripr_verdict_corpus_analyzer.v1";

/// Inputs whose bytes define the analyzer the corpus ran. This intentionally
/// tracks ripr and ripr-contract source, manifest, lockfile and toolchain inputs rather than xtask's
/// reporting harness: xtask can repair how rows are written without changing
/// the analyzer those rows observe.
const ANALYZER_INPUTS: [&str; 9] = [
    "crates/ripr/src",
    "crates/ripr/Cargo.toml",
    "crates/ripr/build.rs",
    "crates/ripr/vendor",
    "crates/ripr-contract/src",
    "crates/ripr-contract/Cargo.toml",
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
];

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct AnalyzerProvenance {
    pub(crate) schema_version: String,
    /// Human-readable build identity, normally `ripr <version> (<commit>)`.
    pub(crate) analyzer_version: String,
    /// Full commit id of the clean analyzer source that produced the rows.
    pub(crate) analyzer_revision: String,
    /// Digest of `expected/rows/*.json`, path name and bytes in sorted order.
    pub(crate) rowset_sha256: String,
    /// Fixture feature set used for the run (`default`, `lang-perl`, or `mixed`).
    pub(crate) feature_set: String,
}

fn hex(text: &str, len: usize) -> bool {
    text.len() == len && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn git(root: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|err| format!("run git {}: {err}", args.join(" ")))
}

fn git_stdout(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = git(root, args)?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

/// Digest the exact committed row files. File names are part of the digest so
/// a renamed row is never the same evidence under a new case id.
pub(crate) fn rowset_sha256(rows_dir: &Path) -> Result<String, String> {
    let mut names = Vec::new();
    for entry in
        fs::read_dir(rows_dir).map_err(|err| format!("read {}: {err}", normalize_path(rows_dir)))?
    {
        let entry = entry.map_err(|err| format!("read {}: {err}", normalize_path(rows_dir)))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.file_type().is_ok_and(|kind| kind.is_file()) && name.ends_with(".json") {
            names.push(name);
        }
    }
    names.sort();
    let mut digest = Sha256::new();
    for name in names {
        digest.update(name.as_bytes());
        digest.update([0]);
        let bytes = fs::read(rows_dir.join(&name))
            .map_err(|err| format!("read {}: {err}", normalize_path(&rows_dir.join(&name))))?;
        digest.update(bytes.len().to_string().as_bytes());
        digest.update([0]);
        digest.update(bytes);
    }
    Ok(format!("{:x}", digest.finalize()))
}

fn validate_shape(provenance: &AnalyzerProvenance) -> Result<(), String> {
    if provenance.schema_version != SCHEMA {
        return Err(format!(
            "unsupported schema_version `{}` (expected {SCHEMA})",
            provenance.schema_version
        ));
    }
    if !hex(&provenance.analyzer_revision, 40) {
        return Err("analyzer_revision is not a full commit id".to_string());
    }
    if !provenance
        .analyzer_version
        .contains(&provenance.analyzer_revision)
    {
        return Err("analyzer_version does not name analyzer_revision".to_string());
    }
    if !hex(&provenance.rowset_sha256, 64) {
        return Err("rowset_sha256 is not a sha256 hex digest".to_string());
    }
    if !matches!(
        provenance.feature_set.as_str(),
        "default" | "lang-perl" | "mixed"
    ) {
        return Err(format!(
            "unsupported feature_set `{}`",
            provenance.feature_set
        ));
    }
    Ok(())
}

pub(crate) fn read_provenance(path: &Path) -> Result<AnalyzerProvenance, String> {
    let text =
        fs::read_to_string(path).map_err(|err| format!("read {}: {err}", normalize_path(path)))?;
    let provenance: AnalyzerProvenance = serde_json::from_str(&text)
        .map_err(|err| format!("parse {}: {err}", normalize_path(path)))?;
    validate_shape(&provenance)?;
    Ok(provenance)
}

pub(crate) fn write_provenance(path: &Path, provenance: &AnalyzerProvenance) -> Result<(), String> {
    validate_shape(provenance)?;
    let text = serde_json::to_string_pretty(provenance)
        .map(|text| format!("{text}\n"))
        .map_err(|err| format!("render {}: {err}", normalize_path(path)))?;
    fs::write(path, text).map_err(|err| format!("write {}: {err}", normalize_path(path)))
}

fn binary_version(binary: &str) -> Result<String, String> {
    let output = Command::new(binary)
        .arg("--version")
        .output()
        .map_err(|err| format!("run {binary} --version: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "{binary} --version failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if version.starts_with("ripr ") {
        Ok(version)
    } else {
        Err(format!("{binary} --version returned `{version}`"))
    }
}

fn clean_analyzer_inputs(root: &Path) -> Result<bool, String> {
    let mut args = vec!["status", "--porcelain", "--"];
    args.extend(ANALYZER_INPUTS);
    Ok(git_stdout(root, &args)?.is_empty())
}

/// Provenance for a corpus run just produced by `binary`. Blessed rows are
/// public evidence, so a dirty or commit-less analyzer is refused rather than
/// given an unreproducible identity.
pub(crate) fn current_provenance(
    root: &Path,
    rows_dir: &Path,
    feature_set: &str,
    binary: &str,
) -> Result<AnalyzerProvenance, String> {
    if !clean_analyzer_inputs(root)? {
        return Err(
            "verdict-corpus: analyzer inputs are dirty; commit or revert them before blessing public verdict rows"
                .to_string(),
        );
    }
    let revision = git_stdout(root, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    let provenance = AnalyzerProvenance {
        schema_version: SCHEMA.to_string(),
        analyzer_version: binary_version(binary)?,
        analyzer_revision: revision,
        rowset_sha256: rowset_sha256(rows_dir)?,
        feature_set: feature_set.to_string(),
    };
    validate_shape(&provenance)?;
    if provenance.analyzer_version.contains("-dirty") {
        return Err(
            "verdict-corpus: the analyzer reports a dirty build; rebuild it clean before blessing public verdict rows"
                .to_string(),
        );
    }
    Ok(provenance)
}

/// Validate the committed binding and whether the recorded analyzer source is
/// still the analyzer source at `root`'s HEAD and worktree. Unrelated commits
/// do not stale the receipt; a change under `ANALYZER_INPUTS` does.
pub(crate) fn validate_freshness(root: &Path, expected_dir: &Path) -> Result<(), String> {
    let path = expected_dir.join(ANALYZER_FILE);
    if !path.is_file() {
        return Err(format!(
            "unbound verdict receipt: {} is missing",
            normalize_path(&path)
        ));
    }
    let provenance = read_provenance(&path).map_err(|err| {
        format!(
            "unbound verdict receipt in {}: {err}",
            normalize_path(&path)
        )
    })?;
    let rows_dir = expected_dir.join("rows");
    let actual = rowset_sha256(&rows_dir)?;
    if actual != provenance.rowset_sha256 {
        return Err(format!(
            "unbound verdict receipt: {} digest {} does not match the committed rows ({actual})",
            normalize_path(&path),
            provenance.rowset_sha256
        ));
    }
    let revision = provenance.analyzer_revision.as_str();
    let object = format!("{revision}^{{commit}}");
    if git_stdout(root, &["cat-file", "-e", &object]).is_err() {
        return Err(format!(
            "stale verdict receipt: analyzer revision {revision} is not readable in this clone"
        ));
    }
    let ancestor = git(root, &["merge-base", "--is-ancestor", revision, "HEAD"])?;
    if !ancestor.status.success() {
        return Err(format!(
            "stale verdict receipt: analyzer revision {revision} is not an ancestor of HEAD"
        ));
    }
    if !clean_analyzer_inputs(root)? {
        return Err(
            "stale verdict receipt: the worktree has uncommitted analyzer input changes"
                .to_string(),
        );
    }
    let mut diff = Command::new("git");
    diff.args(["diff", "--quiet", revision, "HEAD", "--"])
        .args(ANALYZER_INPUTS)
        .current_dir(root);
    let diff = diff
        .output()
        .map_err(|err| format!("run git diff for verdict provenance: {err}"))?;
    if diff.status.code() == Some(1) {
        return Err(format!(
            "stale verdict receipt: analyzer inputs changed after {revision}"
        ));
    }
    if !diff.status.success() {
        return Err(format!(
            "could not compare analyzer inputs at {revision}: {}",
            String::from_utf8_lossy(&diff.stderr).trim()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp(name: &str) -> Result<PathBuf, String> {
        let dir = std::env::temp_dir().join(format!(
            "ripr-verdict-provenance-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
        Ok(dir)
    }

    fn git_ok(root: &Path, args: &[&str]) -> Result<(), String> {
        let output = Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .map_err(|err| err.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "git {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }

    fn commit(root: &Path, path: &str, text: &str, message: &str) -> Result<String, String> {
        let file = root.join(path);
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        fs::write(file, text).map_err(|err| err.to_string())?;
        git_ok(root, &["add", path])?;
        git_ok(root, &["commit", "-m", message])?;
        git_stdout(root, &["rev-parse", "HEAD"])
    }

    fn fixture(name: &str, rows: &[(&str, &str)]) -> Result<(PathBuf, PathBuf), String> {
        let root = temp(name)?;
        git_ok(&root, &["init", "-q"])?;
        git_ok(&root, &["config", "user.email", "test@example.com"])?;
        git_ok(&root, &["config", "user.name", "Test"])?;
        let expected = root.join("expected");
        let rows_dir = expected.join("rows");
        fs::create_dir_all(&rows_dir).map_err(|err| err.to_string())?;
        for (name, text) in rows {
            fs::write(rows_dir.join(format!("{name}.json")), text)
                .map_err(|err| err.to_string())?;
        }
        Ok((root, expected))
    }

    fn bind(expected: &Path, revision: &str) -> Result<(), String> {
        let provenance = AnalyzerProvenance {
            schema_version: SCHEMA.to_string(),
            analyzer_version: format!("ripr 0.11.0 ({revision})"),
            analyzer_revision: revision.to_string(),
            rowset_sha256: rowset_sha256(&expected.join("rows"))?,
            feature_set: "default".to_string(),
        };
        write_provenance(&expected.join(ANALYZER_FILE), &provenance)
    }

    fn failure_of(result: Result<(), String>) -> Result<String, String> {
        match result {
            Err(err) => Ok(err),
            Ok(()) => Err("expected provenance validation to fail".to_string()),
        }
    }

    fn remove(root: &Path) -> Result<(), String> {
        fs::remove_dir_all(root).map_err(|err| err.to_string())
    }

    #[test]
    fn fresh_provenance_accepts_an_unchanged_analyzer() -> Result<(), String> {
        let (root, expected) = fixture("unchanged", &[("a", "{\"case_id\":\"a\"}\n")])?;
        let revision = commit(
            &root,
            "crates/ripr/src/lib.rs",
            "pub fn a() {}\n",
            "analyzer",
        )?;
        bind(&expected, &revision)?;
        assert_eq!(validate_freshness(&root, &expected), Ok(()));
        commit(&root, "xtask/src/report.rs", "// report only\n", "harness")?;
        assert_eq!(
            validate_freshness(&root, &expected),
            Ok(()),
            "an xtask-only move must not stale analyzer evidence"
        );
        remove(&root)
    }

    #[test]
    fn stale_provenance_refuses_an_analyzer_input_move() -> Result<(), String> {
        let (root, expected) = fixture("stale", &[("a", "{\"case_id\":\"a\"}\n")])?;
        let revision = commit(
            &root,
            "crates/ripr/src/lib.rs",
            "pub fn a() {}\n",
            "analyzer",
        )?;
        bind(&expected, &revision)?;
        commit(
            &root,
            "crates/ripr/src/lib.rs",
            "pub fn b() {}\n",
            "analyzer move",
        )?;
        let err = failure_of(validate_freshness(&root, &expected))?;
        assert!(err.contains("stale verdict receipt"), "{err}");
        assert!(err.contains("analyzer inputs changed"), "{err}");
        remove(&root)
    }

    #[test]
    fn unbound_provenance_refuses_missing_and_row_mismatched_bindings() -> Result<(), String> {
        let (root, expected) = fixture("unbound", &[("a", "{\"case_id\":\"a\"}\n")])?;
        let missing = failure_of(validate_freshness(&root, &expected))?;
        assert!(missing.contains("unbound verdict receipt"), "{missing}");
        let revision = commit(
            &root,
            "crates/ripr/src/lib.rs",
            "pub fn a() {}\n",
            "analyzer",
        )?;
        bind(&expected, &revision)?;
        fs::write(expected.join("rows/a.json"), "{\"case_id\":\"changed\"}\n")
            .map_err(|err| err.to_string())?;
        let err = failure_of(validate_freshness(&root, &expected))?;
        assert!(err.contains("unbound verdict receipt"), "{err}");
        assert!(err.contains("does not match the committed rows"), "{err}");
        remove(&root)
    }
}

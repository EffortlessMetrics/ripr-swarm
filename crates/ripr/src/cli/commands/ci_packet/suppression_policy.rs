//! Suppression policy selection for `ripr reports ci-packet` (#21851).
//!
//! The generated workflow runs one orchestration command. That command must
//! pass the same `--suppression-policy` path to its check and review-comments
//! producers that `ripr gate check` would use, or honor `[suppressions] path`
//! from `ripr.toml` when no explicit override is present.

use std::path::{Path, PathBuf};

use super::COMMAND;
use super::REPORTS;

pub(super) const SETTINGS_RELATIVE: &str = "target/ripr/reports/ci-packet-settings.json";
pub(super) const SUPPRESSION_POLICY_ENV: &str = "RIPR_SUPPRESSION_POLICY";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AppliedSuppressionPolicy {
    /// Repository-relative path forwarded to child `--suppression-policy`.
    pub argv_path: String,
    pub source: SuppressionPolicySource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SuppressionPolicySource {
    Cli,
    Env,
    Config,
}

impl SuppressionPolicySource {
    fn as_str(self) -> &'static str {
        match self {
            Self::Cli => "cli",
            Self::Env => "env",
            Self::Config => "config",
        }
    }
}

/// Reads `RIPR_SUPPRESSION_POLICY` as UTF-8 text. A non-UTF-8 value is refused
/// before any packet step when the CLI did not supply an override (#21851).
pub(super) fn read_suppression_policy_env() -> Result<String, String> {
    match std::env::var_os(SUPPRESSION_POLICY_ENV) {
        None => Ok(String::new()),
        Some(raw) => raw.into_string().map_err(|_invalid| {
            format!(
                "{COMMAND}: {SUPPRESSION_POLICY_ENV} is not valid UTF-8; set it to a repository-relative policy path or unset it"
            )
        }),
    }
}

/// Resolves the suppression policy for this packet run.
///
/// An explicit `--suppression-policy` or non-empty `RIPR_SUPPRESSION_POLICY`
/// is validated fail-closed. Otherwise, when `ripr.toml` declares
/// `suppressions.path` and that file exists under the root, it is applied with
/// the same validation.
pub(super) fn resolve_suppression_policy(
    root: &Path,
    cli: Option<&str>,
    env_value: &str,
) -> Result<Option<AppliedSuppressionPolicy>, String> {
    if let Some(path) = cli {
        if path.trim().is_empty() {
            return Err(format!(
                "{COMMAND}: --suppression-policy must not be blank; pass a repository-relative path to an existing file"
            ));
        }
        return validate_policy(root, path, SuppressionPolicySource::Cli).map(Some);
    }
    if !env_value.trim().is_empty() {
        return validate_policy(root, env_value, SuppressionPolicySource::Env).map(Some);
    }
    let Ok(config) = crate::config::load_for_root(root) else {
        return Ok(None);
    };
    if config.source_path.is_none() {
        return Ok(None);
    }
    if !config.suppressions_path_explicit() {
        return Ok(None);
    }
    let configured = config.suppressions().path();
    let resolved = root.join(configured);
    if !resolved.is_file() {
        return Ok(None);
    }
    let display = config.suppressions().display_path();
    validate_policy(root, &display, SuppressionPolicySource::Config).map(Some)
}

fn validate_policy(
    root: &Path,
    path_text: &str,
    source: SuppressionPolicySource,
) -> Result<AppliedSuppressionPolicy, String> {
    let resolved = resolve_under_root(root, path_text)?;
    crate::output::suppressions::load_check_suppression_policy(&resolved).map_err(|err| {
        format!(
            "{COMMAND}: suppression policy `{}` is missing or invalid ({err}); pass an existing, valid TOML file",
            path_text.replace('\\', "/")
        )
    })?;
    Ok(AppliedSuppressionPolicy {
        argv_path: path_text.to_string(),
        source,
    })
}

fn resolve_under_root(root: &Path, path_text: &str) -> Result<PathBuf, String> {
    let path = Path::new(path_text);
    let resolved = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    if !resolved.is_file() {
        return Err(format!(
            "{COMMAND}: suppression policy `{}` is not a regular file under the analyzed root; pass an existing file path relative to --root or set RIPR_SUPPRESSION_POLICY to a regular file",
            path_text.replace('\\', "/")
        ));
    }
    Ok(resolved)
}

pub(super) fn append_suppression_policy(argv: &mut Vec<String>, policy: &AppliedSuppressionPolicy) {
    argv.push("--suppression-policy".to_string());
    argv.push(policy.argv_path.clone());
}

#[derive(serde::Serialize)]
struct SettingsDocument<'a> {
    suppression_policy: Option<SuppressionPolicyRecord<'a>>,
}

#[derive(serde::Serialize)]
struct SuppressionPolicyRecord<'a> {
    path: &'a str,
    source: &'a str,
    selected: bool,
    applied: bool,
}

pub(super) fn write_settings(
    root: &Path,
    policy: Option<&AppliedSuppressionPolicy>,
    applied: bool,
    quiet: bool,
) -> Result<(), String> {
    std::fs::create_dir_all(root.join(REPORTS)).map_err(|err| {
        format!("cannot create {REPORTS}: {err}; check you can write under target/ripr, then rerun")
    })?;
    let document = SettingsDocument {
        suppression_policy: policy.map(|selected| SuppressionPolicyRecord {
            path: &selected.argv_path,
            source: selected.source.as_str(),
            selected: true,
            applied,
        }),
    };
    let mut json = serde_json::to_string_pretty(&document).map_err(|err| {
        format!("cannot render {SETTINGS_RELATIVE}: {err}; report this as a ripr bug")
    })?;
    json.push('\n');
    crate::output::file_write::write(&root.join(SETTINGS_RELATIVE), json.as_bytes()).map_err(
        |err| format!("cannot write {SETTINGS_RELATIVE}: {err}; check you can write under target/ripr, then rerun"),
    )?;
    if !quiet && let Some(selected) = policy {
        if applied {
            println!(
                "ripr: {COMMAND}: applying suppression policy {} (from {})",
                selected.argv_path,
                selected.source.as_str()
            );
        } else {
            println!(
                "ripr: {COMMAND}: selected suppression policy {} (from {}); no check, review-comments or diff SARIF step ran",
                selected.argv_path,
                selected.source.as_str()
            );
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "suppression_policy_tests.rs"]
mod tests;

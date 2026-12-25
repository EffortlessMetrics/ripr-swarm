//! Related-test honesty for unchanged Python, TypeScript and JavaScript test
//! files that do not parse.
//!
//! #21360: the preview adapters keep no tests from a file they cannot parse.
//! A changed function called from that file could then read `no_static_path`
//! while the run read complete. A changed file's parse failure is each
//! adapter's own `producer_failure` lane (#6824); this module owns only
//! unchanged test files, and only those whose text calls the owner of a
//! classified finding, so an unrelated broken file does not make every run
//! partial (the Rust twin is `rust_lexical_test_index_partial`, #4775).

use crate::analysis_outcome::{
    AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
    AnalysisStage, MAX_ANALYSIS_LIMITATION_DETAIL_CHARS,
};
use crate::domain::Finding;
use std::collections::BTreeSet;

/// Taxonomy name JSON consumers can key on.
pub(super) const LIMITATION_NAME: &str = "unchanged_test_file_unparsed";

const RECOVERY: &str = "An unchanged test file that calls a changed function does not parse, so its tests were left out of related-test discovery. Fix the syntax error in the named file and rerun before trusting a no-path or weak result for that function.";

const SAMPLE_FILES: usize = 3;

/// One unchanged test file the facts producer could not parse.
pub(super) struct UnparsedTestFile {
    /// Workspace-relative path with `/` separators.
    pub(super) path: String,
    /// The parser's reason.
    pub(super) reason: String,
    /// The key of the file's text in the workspace read.
    pub(super) source_key: std::path::PathBuf,
}

/// The one limitation for the unparsed unchanged test files whose text calls
/// a classified finding's owner, or `None` when no such file exists.
pub(super) fn limitation_for_unparsed_tests<'a>(
    files: &[UnparsedTestFile],
    findings: &[Finding],
    source_of: impl Fn(&std::path::Path) -> Option<&'a str>,
) -> Result<Option<AnalysisLimitation>, String> {
    let owners: BTreeSet<&str> = findings
        .iter()
        .filter_map(|finding| finding.probe.owner.as_ref())
        .filter_map(|owner| owner_name(&owner.0))
        .collect();
    if owners.is_empty() {
        return Ok(None);
    }
    let gaps: Vec<&UnparsedTestFile> = files
        .iter()
        .filter(|file| {
            source_of(&file.source_key)
                .is_some_and(|source| owners.iter().any(|owner| calls_name(source, owner)))
        })
        .collect();
    let recovery =
        || AnalysisRecovery::new(AnalysisRecoveryKind::InspectFailure, RECOVERY.to_string());
    match gaps.as_slice() {
        [] => Ok(None),
        [file] => {
            let head = format!(
                "{LIMITATION_NAME}: an unchanged test file that calls a changed function does not parse, so its tests were left out"
            );
            let preferred = format!("{head}: {} ({})", file.path, file.reason);
            Ok(Some(
                AnalysisLimitation::new(
                    AnalysisLimitationKind::LanguageScopeUnsupported,
                    AnalysisStage::LanguageAdapter,
                    recovery()?,
                )
                .with_path(&file.path)?
                .with_affected_items(1)?
                .with_detail(bounded(preferred, head))?,
            ))
        }
        _ => {
            let samples: Vec<String> = gaps
                .iter()
                .take(SAMPLE_FILES)
                .map(|file| format!("{} ({})", file.path, file.reason))
                .collect();
            let remainder = gaps.len().saturating_sub(samples.len());
            let head = format!(
                "{LIMITATION_NAME}: {} unchanged test files that call a changed function do not parse, so their tests were left out",
                gaps.len()
            );
            let mut preferred = format!("{head}; e.g. {}", samples.join(", "));
            if remainder > 0 {
                preferred.push_str(&format!(" (+{remainder} more)"));
            }
            Ok(Some(
                AnalysisLimitation::new(
                    AnalysisLimitationKind::LanguageScopeUnsupported,
                    AnalysisStage::LanguageAdapter,
                    recovery()?,
                )
                .with_affected_items(u64::try_from(gaps.len()).unwrap_or(u64::MAX))?
                .with_detail(bounded(preferred, head))?,
            ))
        }
    }
}

/// The bare function or method name of an owner id
/// (`python:src/price.py::Cart.total` gives `total`). Module owners give none.
fn owner_name(id: &str) -> Option<&str> {
    let qualified = id.rsplit_once("::")?.1;
    let name = qualified.rsplit('.').next()?;
    (!name.is_empty() && !name.starts_with('<')).then_some(name)
}

/// Whether `source` spells `name(` as a whole name: a call, or a method
/// call after a dot, but not a Python `def name(` or a JavaScript
/// `function name(` declaration.
fn calls_name(source: &str, name: &str) -> bool {
    source.match_indices(name).any(|(start, _)| {
        let before = &source[..start];
        let boundary = !before
            .chars()
            .next_back()
            .is_some_and(|ch| ch.is_alphanumeric() || ch == '_');
        let after = source[start + name.len()..].trim_start();
        let declared = before
            .trim_end()
            .strip_suffix("def")
            .or_else(|| before.trim_end().strip_suffix("function"))
            .is_some_and(|rest| {
                !rest
                    .chars()
                    .next_back()
                    .is_some_and(|ch| ch.is_alphanumeric() || ch == '_')
            });
        boundary && !declared && after.starts_with('(')
    })
}

fn bounded(preferred: String, head: String) -> String {
    if preferred.chars().count() <= MAX_ANALYSIS_LIMITATION_DETAIL_CHARS {
        preferred
    } else {
        head.chars()
            .take(MAX_ANALYSIS_LIMITATION_DETAIL_CHARS)
            .collect()
    }
}

#[cfg(test)]
mod tests;

//! Related-test honesty for unchanged Rust files indexed on lexical fallback.
//!
//! #4775: when an unchanged test file fails the reference parser, it is
//! indexed lexically. Compact `#[test] fn ...` registrations then drop out of
//! related-test discovery, so a changed production owner can read
//! `no_static_path` while the run stays complete.
//!
//! This module is the single owner that decides whether such a file
//! contributed, or would have contributed, related-test evidence to a
//! classified finding. Unrelated parser-refused files in the same crate do
//! not make the run partial (TypeScript #4261 analog). Changed files stay
//! out: they are the #4722 producer-failure lane, not this claim.

use super::mask_rust_comments_and_strings;
use super::owner_name_from_id;
#[cfg(test)]
use crate::analysis::facts::FileFacts;
#[cfg(test)]
use crate::analysis::facts::SourceText;
use crate::analysis::facts::{FileFactsView, RustIndex};
use crate::analysis::rust_index;
use crate::analysis::workspace;
use crate::analysis_outcome::{
    AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
    AnalysisStage, MAX_ANALYSIS_LIMITATION_DETAIL_CHARS,
};
use crate::domain::Finding;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Taxonomy name JSON consumers can key on. Distinct from #4722's
/// changed-file `producer_failure` limitation.
pub(crate) const LIMITATION_NAME: &str = "rust_lexical_test_index_partial";

const RECOVERY: &str = "An unchanged test file was indexed by lexical fallback after the reference parser refused it, so related-test evidence for a classified owner was weaker or missing. Check whether tests in the named file already exercise the change before trusting a no-path or weak result; rewrite nightly-only syntax or move those tests to a parser-valid file.";

const SAMPLE_FILES: usize = 3;

pub(super) fn limitation_for_consulted_unchanged_lexical_tests(
    index: &RustIndex,
    findings: &[Finding],
    changed_paths: &[PathBuf],
    workspace_root: &Path,
) -> Result<Option<AnalysisLimitation>, String> {
    let gaps = consulted_gaps(index, findings, changed_paths, workspace_root);
    summary_limitation(&gaps)
}

fn consulted_gaps(
    index: &RustIndex,
    findings: &[Finding],
    changed_paths: &[PathBuf],
    workspace_root: &Path,
) -> Vec<PathBuf> {
    if findings.is_empty() {
        return Vec::new();
    }
    let changed = changed_paths
        .iter()
        .map(|path| repo_relative(path, workspace_root))
        .collect::<BTreeSet<_>>();
    let owners = findings
        .iter()
        .filter_map(|finding| {
            let name = owner_name_from_id(&finding.probe.owner, &finding.probe.location.file)?;
            Some((
                name,
                repo_relative(&finding.probe.location.file, workspace_root),
            ))
        })
        .collect::<Vec<_>>();
    let related_files = findings
        .iter()
        .flat_map(|finding| finding.oracle_related_tests())
        .map(|test| repo_relative(&test.file, workspace_root))
        .collect::<BTreeSet<_>>();

    let mut gaps = BTreeSet::new();
    for (path, facts) in index.files().iter() {
        let normalized = repo_relative(path, workspace_root);
        if !facts.used_lexical_fallback || changed.contains(&normalized) {
            continue;
        }
        if !is_test_evidence_file(path, facts) {
            continue;
        }
        let contributed = related_files.contains(&normalized);
        let lost_owner_call = owners.iter().any(|(owner, owner_file)| {
            crate_key(owner_file) == crate_key(&normalized)
                && source_contains_owner_invocation(&facts.source, owner)
        });
        if contributed || lost_owner_call {
            gaps.insert(PathBuf::from(&normalized));
        }
    }
    gaps.into_iter().collect()
}

fn is_test_evidence_file(path: &Path, facts: FileFactsView<'_>) -> bool {
    rust_index::is_test_file(path)
        || !facts.tests.is_empty()
        || source_registers_executable_test(&facts.source)
}

fn source_registers_executable_test(source: &str) -> bool {
    source.lines().any(line_registers_executable_test)
}

fn line_registers_executable_test(line: &str) -> bool {
    let trimmed = line.trim_start();
    let Some(after_attr) = trimmed.strip_prefix("#[") else {
        return false;
    };
    let inner = after_attr
        .split_once(']')
        .map(|(inner, _)| inner)
        .unwrap_or(after_attr)
        .trim();
    let name = inner
        .split(|ch: char| ch == '(' || ch.is_whitespace())
        .next()
        .unwrap_or("")
        .trim();
    name == "test"
        || name == "tokio::test"
        || name == "async_std::test"
        || name == "actix_rt::test"
        || name == "actix_web::test"
        || name == "test_log::test"
        || name == "rstest"
        || name.starts_with("rstest::")
}

/// Path prefix before `src`/`tests`/`benches`/`examples`. Empty for a
/// crate-root layout (`src/lib.rs`, `tests/price.rs`). Cross-crate name
/// coincidence must not mark this crate's run partial; extracted
/// related-tests still arrive through `contributed`.
fn repo_relative(path: &Path, workspace_root: &Path) -> String {
    let normalized = workspace::normalize_path(path);
    let root = workspace::normalize_path(workspace_root);
    let root = root.trim_end_matches('/');
    if root.is_empty() {
        return normalized;
    }
    normalized
        .strip_prefix(root)
        .map(|rest| rest.trim_start_matches('/').to_string())
        .filter(|rest| !rest.is_empty())
        .unwrap_or(normalized)
}

fn crate_key(path: &str) -> &str {
    for marker in ["/src/", "/tests/", "/benches/", "/examples/"] {
        if let Some(idx) = path.find(marker) {
            return &path[..idx];
        }
    }
    for prefix in ["src/", "tests/", "benches/", "examples/"] {
        if path.starts_with(prefix) {
            return "";
        }
    }
    path.rsplit_once('/').map(|(dir, _)| dir).unwrap_or(path)
}

fn source_contains_owner_invocation(source: &str, owner: &str) -> bool {
    if owner.is_empty() {
        return false;
    }
    let body = mask_rust_comments_and_strings(source);
    body.match_indices(owner).any(|(start, _)| {
        let end = start.saturating_add(owner.len());
        let before_ok = start == 0
            || !body
                .as_bytes()
                .get(start.saturating_sub(1))
                .is_some_and(|byte| {
                    (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || *byte == b'_'
                });
        if !before_ok || is_function_declaration_name(&body[..start]) {
            return false;
        }
        let Some(tail) = body.get(end..) else {
            return false;
        };
        let tail = tail.trim_start();
        tail.starts_with('(') || turbofish_then_call(tail)
    })
}

fn is_function_declaration_name(prefix: &str) -> bool {
    let trimmed = prefix.trim_end();
    let Some(before_fn) = trimmed.strip_suffix("fn") else {
        return false;
    };
    before_fn.is_empty()
        || before_fn.as_bytes().last().is_some_and(|byte| {
            !((byte.is_ascii_alphanumeric() || !byte.is_ascii()) || *byte == b'_')
        })
}

fn turbofish_then_call(tail: &str) -> bool {
    let Some(after_colon) = tail.strip_prefix("::") else {
        return false;
    };
    let after_colon = after_colon.trim_start();
    skip_angle_group(after_colon).is_some_and(|rest| rest.trim_start().starts_with('('))
}

fn skip_angle_group(source: &str) -> Option<&str> {
    if !source.starts_with('<') {
        return None;
    }
    let mut depth = 0_usize;
    for (idx, ch) in source.char_indices() {
        match ch {
            '<' => depth = depth.saturating_add(1),
            '>' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return source.get(idx.saturating_add(ch.len_utf8())..);
                }
            }
            _ => {}
        }
    }
    None
}

fn summary_limitation(gaps: &[PathBuf]) -> Result<Option<AnalysisLimitation>, String> {
    let recovery =
        || AnalysisRecovery::new(AnalysisRecoveryKind::InspectFailure, RECOVERY.to_string());
    match gaps {
        [] => Ok(None),
        [path] => {
            let normalized = workspace::normalize_path(path);
            let head = format!(
                "{LIMITATION_NAME}: unchanged lexical-fallback test file contributed or lost related-test evidence for a classified owner"
            );
            let preferred = format!("{head}: {normalized}");
            Ok(Some(
                AnalysisLimitation::new(
                    AnalysisLimitationKind::LanguageScopeUnsupported,
                    AnalysisStage::LanguageAdapter,
                    recovery()?,
                )
                .with_path(normalized)?
                .with_affected_items(1)?
                .with_detail(bounded_detail(preferred, head))?,
            ))
        }
        _ => {
            let files = gaps
                .iter()
                .map(|path| workspace::normalize_path(path))
                .collect::<BTreeSet<_>>();
            let samples = files.iter().take(SAMPLE_FILES).cloned().collect::<Vec<_>>();
            let remainder = files.len().saturating_sub(samples.len());
            let head = format!(
                "{LIMITATION_NAME}: {} unchanged test file(s) were indexed by lexical fallback while related-test evidence was consulted",
                files.len()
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
                .with_affected_items(u64::try_from(files.len()).unwrap_or(u64::MAX))?
                .with_detail(bounded_detail(preferred, head))?,
            ))
        }
    }
}

fn bounded_detail(preferred: String, fallback: String) -> String {
    if preferred.chars().count() <= MAX_ANALYSIS_LIMITATION_DETAIL_CHARS {
        preferred
    } else {
        fallback
    }
}

#[cfg(test)]
mod tests;

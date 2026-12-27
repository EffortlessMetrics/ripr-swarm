//! Go preview adapter (RIPR-SPEC-0414, ADR 0030).
//!
//! Go facts come from a small Go program embedded in this crate and built with
//! the user's own Go toolchain. It type-checks the packages around a diff and
//! follows each test's inputs through the changed code, before and after the
//! change. This module runs it, reads its packet, and turns the packet into
//! findings. It never runs the project's tests or its program, and never
//! downloads anything.

mod findings;
mod packet;
#[cfg(test)]
mod tests;
mod toolchain;

use super::{LanguageAdapter, LanguageDiffResult, LanguageId, LanguageRepoResult, route};
use crate::analysis::AnalysisOptions;
use crate::analysis::diff::ChangedFile;
use crate::config::OraclePolicy;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

pub(crate) use toolchain::GO_FACTS_FAILURE_REASON_PREFIX;

pub(crate) struct GoAdapter;

impl LanguageAdapter for GoAdapter {
    fn accepts_path(&self, path: &Path) -> bool {
        route(path) == Some(LanguageId::Go)
    }

    fn analyze_diff(
        &self,
        options: &AnalysisOptions,
        _oracle_policy: &OraclePolicy,
        changed_files: &[ChangedFile],
    ) -> Result<LanguageDiffResult, String> {
        let accepted: Vec<&ChangedFile> = changed_files
            .iter()
            .filter(|file| self.accepts_path(&file.path))
            .collect();
        let mut modules: BTreeMap<PathBuf, Vec<&ChangedFile>> = BTreeMap::new();
        let mut undecided = Vec::new();
        for file in &accepted {
            if is_go_test_path(&file.path) || !options.root.join(&file.path).is_file() {
                continue;
            }
            match module_dir(&options.root, &file.path) {
                Some(dir) => modules.entry(dir).or_default().push(file),
                None => undecided.push((file.path.clone(), "go_module_not_found".to_string())),
            }
        }
        let mut changes = Vec::new();
        if !modules.is_empty() {
            let helper = toolchain::Helper::build(&options.root)?;
            for (dir, files) in &modules {
                let packet = helper.run(&options.root, dir, files)?;
                for limit in packet.limits {
                    undecided.push((dir.join(limit.file), limit.kind));
                }
                changes.extend(packet.changes.into_iter().map(|change| (dir, change)));
            }
        }
        let candidate_line_count = changes
            .iter()
            .map(|(dir, change)| (dir.join(&change.file), change.line))
            .collect::<BTreeSet<_>>()
            .len();
        Ok(LanguageDiffResult {
            findings: findings::project(&changes, &undecided),
            changed_files: accepted.len(),
            candidate_line_count,
            ..Default::default()
        })
    }

    fn analyze_repo(
        &self,
        _options: &AnalysisOptions,
        _oracle_policy: &OraclePolicy,
    ) -> Result<LanguageRepoResult, String> {
        // Go evidence compares a change with what was there before, so a scan
        // without a diff has nothing to compare.
        Ok(LanguageRepoResult {
            partial_reason: Some(
                "go_diff_first: Go is analyzed from a diff; run `ripr check --base <branch>`"
                    .to_string(),
            ),
            ..Default::default()
        })
    }
}

fn is_go_test_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.ends_with("_test.go"))
}

/// The repository-relative directory of the nearest `go.mod` at or above
/// `file`, without leaving `root`.
fn module_dir(root: &Path, file: &Path) -> Option<PathBuf> {
    if file
        .components()
        .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir))
    {
        return None;
    }
    file.ancestors()
        .skip(1)
        .find(|dir| root.join(dir).join("go.mod").is_file())
        .map(Path::to_path_buf)
}

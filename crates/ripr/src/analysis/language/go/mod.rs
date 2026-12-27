//! Go preview adapter (RIPR-SPEC-0414, ADR 0030).
//!
//! Go facts come from a small Go program embedded in this crate and built with
//! the user's own Go toolchain. It type-checks the packages around a diff and
//! follows each test's inputs through the changed code, before and after the
//! change. This module runs it, reads its packet, and turns the packet into
//! findings. It never runs the project's tests or its program, and never
//! downloads anything.

mod completeness;
mod embedded;
mod findings;
mod packet;
#[cfg(test)]
mod projection_tests;
#[cfg(test)]
mod tests;
mod toolchain;

use super::{LanguageAdapter, LanguageDiffResult, LanguageId, LanguageRepoResult, route};
use crate::analysis::AnalysisOptions;
use crate::analysis::diff::ChangedFile;
use crate::analysis::workspace::{
    changed_source_files_absent_from_worktree, limitations_for_absent_changed_files, normalize_path,
};
use crate::analysis_outcome::AnalysisLimitation;
use crate::config::OraclePolicy;
use findings::Undecided;
use packet::Packet;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

pub(crate) use toolchain::GO_FACTS_FAILURE_REASON_PREFIX;

pub(crate) struct GoAdapter;

impl GoAdapter {
    /// Analyzes a diff with all its files: `deleted` holds what it deletes,
    /// `renamed` the old and new path of what it renames, and `binary` the
    /// files it changes without showing their text.
    pub(crate) fn analyze(
        &self,
        options: &AnalysisOptions,
        changed_files: &[ChangedFile],
        deleted: &[PathBuf],
        renamed: &[(PathBuf, PathBuf)],
        binary: &[PathBuf],
    ) -> Result<LanguageDiffResult, String> {
        let accepted: Vec<&ChangedFile> = changed_files
            .iter()
            .filter(|file| self.accepts_path(&file.path))
            .collect();
        let absent = absent_files(&options.root, &accepted);
        let present: Vec<&ChangedFile> = accepted
            .into_iter()
            .filter(|file| !absent.contains(&PathBuf::from(normalize_path(&file.path))))
            .collect();
        let mut modules: BTreeMap<PathBuf, Vec<&ChangedFile>> = BTreeMap::new();
        let mut without_module = Vec::new();
        for file in &present {
            if is_go_test_path(&file.path) {
                continue;
            }
            match module_dir(&options.root, &file.path) {
                Some(dir) => modules.entry(dir).or_default().push(file),
                None => without_module.push(Undecided {
                    file: file.path.clone(),
                    line: 0,
                    kind: "go_module_not_found".to_string(),
                }),
            }
        }
        let mut packets = Vec::new();
        let mut failed: Vec<(PathBuf, Vec<PathBuf>, String)> = Vec::new();
        if !modules.is_empty() {
            let helper = toolchain::Helper::build(&options.root)?;
            for (dir, files) in &modules {
                match helper.run(&options.root, dir, files) {
                    Ok(packet) => packets.push((dir.clone(), packet)),
                    // One module that fails does not take the others along. A
                    // cancelled run carries no prefix and stops here.
                    Err(error) if error.starts_with(GO_FACTS_FAILURE_REASON_PREFIX) => {
                        let files = files.iter().map(|file| file.path.clone()).collect();
                        failed.push((dir.clone(), files, error));
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        if packets.is_empty()
            && let Some((_, _, error)) = failed.first()
        {
            return Err(error.clone());
        }
        let embedded: BTreeSet<PathBuf> = packets
            .iter()
            .flat_map(|(dir, packet)| packet.embedded.iter().map(|file| dir.join(file)))
            .collect();
        let paths: BTreeSet<PathBuf> = present.iter().map(|file| file.path.clone()).collect();
        let mut result = assemble(packets, without_module, &failed, &paths)?;
        result
            .limitations
            .extend(limitations_for_absent_changed_files(
                &options.root,
                &absent.into_iter().collect::<Vec<_>>(),
            )?);
        result.limitations.extend(completeness::unread_inputs(
            &options.root,
            changed_files,
            deleted,
            renamed,
            binary,
            &embedded,
        )?);
        Ok(result)
    }
}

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
        self.analyze(options, changed_files, &[], &[], &[])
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

/// Turns the packets of all changed modules into one result. `changed` holds
/// the changed files that are on disk.
fn assemble(
    packets: Vec<(PathBuf, Packet)>,
    mut undecided: Vec<Undecided>,
    failed: &[(PathBuf, Vec<PathBuf>, String)],
    changed: &BTreeSet<PathBuf>,
) -> Result<LanguageDiffResult, String> {
    let mut nearby = Vec::new();
    let mut changes = Vec::new();
    for (dir, packet) in packets {
        for limit in packet.limits {
            let place = Undecided {
                file: dir.join(limit.file),
                line: limit.line,
                kind: limit.kind,
            };
            // A package beside the change can fail to parse or type-check.
            // That is not an undecided change, but a test in it does not count.
            // An error on a line of a changed file is not a changed place
            // either: the changes of that file are listed on their own.
            let error_at_line = place.line > 0
                && matches!(
                    place.kind.as_str(),
                    "go_package_does_not_type_check" | "go_import_cycle" | "go_dependency_missing"
                );
            if changed.contains(&place.file) && !error_at_line {
                undecided.push(place);
            } else {
                nearby.push(place);
            }
        }
        changes.extend(
            packet
                .changes
                .into_iter()
                .map(|change| (dir.clone(), change)),
        );
    }
    let mut unfinished = undecided.clone();
    unfinished.extend(
        changes
            .iter()
            .filter_map(|(dir, change)| completeness::unfinished(dir, change)),
    );
    let mut limitations: Vec<AnalysisLimitation> = completeness::limitations(&unfinished)?;
    limitations.extend(completeness::unread_nearby(&nearby)?);
    for (dir, files, error) in failed {
        limitations.push(completeness::failed_module(dir, files, error)?);
        undecided.extend(files.iter().map(|file| Undecided {
            file: file.clone(),
            line: 0,
            kind: "go_module_failed".to_string(),
        }));
    }
    let candidate_line_count = changes
        .iter()
        .map(|(dir, change)| (dir.join(&change.file), change.line))
        .collect::<BTreeSet<_>>()
        .len();
    Ok(LanguageDiffResult {
        findings: findings::project(&changes, &undecided),
        changed_files: changed.len(),
        candidate_line_count,
        skipped_files: completeness::skipped_files(&undecided),
        limitations,
        ..Default::default()
    })
}

/// The result of one packet of the module in `dir`, for a diff that changes
/// `file` in it.
#[cfg(test)]
pub(crate) fn project_packet(
    dir: &str,
    file: &str,
    packet: &[u8],
) -> Result<LanguageDiffResult, String> {
    let dir = PathBuf::from(dir);
    let changed = BTreeSet::from([dir.join(file)]);
    assemble(
        vec![(dir, packet::parse(packet)?)],
        Vec::new(),
        &[],
        &changed,
    )
}

/// Changed files the diff names and the worktree does not hold under that
/// name, as regular files. They are disclosed, never dropped.
fn absent_files(root: &Path, changed: &[&ChangedFile]) -> BTreeSet<PathBuf> {
    let mut absent: BTreeSet<PathBuf> = changed_source_files_absent_from_worktree(
        root,
        changed.iter().map(|file| file.path.as_path()),
    )
    .into_iter()
    .collect();
    // The shared rule also accepts a file below a selected subdirectory; the
    // Go packages are read by the name in the diff alone.
    absent.extend(
        changed
            .iter()
            .filter(|file| !root.join(&file.path).is_file())
            .map(|file| PathBuf::from(normalize_path(&file.path))),
    );
    absent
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

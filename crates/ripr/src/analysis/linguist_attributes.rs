//! Changed files the repository marks generated or vendored in
//! `.gitattributes` (GitHub Linguist's `linguist-generated` and
//! `linguist-vendored`).
//!
//! Teams already mark protobuf, GraphQL, ORM and bundler output this way so
//! GitHub collapses it in pull-request diffs. ripr reads the same marks so a
//! regenerated file does not become a "no test path" finding that asks for a
//! test of generator output. The mark is the repository's own declaration,
//! so the exclusion is requested scope (#13894), disclosed by name, and
//! never a silent drop.
//!
//! Attributes are resolved by `git check-attr`, the only authority on
//! `.gitattributes` semantics (nested files, macros, negation, `=false`).
//! A committed-history run reads them from `HEAD` so an uncommitted
//! `.gitattributes` edit cannot hide a committed change. Any failure to
//! resolve attributes (not a repository, an old Git without `--source`, a
//! timeout) marks nothing: the files stay analyzed, which can add findings
//! but never hides one.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

std::thread_local! {
    static READ_FROM_HEAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `body` with attributes resolved from `HEAD` when `from_head`: a
/// committed-history diff names HEAD content, so an uncommitted
/// `.gitattributes` edit must not move its scope.
/// The previous setting is restored on unwind too, so a contained panic
/// cannot leave a reused thread reading `HEAD` attributes for a worktree run.
pub(crate) fn with_attributes_from_head<T>(from_head: bool, body: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            READ_FROM_HEAD.with(|slot| slot.set(self.0));
        }
    }
    let _restore = Restore(READ_FROM_HEAD.with(|slot| slot.replace(from_head)));
    body()
}

fn attributes_from_head() -> bool {
    READ_FROM_HEAD.with(std::cell::Cell::get)
}

/// Paths per `git check-attr` invocation, bounding the argument list.
const CHECK_ATTR_BATCH: usize = 256;

const GENERATED_ATTRIBUTE: &str = "linguist-generated";
const VENDORED_ATTRIBUTE: &str = "linguist-vendored";

/// Which Linguist mark excluded a changed file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinguistMark {
    Generated,
    Vendored,
}

impl LinguistMark {
    pub(crate) fn attribute(self) -> &'static str {
        match self {
            Self::Generated => GENERATED_ATTRIBUTE,
            Self::Vendored => VENDORED_ATTRIBUTE,
        }
    }
}

/// The subset of `paths` that `.gitattributes` marks generated or vendored,
/// in input order. Empty when attributes cannot be resolved.
pub(crate) fn linguist_marked_paths(
    root: &Path,
    paths: &[&Path],
    from_head: bool,
    timeout: Option<Duration>,
) -> Vec<(PathBuf, LinguistMark)> {
    let mut marked = Vec::new();
    for batch in paths.chunks(CHECK_ATTR_BATCH) {
        let Some(output) = check_attr(root, batch, from_head, timeout) else {
            return Vec::new();
        };
        marked.extend(parse_check_attr_z(&output));
    }
    marked
}

fn check_attr(
    root: &Path,
    paths: &[&Path],
    from_head: bool,
    timeout: Option<Duration>,
) -> Option<Vec<u8>> {
    let path_texts = paths
        .iter()
        .map(|path| path.to_str())
        .collect::<Option<Vec<_>>>()?;
    let mut args = vec!["check-attr", "-z"];
    if from_head {
        args.push("--source=HEAD");
    }
    args.extend([GENERATED_ATTRIBUTE, VENDORED_ATTRIBUTE, "--"]);
    args.extend(path_texts);
    let output = crate::git::run_git_output_with_deadline(root, &args, timeout).ok()?;
    output.status.success().then_some(output.stdout)
}

/// Parse `git check-attr -z` records (`path NUL attribute NUL info NUL`).
/// A path is marked when either attribute is set (`linguist-generated`) or
/// `true`; `unset`, `false` and `unspecified` leave it analyzed. A path with
/// both marks reports `Generated`.
pub(crate) fn parse_check_attr_z(output: &[u8]) -> Vec<(PathBuf, LinguistMark)> {
    let fields = output
        .split(|byte| *byte == 0)
        .map(String::from_utf8_lossy)
        .collect::<Vec<_>>();
    // Records arrive grouped per path; the index keeps one entry per path in
    // first-seen order without rescanning the output for every record.
    let mut marked: Vec<(PathBuf, LinguistMark)> = Vec::new();
    let mut position: HashMap<PathBuf, usize> = HashMap::new();
    for [path, attribute, info] in fields.as_chunks::<3>().0 {
        if !matches!(info.as_ref(), "set" | "true") {
            continue;
        }
        let mark = match attribute.as_ref() {
            GENERATED_ATTRIBUTE => LinguistMark::Generated,
            VENDORED_ATTRIBUTE => LinguistMark::Vendored,
            _ => continue,
        };
        let path = PathBuf::from(path.as_ref());
        match position.get(&path) {
            Some(&index) => {
                if mark == LinguistMark::Generated
                    && let Some((_, existing)) = marked.get_mut(index)
                {
                    *existing = mark;
                }
            }
            None => {
                position.insert(path.clone(), marked.len());
                marked.push((path, mark));
            }
        }
    }
    marked
}

/// Changed files left after removing the ones `.gitattributes` marks, plus
/// the scope note naming them and the `(path, setting)` pairs `explain`
/// uses to diagnose a missing finding (#16250). Only files a language
/// adapter routes are resolved: a marked lockfile or snapshot is never
/// analyzed either way, so naming it would only add noise.
pub(crate) struct LinguistPartition {
    pub(crate) kept: Vec<crate::analysis::diff::ChangedFile>,
    pub(crate) note: Option<crate::analysis_outcome::AnalysisLimitation>,
    pub(crate) exclusions: Vec<(String, String)>,
}

pub(crate) fn partition_linguist_marked(
    root: &Path,
    changed_files: Vec<crate::analysis::diff::ChangedFile>,
    timeout: Option<Duration>,
) -> Result<LinguistPartition, String> {
    let from_head = attributes_from_head();
    let routed = changed_files
        .iter()
        .map(|file| file.path.as_path())
        .filter(|path| crate::analysis::language::route(path).is_some())
        .collect::<Vec<_>>();
    let marked = if routed.is_empty() {
        Vec::new()
    } else {
        linguist_marked_paths(root, &routed, from_head, timeout)
    };
    if marked.is_empty() {
        return Ok(LinguistPartition {
            kept: changed_files,
            note: None,
            exclusions: Vec::new(),
        });
    }
    // One index for partitioning and labeling: a regeneration diff can mark
    // thousands of files, and a scan per changed file would be quadratic.
    let marks: HashMap<PathBuf, LinguistMark> = marked.into_iter().collect();
    let (excluded, kept): (Vec<_>, Vec<_>) = changed_files
        .into_iter()
        .partition(|file| marks.contains_key(&file.path));
    let mut listed = Vec::new();
    let mut exclusions = Vec::new();
    for file in &excluded {
        let text = file.path.to_string_lossy().replace('\\', "/");
        let mark = marks
            .get(&file.path)
            .copied()
            .unwrap_or(LinguistMark::Generated);
        exclusions.push((text.clone(), format!(".gitattributes {}", mark.attribute())));
        listed.push(text);
    }
    Ok(LinguistPartition {
        kept,
        note: Some(linguist_exclusion_note(&listed)?),
        exclusions,
    })
}

fn linguist_exclusion_note(
    files: &[String],
) -> Result<crate::analysis_outcome::AnalysisLimitation, String> {
    use crate::analysis_outcome::{
        AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    let listed = crate::analysis::pipeline::bounded_path_listing(files);
    AnalysisLimitation::new(
        AnalysisLimitationKind::RequestedScopeExcluded,
        AnalysisStage::LanguageAdapter,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::Retry,
            format!(
                "Files your .gitattributes marks `linguist-generated` or `linguist-vendored` \
                 were left out as generated or vendored code and have no finding. If one is \
                 hand-written, unset the attribute for it (for example `path/to/file \
                 -linguist-generated`) and run ripr again: {listed}."
            ),
        )?,
    )
    .with_affected_items(files.len() as u64)?
    .with_detail(format!(
        "{} changed file(s) are marked generated or vendored in .gitattributes: {listed}",
        files.len()
    ))
}

#[cfg(test)]
#[path = "linguist_attributes_tests.rs"]
mod tests;

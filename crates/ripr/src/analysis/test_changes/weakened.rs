//! Tests that lost assertions in a change that edits no production Rust code
//! (#21179). The gate judges changed production lines, so such a change has
//! nothing to judge and would otherwise read as a clean result.

use super::{ChangedFile, DisclosureBudget, head_blob, is_rust_path, reconstruct_old_source};
use crate::analysis::diff::{ChangedLine, ParsedDiff};
use crate::analysis::facts::{FileFacts, RustIndex, TestFact};
use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
use crate::analysis::workspace::{SourceRole, SourceRoleContext, classify_with};
use std::path::{Path, PathBuf};

/// A test on the base side with fewer or weaker assertions on the head side.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct WeakenedTest {
    pub(crate) file: PathBuf,
    pub(crate) name: String,
    /// Assertions with no equal, and none as strong in the same test, left.
    pub(crate) lost_assertions: usize,
}

/// One assertion: where it stands, its text without white space, its rank.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Assertion {
    file: PathBuf,
    test: String,
    text: String,
    rank: u8,
}

/// The weakened tests of a diff whose Rust edits all sit in test code. Empty
/// when any Rust edit is production code, and when a file cannot be read or
/// parsed: this is positive evidence only.
pub(super) fn weakened_tests(
    root: &Path,
    head: &str,
    diff_text: &str,
    parsed: &ParsedDiff,
    budget: &mut DisclosureBudget,
) -> Vec<WeakenedTest> {
    collect(root, head, diff_text, parsed, budget)
        .map(|(before, after)| lost(before, after))
        .unwrap_or_default()
}

/// The assertions of the changed files before and after the change. `None`
/// when the change is not known to be test code only.
fn collect(
    root: &Path,
    head: &str,
    diff_text: &str,
    parsed: &ParsedDiff,
    budget: &mut DisclosureBudget,
) -> Option<(Vec<Assertion>, Vec<Assertion>)> {
    let layout = SourceRoleContext::empty();
    let changed = parsed.changed_files.iter().filter(|file| {
        is_rust_path(&file.path) && !(file.added_lines.is_empty() && file.removed_lines.is_empty())
    });
    let (mut before, mut after) = (Vec::new(), Vec::new());
    for file in changed {
        crate::analysis::cancellation::checkpoint().ok()?;
        let Some(role) = test_or_production(&file.path, &layout)? else {
            continue;
        };
        let source = head_blob(root, head, &file.path, budget)??;
        let new = summarize(&file.path, &source)?;
        after.extend(new.tests.iter().flat_map(assertions));
        let old = if file.removed_lines.is_empty() {
            None
        } else {
            Some(summarize(
                &file.path,
                &reconstruct_old_source(&source, file)?,
            )?)
        };
        before.extend(old.iter().flat_map(|old| &old.tests).flat_map(assertions));
        if role == SourceRole::ProductionSubject {
            // Each side is asked about its own lines: a deleted `mod tests` is
            // framed by lines that only the old file has.
            only_test_lines(&file.path, new, &file.added_lines)?;
            if let Some(old) = old {
                only_test_lines(&file.path, old, &file.removed_lines)?;
            }
        }
    }
    for path in parsed
        .deleted_paths
        .iter()
        .filter(|path| is_rust_path(path))
    {
        crate::analysis::cancellation::checkpoint().ok()?;
        match test_or_production(path, &layout)? {
            Some(SourceRole::TestEvidence) => {
                let old = summarize(path, &deleted_source(diff_text, path)?)?;
                before.extend(old.tests.iter().flat_map(assertions));
            }
            Some(_) => return None,
            None => {}
        }
    }
    Some((before, after))
}

/// The role of a file that holds tests or production code. `Some(None)` for a
/// bench, an example or a fixture, `None` for the shared code of tests, whose
/// edits this module does not judge.
fn test_or_production(path: &Path, layout: &SourceRoleContext) -> Option<Option<SourceRole>> {
    match classify_with(path, layout) {
        role @ (SourceRole::TestEvidence | SourceRole::ProductionSubject) => Some(Some(role)),
        SourceRole::ProductionLikeTestInfrastructure => None,
        _ => Some(None),
    }
}

fn summarize(path: &Path, source: &str) -> Option<FileFacts> {
    RaRustSyntaxAdapter
        .summarize_file(path, source)
        .ok()
        .filter(|facts| !facts.used_lexical_fallback)
}

/// `None` when one of `lines`, numbered in the file `facts` describes, is
/// production code.
fn only_test_lines(path: &Path, facts: FileFacts, lines: &[ChangedLine]) -> Option<()> {
    let holds_code = |line: &ChangedLine| {
        let text = line.text.trim();
        !text.is_empty() && !text.starts_with("//")
    };
    if !lines.iter().any(holds_code) {
        return Some(());
    }
    let mut index = RustIndex::default();
    index.insert_file(path.to_path_buf(), facts, true);
    let side = ChangedFile {
        path: path.to_path_buf(),
        added_lines: lines
            .iter()
            .map(|line| ChangedLine {
                new_side_line: line.line,
                ..line.clone()
            })
            .collect(),
        ..ChangedFile::default()
    };
    crate::analysis::probes::changed_lines_only_in_test_code(&index, &side).map(|_lines| ())
}

/// The text of a deleted file, which its section of the diff holds whole.
fn deleted_source(diff_text: &str, path: &Path) -> Option<String> {
    let path = path.to_str()?.replace(std::path::MAIN_SEPARATOR, "/");
    let mut lines = diff_text.lines();
    let names_it = |line: &str| {
        line.strip_prefix("--- ").is_some_and(|name| {
            let name = name.trim_end_matches('\t');
            name == path || name.strip_prefix("a/") == Some(path.as_str())
        })
    };
    while !names_it(lines.next()?) {}
    if lines.next()?.trim_end() != "+++ /dev/null" {
        return None;
    }
    let count = lines.next()?.strip_prefix("@@ -1")?.split(' ').next()?;
    let count = match count.strip_prefix(',') {
        Some(count) => count.parse::<usize>().ok()?,
        None => 1,
    };
    let source: Vec<&str> = lines
        .take(count)
        .map_while(|line| line.strip_prefix('-'))
        .collect();
    (source.len() == count).then(|| source.join("\n"))
}

fn assertions(test: &TestFact) -> impl Iterator<Item = Assertion> + '_ {
    test.assertions.iter().map(|oracle| Assertion {
        file: test.file.clone(),
        test: test.name.clone(),
        text: oracle.text.split_whitespace().collect(),
        rank: oracle.strength.rank(),
    })
}

/// Base assertions that no head assertion stands in for. An equal assertion
/// stands in from any test, so a moved or renamed test loses nothing. In the
/// same test an assertion at least as strong stands in too, so a corrected
/// expected value or a stronger check loses nothing.
fn lost(mut before: Vec<Assertion>, mut after: Vec<Assertion>) -> Vec<WeakenedTest> {
    let same_test = |old: &Assertion, new: &Assertion| old.file == new.file && old.test == new.test;
    pair_off(&mut before, &mut after, |old, new| {
        old.text == new.text && same_test(old, new)
    });
    pair_off(&mut before, &mut after, |old, new| old.text == new.text);
    // The strongest old assertion first, each against the weakest that will
    // do, so one strong new check never hides that a second one is gone.
    before.sort_by_key(|old| std::cmp::Reverse(old.rank));
    after.sort_by_key(|new| new.rank);
    pair_off(&mut before, &mut after, |old, new| {
        same_test(old, new) && new.rank >= old.rank
    });
    let mut tests: Vec<WeakenedTest> = Vec::new();
    for old in before {
        match tests
            .iter_mut()
            .find(|test| test.file == old.file && test.name == old.test)
        {
            Some(test) => test.lost_assertions += 1,
            None => tests.push(WeakenedTest {
                file: old.file,
                name: old.test,
                lost_assertions: 1,
            }),
        }
    }
    tests.sort();
    tests
}

/// Drop each old assertion a new one stands in for, using each new one once.
fn pair_off(
    before: &mut Vec<Assertion>,
    after: &mut Vec<Assertion>,
    stands_in: impl Fn(&Assertion, &Assertion) -> bool,
) {
    before.retain(
        |old| match after.iter().position(|new| stands_in(old, new)) {
            Some(at) => {
                after.remove(at);
                false
            }
            None => true,
        },
    );
}

#[cfg(test)]
mod tests;

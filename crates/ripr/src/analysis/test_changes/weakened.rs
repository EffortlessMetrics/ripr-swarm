//! Tests that lost assertions in a change that edits no production Rust code
//! (#21179). The gate judges changed production lines, so such a change has
//! nothing to judge and would otherwise read as a clean result.

use super::{ChangedFile, DisclosureBudget, head_blob, is_rust_path, reconstruct_old_source};
use crate::analysis::facts::{RustIndex, TestFact};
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
    files: &[ChangedFile],
    budget: &mut DisclosureBudget,
) -> Vec<WeakenedTest> {
    collect(root, head, files, budget)
        .map(|(before, after)| lost(before, after))
        .unwrap_or_default()
}

/// The assertions of the changed files before and after the change. `None`
/// when the change is not known to be test code only.
fn collect(
    root: &Path,
    head: &str,
    files: &[ChangedFile],
    budget: &mut DisclosureBudget,
) -> Option<(Vec<Assertion>, Vec<Assertion>)> {
    let layout = SourceRoleContext::empty();
    let changed = files.iter().filter(|file| {
        is_rust_path(&file.path) && !(file.added_lines.is_empty() && file.removed_lines.is_empty())
    });
    let (mut before, mut after) = (Vec::new(), Vec::new());
    for file in changed {
        crate::analysis::cancellation::checkpoint().ok()?;
        let role = classify_with(&file.path, &layout);
        if !matches!(
            role,
            SourceRole::TestEvidence | SourceRole::ProductionSubject
        ) {
            // A bench, an example or a fixture: no production code, no test.
            if matches!(role, SourceRole::ProductionLikeTestInfrastructure) {
                return None;
            }
            continue;
        }
        let source = head_blob(root, head, &file.path, budget)??;
        let facts = RaRustSyntaxAdapter
            .summarize_file(&file.path, &source)
            .ok()?;
        if facts.used_lexical_fallback {
            return None;
        }
        after.extend(facts.tests.iter().flat_map(assertions));
        if role == SourceRole::ProductionSubject {
            let mut index = RustIndex::default();
            index.insert_file(file.path.clone(), facts, true);
            crate::analysis::probes::changed_lines_only_in_test_code(&index, file)?;
        }
        if !file.removed_lines.is_empty() {
            let old = reconstruct_old_source(&source, file)?;
            let facts = RaRustSyntaxAdapter.summarize_file(&file.path, &old).ok()?;
            if facts.used_lexical_fallback {
                return None;
            }
            before.extend(facts.tests.iter().flat_map(assertions));
        }
    }
    Some((before, after))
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

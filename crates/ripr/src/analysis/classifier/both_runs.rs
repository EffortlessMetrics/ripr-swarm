//! #21440: decides a finding by running the related tests on both versions of
//! the changed function.

use super::evidence::{ClassifiedProbeEvidence, macro_rules_bodies, mentions_identifier};
use crate::analysis::classify::{
    ProbeContext, RELATED_TESTS_RENDER_CAP, RelatedTestCandidateIndex, SoleChange, TwoRuns,
    relation_establishes_reach, run_both_versions,
};
use crate::analysis::diff::{ChangedFile, verified_base_owner};
use crate::analysis::facts::FunctionContainer;
use crate::analysis::mask_comments_and_strings;
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use crate::domain::{ExposureClass, ProbeFamily, RelatedTest};

/// #21440: the class once the related tests ran on the owner's old and new
/// text. The second part is given when one of them separates the two: whether
/// it does so by what the owner returns. A run that decides nothing keeps
/// `class`.
pub(super) fn decide_by_both_runs(
    context: &ProbeContext<'_>,
    evidence: &mut ClassifiedProbeEvidence,
    class: ExposureClass,
    changed_file: Option<&ChangedFile>,
    candidates: &RelatedTestCandidateIndex,
) -> (ExposureClass, Option<bool>) {
    let (Some(owner), Some(old_line)) = (context.owner_fn, context.owner_sole_change.as_deref())
    else {
        return (class, None);
    };
    if !context.workspace_complete {
        return (class, None);
    }
    let tests: Vec<&TestSummary> = context
        .related_tests
        .iter()
        .filter(|(_, reason)| relation_establishes_reach(*reason, true))
        .map(|(test, _)| *test)
        .collect();
    let line = context.probe.location.line;
    let change = SoleChange {
        line,
        old: old_line,
        file_otherwise_unchanged: context
            .owner_file_changed_lines
            .as_ref()
            .is_some_and(|lines| lines.iter().all(|changed| *changed == line)),
    };
    let runs = run_both_versions(
        owner,
        &change,
        &tests,
        context.index,
        candidates.owner_pin_syntax(),
    );
    if runs.is_none() || !is_the_base_function(owner, changed_file, candidates, context.index) {
        return (class, None);
    }
    match runs {
        Some(TwoRuns::Separated(run)) if class != ExposureClass::Exposed => {
            // The assertion needs a row of its own in the report.
            let matching = |row: &RelatedTest| {
                row.name == run.test && row.file == run.file && row.line == run.line
            };
            let rows = &evidence.related_tests;
            let shown = rows
                .iter()
                .any(|row| matching(row) && row.oracle.as_deref() == Some(run.assertion.as_str()))
                || (evidence.related_tests_matched_total == rows.len()
                    && rows.len() < RELATED_TESTS_RENDER_CAP
                    && rows.iter().any(matching));
            if shown {
                (
                    evidence.apply_separating_test(&run, context.probe),
                    Some(run.returns),
                )
            } else {
                (class, None)
            }
        }
        Some(TwoRuns::AllAgree { test })
            if class == ExposureClass::Exposed
                && match context.probe.family {
                    ProbeFamily::Predicate | ProbeFamily::ReturnValue => true,
                    // A call the new line still makes could be deleted next.
                    ProbeFamily::CallDeletion => {
                        let call = context.probe.expression.trim_end_matches(';').trim();
                        !owner.body.contains(call)
                    }
                    _ => false,
                }
                && only_tests_run(owner, &tests, context.index) =>
        {
            (evidence.withhold_agreeing_runs(&test, context.probe), None)
        }
        _ => (class, None),
    }
}

/// Whether the tests ran this very function before the diff too, and not
/// another one that a module declaration or a `cfg` put in its place.
fn is_the_base_function(
    owner: &FunctionSummary,
    changed_file: Option<&ChangedFile>,
    candidates: &RelatedTestCandidateIndex,
    index: &RustIndex,
) -> bool {
    changed_file
        .zip(index.files().get(&owner.file))
        .and_then(|(changed, facts)| {
            verified_base_owner(
                facts.source.as_ref(),
                &owner.file,
                changed,
                candidates.module_declarations(),
                &owner.name,
                owner.start_line,
                owner.end_line,
            )
        })
        .is_some_and(|base| !base.cfg_gated)
}

/// Whether nothing beside `tests` may run `owner`. A function that names it
/// may, unless only `tests` name that function: they ran with it, or did not
/// need it. So a test no relation shows can not notice the change.
fn only_tests_run(owner: &FunctionSummary, tests: &[&TestSummary], index: &RustIndex) -> bool {
    let is_test = |function: &FunctionSummary| {
        tests
            .iter()
            .any(|test| test.file == function.file && test.name == function.name)
    };
    let in_macro = |name: &str| {
        index.files().values().any(|file| {
            macro_rules_bodies(&file.source)
                .iter()
                .any(|body| mentions_identifier(body, name))
        })
    };
    let users = |used: &FunctionSummary| -> Vec<&FunctionSummary> {
        let private = is_private_to_its_file(used, index);
        index
            .functions()
            .iter()
            .filter(|function| {
                function.id != owner.id
                    && function.id != used.id
                    && (!private || function.file == used.file)
                    && !is_test(function)
                    && may_run(function, used)
            })
            .collect()
    };
    !in_macro(&owner.name)
        && users(owner).into_iter().all(|helper| {
            helper.item.container == FunctionContainer::Free
                && users(helper).is_empty()
                && !in_macro(&helper.name)
        })
}

/// Whether no other file can name `function`: it is not `pub`, and its file has
/// no child module elsewhere that sees it through `super`.
fn is_private_to_its_file(function: &FunctionSummary, index: &RustIndex) -> bool {
    index.files().get(&function.file).is_some_and(|facts| {
        let masked = mask_comments_and_strings(&facts.source);
        let declares_file_module = masked.match_indices("mod ").any(|(at, found)| {
            masked[at + found.len()..]
                .trim_start_matches(|c: char| c.is_alphanumeric() || matches!(c, '_' | '#' | ' '))
                .starts_with(';')
        });
        function.body.trim_start().starts_with("fn ")
            && !declares_file_module
            && !masked.contains("include!")
    })
}

/// Whether the text of `function` may run `used`. A field called like a free
/// function (`self.limit`, `limit: 3`) does not run it.
fn may_run(function: &FunctionSummary, used: &FunctionSummary) -> bool {
    let name = used.name.as_str();
    if !mentions_identifier(&function.body, name) {
        return false;
    }
    if used.item.container != FunctionContainer::Free {
        return true;
    }
    let text = mask_comments_and_strings(&function.body);
    let word = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(name).any(|(at, _)| {
        let (before, after) = (&text[..at], &text[at + name.len()..]);
        if before.ends_with(word) || after.starts_with(word) {
            return false;
        }
        let (before, after) = (before.trim_end(), after.trim_start());
        let field = before.ends_with('.') && !before.ends_with("..")
            || after.starts_with(':') && !after.starts_with("::");
        !field
    })
}

//! File scope of `vi.mock(...)` / `jest.mock(...)` for the `mocked_module`
//! static limit (#17532, RIPR-SPEC-0243 "Static limits").
//!
//! A runner hoists a module mock and applies it to the tests of the file that
//! declares it, plus every test a setup file governs (`setup_file_mocks`
//! copies those into each governed test's `mocks_in_file`). A mock in one
//! test file never replaces a module for a test in another file. The mock
//! collector (`mock_paths_from_candidates`) still unions every related file's
//! local mocks, so an unrelated module mocked in another file used to put the
//! limit, and its "validate the real substitution" advice, on a finding that
//! an unmocked test file credits on its own.
//!
//! The rule here is counterfactual and narrow. It only lifts the limit from
//! an `exposed` finding, and only when both of these classify `exposed`:
//!
//! 1. the same changed line with only tests that declare no local mocks and
//!    inherit none that bears on the owner. Other inherited mocks still
//!    participate in relation resolution and rule 8, so a substituted owner or
//!    changed callee cannot supply this reading;
//! 2. the same changed line with every related test and no mock paths: the
//!    reading the finding gets once the limit is gone, so every other rule
//!    (including the ones a static limit skips) still has its say.
//!
//! The second reading is the one returned, with an evidence line naming the
//! deciding unmocked files and the mocked ones. Any other outcome keeps the
//! original finding and its limit. Nothing is promoted: the original class is
//! already `exposed`, and a weak or unknown finding keeps the limit because a
//! mocked file's test may discriminate in a way static evidence cannot see.
//! Rule 8 (a mocked changed-line callee) is untouched: it reclassifies to
//! `static_unknown`, so its findings never reach this rule, and it already
//! reads each exposing file's own mocks.

use super::classifier::OwnerLineContext;
use super::*;

/// Test files named per side of the evidence line, before "and N more".
const MAX_NAMED_FILES: usize = 3;

/// `classify` applied to `context`, with the `mocked_module` limit lifted
/// under the file-scope rule in the module docs.
pub(crate) fn classify_with_file_scoped_mocks<'a>(
    context: &OwnerLineContext<'a>,
    classify: impl Fn(&OwnerLineContext<'a>) -> Option<Finding>,
) -> Option<Finding> {
    let finding = classify(context)?;
    if finding.class != ExposureClass::Exposed
        || finding.static_limit_kind != Some(StaticLimitKind::MockedModule)
    {
        return Some(finding);
    }
    let (unmocked, mocked): (Vec<_>, Vec<_>) = context
        .related_candidates
        .iter()
        .copied()
        .partition(|candidate| {
            candidate.local_mock_count == 0
                && !candidate.test.mocks_in_file.iter().any(|mock| {
                    context
                        .mock_paths
                        .iter()
                        .any(|path| path == mock.specifier())
                })
        });
    if unmocked.is_empty() || mocked.is_empty() {
        return Some(finding);
    }
    let unmocked_files = distinct_files(&unmocked);
    let mocked_files = distinct_files(&mocked);
    let deciding = classify(&with_candidates(context, unmocked));
    if !deciding.is_some_and(|reading| reading.class == ExposureClass::Exposed) {
        return Some(finding);
    }
    let cleared = classify(&with_candidates(
        context,
        context.related_candidates.clone(),
    ));
    match cleared {
        Some(mut scoped)
            if scoped.class == ExposureClass::Exposed
                && scoped.static_limit_kind != Some(StaticLimitKind::MockedModule) =>
        {
            scoped
                .evidence
                .push(scope_evidence_line(&unmocked_files, &mocked_files));
            Some(scoped)
        }
        _ => Some(finding),
    }
}

/// `context` with other related candidates and no mock paths: the candidates
/// given either mock nothing, or are read with the mocks left out.
fn with_candidates<'a>(
    context: &OwnerLineContext<'a>,
    related_candidates: Vec<TypeScriptRelatedCandidate<'a>>,
) -> OwnerLineContext<'a> {
    OwnerLineContext {
        related_candidates,
        several_owner_lines_changed: context.several_owner_lines_changed,
        mock_paths: Vec::new(),
        mock_carriers: None,
        named_limitations_from_ownership: context.named_limitations_from_ownership.clone(),
        named_limitations_from_spy: context.named_limitations_from_spy.clone(),
        added_guard: context.added_guard.clone(),
        single_line_replacement: context.single_line_replacement,
        versions: context.versions.clone(),
        result_reading: std::sync::OnceLock::new(),
        identity_owner: context.identity_owner.clone(),
        deleted_line: context.deleted_line,
        single_owner_replacement: context.single_owner_replacement,
        changed_line_runs: context.changed_line_runs.clone(),
        owner_brace_structure_changed: context.owner_brace_structure_changed,
        old_owner: context.old_owner.clone(),
        math_patched_elsewhere: context.math_patched_elsewhere,
        removed_throw_candidates: context.removed_throw_candidates.clone(),
        changes: context.changes.clone(),
        removed_lines_keep_names: context.removed_lines_keep_names,
        cross_module_fan_in_limited: context.cross_module_fan_in_limited,
        tested_callers: context.tested_callers.clone(),
        collection_member_scan: context.collection_member_scan.for_same_run(),
        untraced_reach: context.untraced_reach.clone(),
        caller_reach: context.caller_reach.clone(),
        untied_build_output: context.untied_build_output.clone(),
        changed_paths: context.changed_paths.clone(),
        handwritten_files: context.handwritten_files.clone(),
        changed_lines: context.changed_lines.clone(),
        changed_module: context.changed_module.clone(),
        named_object_sites: context.named_object_sites.clone(),
        unrecognized_runner: context.unrecognized_runner.clone(),
        skipped_call: context.skipped_call.clone(),
        ref_write: context.ref_write.clone(),
    }
}

fn distinct_files(candidates: &[TypeScriptRelatedCandidate<'_>]) -> Vec<String> {
    let mut files: Vec<String> = Vec::new();
    for candidate in candidates {
        // Slash-unified like every other rendered finding path
        // (`paths::normalized_path`): a native `display()` would spell
        // `a\b.ts` on Windows while the evidence contract reads `a/b.ts`.
        let file = super::paths::normalized_path(&candidate.test.file);
        if !files.contains(&file) {
            files.push(file);
        }
    }
    files
}

fn named(files: &[String]) -> String {
    let shown = files
        .iter()
        .take(MAX_NAMED_FILES)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    match files.len().checked_sub(MAX_NAMED_FILES) {
        Some(rest) if rest > 0 => format!("{shown} and {rest} more"),
        _ => shown,
    }
}

fn scope_evidence_line(unmocked_files: &[String], mocked_files: &[String]) -> String {
    format!(
        "typescript_mock_scope: exposed by related test file(s) that declare no local module mock ({}); module mocks in {} apply only to the tests of the file that declares them, so no `mocked_module` limit",
        named(unmocked_files),
        named(mocked_files)
    )
}

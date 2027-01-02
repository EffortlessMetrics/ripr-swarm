mod argparse_edit;
mod conditional_default;

#[cfg(test)]
mod property_tests;

#[derive(Clone, Debug)]
struct PredicateBoundaryGap {
    activation: BoundaryActivation,
    discriminator: Option<String>,
    reason: String,
}

use super::approx_band::{
    PythonBandReading, PythonBandSource, PythonBandVerdict, python_band_reading,
};
use super::arm_activation;
use super::assertion_selection::{
    PythonAssertionFocus, PythonAssertionSelection, select_relevant_assertion,
    strength_only_assertion,
};
use super::boundary::{BoundaryActivation, python_boundary_evidence};
use super::call_chain::call_chain_credits;
use super::caplog_text::{PythonLogVerdict, python_log_evidence};
use super::class_attr_pin;
use super::collection_config::named_for_no_runner;
use super::conditional_defs::ConditionalDefinition;
use super::conditional_expression;
use super::dataclass_default::dataclass_default_credits;
use super::discriminators::{
    python_missing_discriminators, python_multiline_return_dict_entry_discriminator,
    python_raised_message_discriminator,
};
use super::dunder_truthiness;
use super::effect_alignment;
use super::except_clause;
use super::exception_variant::exception_variant_credits;
use super::guard_activation;
use super::handler_entry;
use super::imported_call_operator::imported_call_credits;
use super::loop_entry;
use super::message_call::{only_emits_a_message, watches_messages};
use super::message_pin;
use super::module_value::{
    ModuleConstantEvidence, ModuleEdit, ModuleValueCredit, module_constant_evidence,
};
use super::no_behavior::{
    BracketLine, bare_string_statement_text, changed_default_overridden_params,
    format_param_name_list, is_annotation_only_def_change, is_annotation_only_local_change,
    is_annotation_only_var_change, is_comment_or_whitespace_only_change,
    is_new_def_header_without_defaults, is_python_no_behavior_line_at,
    is_structural_def_header_text,
};
use super::owner_result_field::{owner_result_field_read, unread_owner_result_field};
use super::probe_shape::{
    canonical_python_gap_for, classify_probe_shape_with_old, python_flow_sink_for,
    python_infection_evidence, python_propagation_evidence,
};
use super::raised_response::raised_literal_credits;
use super::related_tests::{
    PythonRelatedCandidate, PythonRelationKind, RelatedCandidateMemo, class_no_related_test_names,
    cross_module_callers_exceed_cap, helper_caller_chain_cut, helper_owner_call_candidates,
    prefer_candidates_passing_changed_parameters, python_method_owner_has_no_bound_test,
    python_repair_placement_for_owner, related_test_candidates, related_tests_for_candidates,
    sort_related_candidates, unfollowed_method_caller, verify_command_for_test,
};
use super::row_miss::{RowMissChange, annotate_row_misses, unconfirmed_strong_row};
use super::self_container_reader;
use super::sink_alignment::field_apart::FieldsApart;
use super::sink_alignment::{
    AlignmentPrep, AlignmentSite, ChangedLineFacts, CreditedAssertion, SinkAlignment,
    SinkAlignmentChange, classify_sink_alignment_prepared, enclosing_literal_pair,
    owner_global_names, same_class_raise_argument_edit, sink_alignment_and_rows,
};
use super::static_limits::{
    IMPORTED_NAME_LIMIT_EVIDENCE, LAMBDA_LIMIT_EVIDENCE, PythonStaticLimit, caller_chain_cut_limit,
    caller_reach_limit, contains_lambda_keyword, cross_module_reach_limit,
    example_rows_leave_generated_inputs_open, heuristic_only_relation_limit,
    implicit_dunder_dispatch_limit, integer_literal_swap,
    module_helper_dunder_caller_dispatch_limit, module_object_rebind_limit,
    opaque_decorated_caller_limit, reached_in_test_file_limit, reached_through_caller_limit,
    removed_decorator_limit, static_limit_for_focused_change, unpinned_equality_dunder_limit,
    unresolved_pytest_fixture_names,
};
use super::table_rows::python_unvaried_table_operand;
use super::term_activation::python_inactive_term_evidence;
use super::transitive_reach::{apply_python_no_static_path_limit, has_named_reach_witness};
use super::type_guard::removed_type_guard_credit;
use super::{
    PythonOracleShape, PythonOwner, PythonTest, fingerprint_probe_id, normalize_python_expression,
    owner_for_changed_line, python_no_family_relevant_missing_summary,
    python_recommended_next_step, python_weak_missing_summary, stop_reason_for_python_static_limit,
};
use crate::analysis::diff::lines_look_alike;
use crate::analysis::probes::{collision_ordinals, collision_rank_key};
use crate::domain::StaticLimitKind;
use crate::domain::{
    Confidence, DiscriminatorShape, ExposureClass, Finding, LanguageId as DomainLanguageId,
    LanguageStatus, MissingDiscriminatorFact, OracleKind, OracleStrength, OwnerKind, Probe,
    ProbeFamily, RevealEvidence, RiprEvidence, SourceLocation, StageEvidence, StageState,
    indefinite_article,
};
use std::path::Path;

/// Opening of the `no_static_path` Missing line when no related Python test
/// was found. It says what ripr could not find, not that no test exists:
/// real mutation runs kill most changes ripr reads this way (#2379), so the
/// line asks the user to check existing tests before adding one.
pub(super) const NO_PYTHON_TEST_REFERENCE_PREFIX: &str =
    "ripr found no Python test that references ";

/// The Missing line for a weak finding whose strong assertions are not seen to
/// read the owner's output. It is replaced when a row says ripr could not tell.
fn output_not_observed_missing(owner: &PythonOwner) -> String {
    format!(
        "A strong Python oracle reaches `{}`, but its assertion does not observe the changed owner's output; static evidence cannot confirm the changed behavior is discriminated. Add an assertion on the changed owner's output.",
        owner.name
    )
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(super) fn classify_change(
    file: &Path,
    line: usize,
    line_text: &str,
    owners: &[PythonOwner],
    all_tests: &[PythonTest],
) -> Option<Finding> {
    classify_change_with_old(file, line, line_text, None, owners, all_tests)
}

#[cfg(test)]
pub(super) fn classify_change_with_old(
    file: &Path,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
    owners: &[PythonOwner],
    all_tests: &[PythonTest],
) -> Option<Finding> {
    classify_change_with_source(
        file,
        line,
        line_text,
        old_line_text,
        owners,
        all_tests,
        None,
    )
}

/// Classify with the new-side source text of the changed file when the
/// caller has it. The guarded-arm activation gate (#7392) reads the owner
/// body to find the `if` arms enclosing the changed line; without source
/// text that gate stays off and the existing verdict stands.
#[cfg(test)]
pub(super) fn classify_change_with_source(
    file: &Path,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
    owners: &[PythonOwner],
    all_tests: &[PythonTest],
    owner_source: Option<&str>,
) -> Option<Finding> {
    // The file before a one-line edit is the new one with the line put back.
    let old_source = owner_source.zip(old_line_text).map(|(source, old)| {
        let mut lines: Vec<&str> = source.lines().collect();
        if let Some(changed) = line.checked_sub(1).and_then(|at| lines.get_mut(at)) {
            *changed = old;
        }
        lines.join("\n")
    });
    classify_change_full(
        file,
        line,
        line_text,
        old_line_text,
        owners,
        all_tests,
        PythonNoBehaviorContext {
            old_source: old_source.as_deref(),
            ..PythonNoBehaviorContext::default()
        },
        owner_source,
        None,
        None,
    )
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct PythonNoBehaviorContext<'a> {
    pub(super) new_line_in_docstring: bool,
    pub(super) old_line_in_docstring: bool,
    /// The changed line lies in the body of `if TYPE_CHECKING:`, which never
    /// runs (`type_checking_block.rs`, #14156).
    pub(super) new_line_type_checking_only: bool,
    /// The paired old line lay in such a body of the old file.
    pub(super) old_line_type_checking_only: bool,
    /// The changed line lies inside a string literal that crosses a line
    /// break, or the file could not be lexed to rule that out. A spacing or
    /// comment-looking change there edits the string (#10706).
    pub(super) new_line_in_multiline_string: bool,
    /// A changed `#` row carries string content on this side (#21928).
    pub(super) new_hash_data: bool,
    pub(super) old_hash_data: bool,
    /// A would-be separator is part of string data (#21928). The row can
    /// look like a comment, bare string, parameter or annotated binding.
    pub(super) new_data_comma: bool,
    /// The old side has its own token, if the line is still paired.
    pub(super) old_data_comma: bool,
    /// Predicate boundary readers abstain only on a strict physical interior
    /// line of a multiline string, not a delimiter line that also holds code
    /// (#22316).
    pub(super) multiline_string_boundary_abstain: bool,
    /// Strict multiline-string interior whose literal is returned directly.
    pub(super) multiline_string_return_literal_interior: bool,
    /// Bracket-continuation facts for the changed line (#13875).
    pub(super) brackets: BracketLine<'a>,
    /// The changed line is the first line of its enclosing owner, and that
    /// owner's span carries at least one other added behavior line.
    pub(super) opens_owner_with_added_body: bool,
    /// The changed line only names parameters or opens/closes a multi-line
    /// `def` header (`no_behavior::multi_line_def_header_span`).
    pub(super) structural_def_header_line: bool,
    /// The changed line lies inside a multi-line `def` header, so any
    /// parameter default on it is the owner's own default.
    pub(super) multi_line_def_header_line: bool,
    /// The changed line sits directly in a multi-line `def` header's
    /// parameter list and its paired old line differs only in a type
    /// annotation (#20545).
    pub(super) annotation_only_def_header_line: bool,
    /// An inclusive comparison placed over the old body (#22074).
    pub(super) wrapped_guard: bool,
    /// The file's whole diff is this one added line replacing one removed
    /// line, so the old module is the new source with that line put back
    /// (`module_value.rs`, #9423). A diff with any other changed line cannot
    /// reconstruct the old module and keeps the abstention.
    pub(super) sole_line_replacement: bool,
    /// The file before the edit, when it could be rebuilt (#21999).
    pub(super) old_source: Option<&'a str>,
    /// Original owner for a length comparison edited alongside other lines.
    pub(super) previous_length: Option<super::boundary::PreviousLength<'a>>,
    /// The only changed line in this file was inserted or deleted.
    pub(super) sole_unpaired_line: bool,
    /// The changed line is a one-line `if X:` header with no further arm
    /// whose whole body this diff added (`added_condition.rs`, #21599).
    pub(super) added_if_arm_all_new: bool,
    /// The changed line is the header of an `if` / `elif` arm the diff
    /// inserts whole (`boundary/inserted_guard.rs`, #21929).
    pub(super) inserted_guard: bool,
    /// The diff adds the whole function around the changed line (#21998).
    pub(super) in_added_function: bool,
    /// The complete unpaired literal case that contains this probe, on its own side.
    pub(super) whole_match_arm: Option<super::match_alternatives::WholeArmEdit>,
    /// The current per-file import check used the raw workspace write view
    /// and all admitted module spellings, before legacy path refusal flags.
    pub(super) module_import_unshadowed: bool,
    /// The current bounded workspace scan found no source, package or compiled
    /// module that can replace the imported pytest framework. Only the bounded
    /// class-only exception reading consumes this positive admission fact.
    pub(super) pytest_import_unshadowed: bool,
    /// Workspace sources for unread reach checks on package `__all__` star exports
    /// (#22149).
    pub(super) workspace_sources: Option<&'a std::collections::HashMap<std::path::PathBuf, String>>,
    /// The changed line edits one literal of a `raise HTTPException(...)` in a
    /// route handler, and the workspace scan found a value only that raise can
    /// answer (`raised_response::raised_literal_edit`, #20407).
    pub(super) raised_literal: Option<&'a super::raised_response::RaisedLiteralEdit>,
    /// Only the tests that execute this exact module entry line as main.
    pub(super) entry_test_indices: &'a [usize],
    /// Tests directly comparing a changed annotation at this physical line.
    pub(super) annotation_readers: &'a [usize],
    /// The changed line raises a class its module imports plainly, and the
    /// workspace scan found that class defined once as a plain exception in
    /// one unshadowed source and named by no other production source
    /// (`exception_variant::imported_raise_class_sole_site`, #15356).
    pub(super) imported_raise_class_sole_site: bool,
    /// The changed line raises a class its module imports plainly, and the
    /// workspace scan found that class bound once in one unshadowed source by
    /// a class statement over builtin exceptions, never an alias of a builtin
    /// (`exception_variant::imported_raise_class_distinct`, #15356 residual).
    pub(super) imported_raise_class_distinct: bool,
    /// What a multi-line diff does to this owner's loop headers. Without an
    /// isolated old-body witness, sibling edits cannot borrow oracle credit
    /// from a replaced header.
    pub(super) loop_edit: super::range_activation::LoopEdit,
    /// The changed line is a deleted decorator of the function owner it is
    /// classified for (`deleted_lines::decorated_owner`, #18097).
    pub(super) removed_decorator: bool,
    /// The test comparison that holds only while the changed `return` or
    /// `raise` line, or a message set right above one, supplies its fixed text (`distinct_text.rs`, #21345).
    pub(super) distinct_text: Option<&'a super::distinct_text::DistinctTextUse>,
}

impl PythonNoBehaviorContext<'_> {
    fn added_code(&self, line: usize) -> super::boundary::AddedCode<'_> {
        super::boundary::AddedCode {
            line: Some(line),
            previous_length: self.previous_length,
            arm: self.inserted_guard.then_some(line),
            wrapped: self.wrapped_guard.then_some(line),
            all_new: self.inserted_guard || self.in_added_function,
        }
    }

    /// String content inside a multiline literal is data, not a predicate the
    /// boundary readers may read as code (#22316).
    pub(super) fn abstain_boundary_readers(&self) -> bool {
        self.multiline_string_boundary_abstain
    }
}

/// An old declaration line (`def`, `async def`, `class` or a decorator) in
/// the position of a new `def` header makes it a changed declaration, however
/// few tokens the two share (#7556).
pub(super) fn is_python_declaration_line(text: &str) -> bool {
    let trimmed = text.trim_start();
    ["def ", "async def ", "class ", "@"]
        .iter()
        .any(|prefix| trimmed.starts_with(prefix))
}

/// Content pairing matches old and new lines on their trimmed text, but in
/// Python a change of indentation moves the line into or out of a block, which
/// is behavior of its own. The annotation-only guards suppress a probe, so they
/// fail closed when the paired lines sit at different depths (#7556).
fn same_indentation(old: &str, new: &str) -> bool {
    let leading = |text: &str| {
        text.chars()
            .take_while(|c| c.is_whitespace())
            .collect::<String>()
    };
    leading(old) == leading(new)
}

/// Classify a change with the new-side source text of the changed file. The
/// guarded-arm activation gate (#7392) reads the owner body to find the `if`
/// arms enclosing the changed line; without source text that gate stays off
/// and the existing verdict stands.
#[allow(
    clippy::too_many_arguments,
    reason = "entry point mirrors the per-line classification inputs; bundling them would hide which caller lacks each input"
)]
#[cfg(test)]
pub(super) fn classify_change_with_context(
    file: &Path,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
    owners: &[PythonOwner],
    all_tests: &[PythonTest],
    no_behavior: PythonNoBehaviorContext<'_>,
    owner_source: Option<&str>,
) -> Option<Finding> {
    classify_change_full(
        file,
        line,
        line_text,
        old_line_text,
        owners,
        all_tests,
        no_behavior,
        owner_source,
        None,
        None,
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "same classification inputs plus run-local producer provenance"
)]
pub(super) fn classify_change_with_value_origins<'a>(
    file: &Path,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
    owners: &[PythonOwner],
    all_tests: &'a [PythonTest],
    no_behavior: PythonNoBehaviorContext<'_>,
    owner_source: Option<&str>,
    origins: &mut crate::value_origins::ValueOrigins,
    related: Option<&mut RelatedCandidateMemo<'a>>,
) -> Option<Finding> {
    classify_change_full(
        file,
        line,
        line_text,
        old_line_text,
        owners,
        all_tests,
        no_behavior,
        owner_source,
        Some(origins),
        related,
    )
}

/// Classify a change from producer-owned owner, relation, and oracle facts.
/// Discriminator narration follows the final class, not oracle strength alone.
/// The optional new-side `owner_source` feeds the guarded-arm activation
/// gate (#7392); without it that gate stays off.
#[allow(
    clippy::too_many_arguments,
    reason = "the no-behavior context and source are independent optional inputs threaded from distinct callers"
)]
fn classify_change_full<'a>(
    file: &Path,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
    owners: &[PythonOwner],
    all_tests: &'a [PythonTest],
    no_behavior: PythonNoBehaviorContext<'_>,
    owner_source: Option<&str>,
    value_origins: Option<&mut crate::value_origins::ValueOrigins>,
    mut related: Option<&mut RelatedCandidateMemo<'a>>,
) -> Option<Finding> {
    let _relation_scope = super::related_tests::install_classify_relation_scope_if_needed(
        no_behavior.workspace_sources,
    );
    // No-op / no-behavior-delta guard (#1279): a docstring-only, comment-only, or
    // blank-line change has no runtime behavior, so there is nothing for a test to
    // discriminate. Emit no probe — crediting `exposed` here would falsely imply the
    // tests notice a behavior change that does not exist. The change is a no-op only
    // when BOTH sides are non-behavioral: if real code was replaced by a docstring
    // (old line behavioral), keep analyzing rather than silently dropping it.
    // A line in a type-checking-only block (#14156) is the same kind of fact:
    // it never runs. Runtime code moved INTO such a block (old line
    // behavioral) keeps its probe.
    // A row of literal data only looks like Python when read in isolation.
    // Keep the actual docstring and type-only evidence on both sides.
    let new_text_is_noop = |in_brackets| {
        !no_behavior.new_hash_data
            && !no_behavior.new_data_comma
            && is_python_no_behavior_line_at(line_text, in_brackets)
    };
    let old_text_is_noop = |old: &str, in_brackets| {
        !no_behavior.old_hash_data
            && !no_behavior.old_data_comma
            && is_python_no_behavior_line_at(old, in_brackets)
    };
    let new_is_noop = no_behavior.new_line_in_docstring
        || no_behavior.new_line_type_checking_only
        || new_text_is_noop(no_behavior.brackets.new_in);
    let old_is_noop = old_line_text.is_none_or(|old| {
        no_behavior.old_line_in_docstring
            || no_behavior.old_line_type_checking_only
            || old_text_is_noop(old, no_behavior.brackets.old_in)
    });
    if new_is_noop && old_is_noop {
        return None;
    }
    // A bare string inside brackets is behavior, but only its statement says
    // what kind (#13875). With no statement span (an unlexable file) there is
    // nothing to shape it by, so it keeps the earlier no-op reading rather than
    // a bare string's default shape and an oracle it does not have. An
    // unlexable new file counts every line as in brackets with no span; then
    // the old side has no trustworthy bracket evidence either, so it is read
    // bracket-blind too.
    let new_file_unlexed = no_behavior.brackets.new_in && no_behavior.brackets.span.is_none();
    let old_reads_noop = if new_file_unlexed {
        old_line_text
            .is_none_or(|old| no_behavior.old_line_in_docstring || old_text_is_noop(old, false))
    } else {
        old_is_noop
    };
    if new_text_is_noop(false)
        && !line_text.trim().is_empty()
        && !line_text.trim_start().starts_with('#')
        && no_behavior.brackets.span.is_none()
        && old_reads_noop
    {
        return None;
    }
    // Trailing-comment / inter-token-whitespace guard (#10706): the same
    // statement with a comment or spacing added runs identically, so there is
    // no behavior delta and no probe. The gap id and discriminator would
    // otherwise embed the comment text.
    if let Some(old) = old_line_text
        && !no_behavior.new_line_in_multiline_string
        && is_comment_or_whitespace_only_change(old, line_text)
    {
        return None;
    }
    // Structural `def`-header guard: `self,`, `key,`, `):` inside a
    // multi-line header carry no behavior of their own (cachetools c0fdf6a
    // probed nine such lines of a reflowed `__setitem__` signature). A paired
    // old line must be structural too, so `key=None,` -> `key,` keeps its probe.
    // `null,` in a JSON default is data even though it resembles a parameter.
    if no_behavior.structural_def_header_line
        && !no_behavior.new_data_comma
        && !no_behavior.old_data_comma
        && old_line_text.is_none_or(is_structural_def_header_text)
    {
        return None;
    }
    // The same annotation-only reading for one line of a multi-line header
    // (#20545): `value: float | str,` -> `value: float | int,` or
    // `) -> str:` -> `) -> str | None:` leaves the runtime signature as it
    // was, so a test that reaches the owner has nothing on that line to tell
    // apart.
    if no_behavior.annotation_only_def_header_line && !no_behavior.new_line_in_multiline_string {
        return None;
    }
    // Annotation-only `def`-header guard (#1289): Python does not enforce type
    // annotations at runtime, so a `def` change that touches only parameter/return
    // annotations — leaving the callable's runtime signature (name, parameter names
    // and order, default VALUES, *args/**kwargs, async-ness) unchanged — has no
    // behavior delta. Emit no probe rather than crediting `exposed` from a test that
    // reaches the owner. Requires the paired old line; fails closed when anything
    // beyond an annotation differs (e.g. a default-value change, which IS behavioral).
    // A line inside a multi-line string (or in a file that could not be
    // lexed) is data, not a header, so it keeps its probe (#11888).
    if let Some(old) = old_line_text
        && !no_behavior.new_line_in_multiline_string
        && same_indentation(old, line_text)
        && is_annotation_only_def_change(old, line_text)
    {
        return None;
    }
    // New-declaration guard: a `def` header that opens a NEW owner whose body
    // carries its own added lines has no behavior of its own — the body lines
    // are the probes. Crediting `exposed` here would claim a discriminator for
    // a line with nothing to discriminate. A replacement block pairs the header
    // with whatever old line stood in its position, so only an old
    // declaration line, or an old line that looks like it, marks a changed
    // header (#7556): a rename that shares few tokens is still a changed header.
    // Fails closed on a changed header, a default value (runtime behavior), a
    // one-line `def f(x): return x`, and a multi-line header.
    if old_line_text
        .is_none_or(|old| !is_python_declaration_line(old) && !lines_look_alike(old, line_text))
        && no_behavior.opens_owner_with_added_body
        && is_new_def_header_without_defaults(line_text)
    {
        return None;
    }
    let file_owners = match related.as_deref_mut() {
        Some(memo) => memo.owners_around(file, owners),
        None => owners,
    };
    let owner = owner_for_changed_line(file, line, file_owners)?;
    // A comprehension with a literal false filter or empty iterable
    // never evaluates its element, regardless of which callable it binds.
    if no_behavior.sole_line_replacement
        && !no_behavior.new_line_in_multiline_string
        && !no_behavior.brackets.new_in
        && !no_behavior.brackets.old_in
        && let Some(old) = old_line_text
        && super::closure_argument::skipped_comprehension_argument(old, line_text)
    {
        return None;
    }
    // Equivalent-literal guard (#17255): `x = 0` before `return x * 2`
    // changed to `return x * 3` returns `0` both ways on every call, so the
    // edit has no behavior delta and no test could notice it.
    if let Some(old) = old_line_text
        && !no_behavior.new_line_in_multiline_string
        && super::constant_arithmetic::changed_expression_is_equivalent(
            old,
            line_text,
            line,
            owner,
            owner_source,
        )
    {
        return None;
    }
    let site = ChangeSite {
        file,
        line,
        owner,
        old_guard: None,
        deleted_membership: None,
    };
    let finding = classify_change_for_owner_with_value_origins(
        site.clone(),
        line_text,
        old_line_text,
        owners,
        all_tests,
        no_behavior,
        owner_source,
        value_origins,
        related,
    )?;
    let alone = super::one_line_body::uncredited_alone(
        &finding,
        site,
        (old_line_text, line_text),
        owners,
        all_tests,
        no_behavior,
        owner_source,
    );
    Some(alone.unwrap_or(finding))
}

/// Where a change is classified: its file, the line its evidence names, and
/// the owner that holds it. A deleted line (#7587) names its own projected
/// line while its owner is resolved from a live neighbour.
#[derive(Clone)]
pub(super) struct ChangeSite<'a> {
    pub(super) file: &'a Path,
    pub(super) line: usize,
    pub(super) owner: &'a PythonOwner,
    /// A deleted line's old-side view (#11889), `None` for a live line.
    pub(super) old_guard: Option<OldGuardView<'a>>,
    /// A deleted line's old and new files, for the membership rule (#15632);
    /// `None` for a live line.
    pub(super) deleted_membership: Option<DeletedMembershipView<'a>>,
}

/// The two files around a removed-only line: the old file and its 1-based
/// line, and the candidate file (the site line is the new-side coordinate).
#[derive(Clone, Copy)]
pub(super) struct DeletedMembershipView<'a> {
    pub(super) old_source: &'a str,
    pub(super) old_line: usize,
    pub(super) new_source: &'a str,
}

/// Where a deleted line sat in the old file: the old text, the owner re-spanned
/// to old-side coordinates and the old line number. The guarded-arm reader
/// walks the guards around that line exactly as it does for a live one, so a
/// deleted line that no observed input could enter is not credited.
#[derive(Clone)]
pub(super) struct OldGuardView<'a> {
    pub(super) owner: PythonOwner,
    pub(super) source: &'a str,
    pub(super) line: usize,
    /// The owner's parameter names, the only identifiers an old-side guard may
    /// name (constants resolve on the new side).
    pub(super) parameters: Vec<String>,
}

/// Classify a change at a resolved owner.
///
/// A non-substituting related test is credited independently of mock-patched
/// siblings (#13633) and of property-based siblings (#17646): the finding is
/// first read with the siblings set aside, and kept only when that reading is
/// `exposed`. Any weaker reading falls back to the full read, where the
/// siblings still keep their `mocked_module` or `property_based_test` limit.
#[allow(
    clippy::too_many_arguments,
    reason = "resolved owner inputs plus explicit run-local origin context"
)]
pub(super) fn classify_change_for_owner_with_value_origins<'a>(
    site: ChangeSite<'_>,
    line_text: &str,
    old_line_text: Option<&str>,
    owners: &[PythonOwner],
    all_tests: &'a [PythonTest],
    no_behavior: PythonNoBehaviorContext<'_>,
    owner_source: Option<&str>,
    mut value_origins: Option<&mut crate::value_origins::ValueOrigins>,
    mut related: Option<&mut RelatedCandidateMemo<'a>>,
) -> Option<Finding> {
    // Beside an added or moved loop, or in a new function with one, a strong oracle still observes the line,
    // but the changed iteration leaves a gap undecided (#21212).
    if matches!(
        no_behavior.loop_edit,
        super::range_activation::LoopEdit::AddedOrMoved
            | super::range_activation::LoopEdit::NewOwner
    ) {
        let mut recorded = crate::value_origins::ValueOrigins::default();
        let ordinary = classify_change_for_owner_with_value_origins(
            site.clone(),
            line_text,
            old_line_text,
            owners,
            all_tests,
            PythonNoBehaviorContext {
                loop_edit: super::range_activation::LoopEdit::None,
                ..no_behavior
            },
            owner_source,
            Some(&mut recorded),
            related.as_deref_mut(),
        )?;
        if ordinary.class == ExposureClass::Exposed {
            if let Some(real) = value_origins {
                real.extend(recorded);
            }
            return Some(ordinary);
        }
    }
    let mut scratch = value_origins
        .as_deref()
        .map(|_| crate::value_origins::ValueOrigins::default());
    let ordinary = classify_with_mock_siblings(
        site.clone(),
        line_text,
        old_line_text,
        owners,
        all_tests,
        no_behavior,
        owner_source,
        scratch.as_mut(),
        related.as_deref_mut(),
        &[],
    )?;
    // A definition under an undecided `if` or in a `try` may not exist where
    // the tests run, so only a test that fails without it can credit an edit
    // of it (#20409).
    if ordinary.class == ExposureClass::Exposed
        && let Some(needing) = super::conditional_defs::tests_that_need(site.owner, all_tests)
    {
        let credited = classify_with_mock_siblings(
            site.clone(),
            line_text,
            old_line_text,
            owners,
            &needing,
            no_behavior,
            owner_source,
            None,
            None,
            &[],
        )
        .is_some_and(|finding| finding.class == ExposureClass::Exposed);
        if !credited {
            let owner = super::conditional_defs::that_may_be_missing(site.owner);
            return classify_with_mock_siblings(
                ChangeSite {
                    owner: &owner,
                    ..site
                },
                line_text,
                old_line_text,
                owners,
                all_tests,
                no_behavior,
                owner_source,
                value_origins,
                None,
                &[],
            );
        }
    }
    // An existing negative can identify exactly which boundary is missing.
    // Only a promotion needs a second reading without the provably failing tests.
    let failed: Vec<_> = if ordinary.class == ExposureClass::Exposed
        && matches!(
            site.owner.owner_kind,
            Some(OwnerKind::Function | OwnerKind::Method | OwnerKind::ClassMethod)
        ) {
        let candidates = match related.as_deref_mut() {
            Some(memo) => memo.candidates(site.owner, all_tests),
            None => related_test_candidates(site.owner, all_tests),
        };
        candidates
            .into_iter()
            .filter(|c| {
                matches!(
                    c.relation,
                    PythonRelationKind::SyntacticCall
                        | PythonRelationKind::ImportAliasCall
                        | PythonRelationKind::LocalBinding
                        | PythonRelationKind::InlineFactoryReturn
                ) && super::call_failure::before_entry(site.owner, owner_source, c.test)
            })
            .map(|c| c.test)
            .collect()
    } else {
        Vec::new()
    };
    if failed.is_empty() {
        if let (Some(real), Some(recorded)) = (value_origins.as_deref_mut(), scratch) {
            real.extend(recorded);
        }
        return Some(ordinary);
    }
    classify_with_mock_siblings(
        site,
        line_text,
        old_line_text,
        owners,
        all_tests,
        no_behavior,
        owner_source,
        value_origins,
        related,
        &failed,
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "same resolved site and receipts for both mock-sibling readings"
)]
fn classify_with_mock_siblings<'a>(
    site: ChangeSite<'_>,
    line_text: &str,
    old_line_text: Option<&str>,
    owners: &[PythonOwner],
    all_tests: &'a [PythonTest],
    no_behavior: PythonNoBehaviorContext<'_>,
    owner_source: Option<&str>,
    mut value_origins: Option<&mut crate::value_origins::ValueOrigins>,
    mut related: Option<&mut RelatedCandidateMemo<'a>>,
    failed: &[&PythonTest],
) -> Option<Finding> {
    let mut dropped = false;
    // The sibling-dropped pass is speculative: it records into a fresh scratch
    // that is merged into the real receipts only when its result is returned.
    let mut scratch = value_origins
        .as_deref()
        .map(|_| crate::value_origins::ValueOrigins::default());
    let independent = classify_change_for_owner_inner(
        site.clone(),
        line_text,
        old_line_text,
        owners,
        all_tests,
        no_behavior,
        owner_source,
        scratch.as_mut(),
        related.as_deref_mut(),
        Some(&mut dropped),
        failed,
    );
    let keep_independent = !dropped
        || independent
            .as_ref()
            .is_some_and(|finding| finding.class == ExposureClass::Exposed);
    if keep_independent {
        if let (Some(real), Some(recorded)) = (value_origins.as_deref_mut(), scratch) {
            real.extend(recorded);
        }
        return independent;
    }
    classify_change_for_owner_inner(
        site,
        line_text,
        old_line_text,
        owners,
        all_tests,
        no_behavior,
        owner_source,
        value_origins,
        related,
        None,
        failed,
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "resolved owner inputs plus explicit run-local origin context"
)]
fn classify_change_for_owner_inner<'a>(
    site: ChangeSite<'_>,
    line_text: &str,
    old_line_text: Option<&str>,
    owners: &[PythonOwner],
    all_tests: &'a [PythonTest],
    no_behavior: PythonNoBehaviorContext<'_>,
    owner_source: Option<&str>,
    value_origins: Option<&mut crate::value_origins::ValueOrigins>,
    mut related: Option<&mut RelatedCandidateMemo<'a>>,
    set_aside_mock_siblings: Option<&mut bool>,
    failed: &[&PythonTest],
) -> Option<Finding> {
    let ChangeSite {
        file,
        line,
        owner,
        old_guard,
        deleted_membership,
    } = site;
    // An owner that calls itself, or that a function of its file calls back,
    // runs the changed line with arguments no test spells. The rules that read test calls as every
    // input see that on the owner's facts (#19548).
    let run_again = match related.as_deref_mut() {
        Some(memo) => memo.marked_if_run_again(owner, owners, owner_source),
        None => super::owner_reentry::marked_if_run_again(owner, owners, owner_source),
    };
    let site_owner = owner;
    let owner = run_again.as_ref().unwrap_or(owner);
    // Bare-variable annotation-only suppression at MODULE SCOPE only (#1289):
    // Python does not enforce type annotations at runtime at module scope, so a
    // module-scope annotated-variable change that touches ONLY the annotation
    // (identical target name and value) has no behavior delta — emit no probe.
    // Class-body annotation changes are deliberately NOT suppressed: `@dataclass`,
    // Pydantic `BaseModel`, and `attrs` make annotations runtime-meaningful
    // (they drive validation/coercion), and base-class tracking does not exist
    // yet, so the safe stance is to fail closed for every class body. Also fails
    // closed when anything beyond the annotation differs (value, target) or the
    // line is not a parseable annotated assignment.
    // A literal `color: blue #tag,` has no Python annotation or comment.
    if owner.is_module_owner()
        && !no_behavior.new_data_comma
        && !no_behavior.old_data_comma
        && let Some(old) = old_line_text
        && same_indentation(old, line_text)
        && is_annotation_only_var_change(old, line_text)
    {
        return None;
    }
    // The same edit on a local of a function (#23256): Python never evaluates
    // or stores the annotation of a name in a function body. The parsed file
    // must show the line as an annotated plain name directly in a `def`, not
    // in a class written inside one, and outside any bracket or string.
    if !owner.is_module_owner()
        && !no_behavior.new_data_comma
        && !no_behavior.old_data_comma
        && !no_behavior.new_line_in_multiline_string
        && !no_behavior.brackets.new_in
        && !no_behavior.brackets.old_in
        && let Some(old) = old_line_text
        && same_indentation(old, line_text)
        && is_annotation_only_local_change(old, line_text)
        && owner_source.is_some_and(|source| {
            super::no_behavior::is_function_local_annotation_line(source, line)
        })
    {
        return None;
    }
    let statement_text = bare_string_statement_text(line_text, no_behavior.brackets, owner_source);
    let annotation_read = !no_behavior.annotation_readers.is_empty();
    let (family, delta) = if annotation_read {
        (
            ProbeFamily::StaticUnknown,
            crate::domain::DeltaKind::Unknown,
        )
    } else {
        classify_probe_shape_with_old(
            statement_text.as_deref().unwrap_or(line_text),
            old_line_text,
        )
    };
    // Analysis keeps `family`; only the finding's own presentation reads a
    // plain local value edit as a value (#13587).
    // The changed line's probe family (and, for a field change, its changed
    // field) selects which assertion of each related test this finding judges
    // (#5572). Every consumer below — the public rows, sink alignment, the
    // error-path / boundary / changed-default gates and the `test_oracle`
    // evidence — reads that one selection.
    let focus = PythonAssertionFocus::for_change(family.clone(), line_text, old_line_text)
        .with_owner_source(owner_source, line, old_line_text);
    // A call can check the return value without ever reading the signature.
    let mut related_candidates = if annotation_read {
        no_behavior
            .annotation_readers
            .iter()
            .filter_map(|&index| all_tests.get(index))
            .map(|test| PythonRelatedCandidate {
                test,
                relation: PythonRelationKind::AnnotationRead,
                forwarder: None,
            })
            .collect()
    } else {
        match related.as_deref_mut() {
            Some(memo) => memo.candidates(owner, all_tests),
            None => related_test_candidates(owner, all_tests),
        }
    };
    if owner.is_module_owner() {
        for &index in no_behavior.entry_test_indices {
            if let Some(test) = all_tests.get(index)
                && !related_candidates
                    .iter()
                    .any(|candidate| std::ptr::eq(candidate.test, test))
            {
                related_candidates.push(PythonRelatedCandidate {
                    test,
                    relation: PythonRelationKind::RunModuleAsMain,
                    // The test runs the module as `__main__`; it calls no
                    // forwarder of the owner.
                    forwarder: None,
                });
            }
        }
    }
    // A test in a file no runner collects is no evidence beside a collected
    // one, and neither is its limit (#20646). Its row returns below when no
    // collected test reaches the owner.
    let (uncollected, collected): (Vec<_>, Vec<_>) = related_candidates
        .into_iter()
        .partition(|candidate| named_for_no_runner(candidate.test));
    let mut related_candidates = collected;
    // Only when no test relates to the owner itself: a test that calls a
    // same-module caller of the owner earns a weak `helper_owner_call` row
    // (#4568), never an oracle. A related candidate whose relation is already
    // `helper_owner_call` reaches the owner only through a same-file value
    // helper (#15350); it is reach-only too, so it does not hide the callers'
    // rows, and a test both reach keeps one row.
    let reached_directly = related_candidates
        .iter()
        .any(|candidate| candidate.relation != PythonRelationKind::HelperOwnerCall);
    let mut helper_callers = if reached_directly {
        Vec::new()
    } else if let Some(memo) = related.as_deref_mut() {
        memo.helper_candidates(owner, owners, all_tests)
    } else {
        helper_owner_call_candidates(owner, owners, all_tests)
    };
    helper_callers.retain(|helper| {
        !related_candidates
            .iter()
            .any(|candidate| std::ptr::eq(candidate.test, helper.candidate.test))
    });
    if helper_callers
        .iter()
        .any(|helper| !named_for_no_runner(helper.candidate.test))
    {
        helper_callers.retain(|helper| !named_for_no_runner(helper.candidate.test));
    } else if related_candidates.is_empty() && !uncollected.is_empty() {
        if uncollected
            .iter()
            .any(|candidate| candidate.relation != PythonRelationKind::HelperOwnerCall)
        {
            helper_callers.clear();
        }
        helper_callers.retain(|helper| {
            !uncollected
                .iter()
                .any(|candidate| std::ptr::eq(candidate.test, helper.candidate.test))
        });
        related_candidates = uncollected;
    }
    // #18345: reach-only rows list first the tests that name an attribute the
    // changed line reads through `self.` (`max_table_width` for a change to
    // `table_width > self._max_table_width`), so the rows a reader sees first
    // are the tests that configure the changed state. Ordering only: no row
    // gains or loses a relation or an oracle.
    let changed_attributes = self_attribute_names(line_text);
    let names_changed_attribute = |test: &PythonTest| {
        changed_attributes
            .iter()
            .any(|name| text_names_identifier(&test.body_text, name))
    };
    if !changed_attributes.is_empty() {
        helper_callers.sort_by_key(|helper| !names_changed_attribute(helper.candidate.test));
    }
    // The keyword preference below keeps this order among helper rows
    // (#18375 review), so it reads which rows are helper rows.
    let helper_row_tests: Vec<&PythonTest> = if changed_attributes.is_empty() {
        Vec::new()
    } else {
        helper_callers
            .iter()
            .map(|helper| helper.candidate.test)
            .collect()
    };
    // #12955: with no related test at all, whether too many cross-module
    // callers went unfollowed decides between `no_static_path` and unknown.
    let cross_module_over_cap = related_candidates.is_empty()
        && helper_callers.is_empty()
        && match related.as_deref_mut() {
            Some(memo) => memo.cross_module_over_cap(owner, owners),
            None => cross_module_callers_exceed_cap(owner, owners),
        };
    // #18927: likewise, whether the caller walk stopped at its bound with a
    // caller left unfollowed.
    let caller_chain_cut = related_candidates.is_empty()
        && helper_callers.is_empty()
        && match related.as_deref_mut() {
            Some(memo) => memo.caller_chain_cut(owner, owners),
            None => helper_caller_chain_cut(owner, owners),
        };
    // #21456: likewise, whether code that ripr does not follow leads from a test
    // to the owner. A witness the bounded routes name keeps its own limitation.
    let caller_reach = (related_candidates.is_empty() && helper_callers.is_empty())
        .then(|| {
            related
                .as_deref_mut()
                .and_then(|memo| memo.caller_reach(owner))
        })
        .flatten()
        .filter(|_| !has_named_reach_witness(owner, owners, all_tests));
    related_candidates.extend(helper_callers.iter().map(|helper| helper.candidate));
    // A warning or log message is no part of a result, and none of these tests
    // looks at one. A number such as `stacklevel=2` has its own rule (#9226).
    let only_a_message = !old_line_text.is_some_and(|old| integer_literal_swap(old, line_text))
        && owner_source.is_some_and(|source| only_emits_a_message(source, line, old_line_text))
        && !related_candidates.iter().any(watches_messages);
    let focus = focus.for_message_call(only_a_message);
    // #16975: an edit inside a module-level data table is reached through the
    // same-file functions that read the table, as reach only.
    if let Some(source) = owner_source.filter(|_| owner.is_module_owner()) {
        let mut local_tables = super::table_readers::TableReaderMemo::default();
        let tables = match related.as_deref_mut() {
            Some(memo) => memo.table_readers(),
            None => &mut local_tables,
        };
        let readers =
            super::table_readers::table_readers(tables, owner, line, source, owners, all_tests);
        if !readers.is_empty() {
            let reached =
                super::table_readers::table_reader_candidates(
                    &readers,
                    &mut |reader| match related.as_deref_mut() {
                        Some(memo) => (
                            memo.candidates(reader, all_tests),
                            memo.helper_candidates(reader, owners, all_tests),
                        ),
                        None => (
                            related_test_candidates(reader, all_tests),
                            helper_owner_call_candidates(reader, owners, all_tests),
                        ),
                    },
                );
            for candidate in reached {
                match related_candidates
                    .iter_mut()
                    .find(|existing| std::ptr::eq(existing.test, candidate.test))
                {
                    Some(existing) if existing.relation.uses_oracle() => {}
                    Some(existing) => existing.relation = candidate.relation,
                    None => related_candidates.push(candidate),
                }
            }
        }
    }
    if related_candidates
        .iter()
        .any(|candidate| !named_for_no_runner(candidate.test))
    {
        related_candidates.retain(|candidate| !named_for_no_runner(candidate.test));
    }
    for candidate in &mut related_candidates {
        if failed
            .iter()
            .any(|&test| std::ptr::eq(test, candidate.test))
        {
            candidate.relation = PythonRelationKind::UnreadCallArguments;
        }
    }
    // `f(g(x)) == g(x)` pins `f` but not `g` (#9814): the exact reading is
    // per finding, so a test with such an assertion is replaced by its
    // owner-resolved copy for this finding only.
    let owner_exact: Vec<Option<PythonTest>> = related_candidates
        .iter()
        .map(|candidate| super::owner_exact::owner_exact_test(candidate.test, owner))
        .collect();
    let mut related_candidates: Vec<PythonRelatedCandidate<'_>> = related_candidates
        .into_iter()
        .zip(&owner_exact)
        .map(|(candidate, resolved)| PythonRelatedCandidate {
            test: resolved.as_ref().unwrap_or(candidate.test),
            relation: candidate.relation,
            forwarder: None,
        })
        .collect();
    // #17436: `assert str(exc.value) in ("old", "other")` pins the changed
    // message for this finding only, so every gate below reads it as strong.
    let membership_pins = message_pin::membership::membership_pins(
        line_text,
        old_line_text,
        owner,
        owner_source,
        line,
        &related_candidates,
        &focus,
    );
    let pinned: Vec<Option<PythonTest>> = related_candidates
        .iter()
        .map(|candidate| message_pin::membership::pinned_test(candidate.test, &membership_pins))
        .collect();
    for (candidate, pinned) in related_candidates.iter_mut().zip(&pinned) {
        if let Some(pinned) = pinned {
            candidate.test = pinned;
        }
    }
    if let Some(dropped) = set_aside_mock_siblings {
        *dropped = super::callee_patch::drop_limited_siblings(
            &mut related_candidates,
            owner,
            owner_source.unwrap_or(""),
            no_behavior.old_source,
            old_line_text,
            line_text,
            &focus,
        );
    }
    // A module-level constant edit has no callable owner. A test whose
    // assertion provably holds under the old value and fails under the new one
    // (`module_value.rs`, #9423) is related through that value, and its
    // assertion is the credited oracle.
    let mut imported_call = false;
    let mut module_constant = ModuleConstantEvidence::default();
    let mut module_value = if owner.is_module_owner() && no_behavior.sole_line_replacement {
        module_constant = owner_source
            .map(|source| {
                module_constant_evidence(
                    &ModuleEdit {
                        file,
                        line,
                        line_text,
                        old_line_text,
                        new_source: source,
                    },
                    owner,
                    owners,
                    all_tests,
                    no_behavior.module_import_unshadowed,
                )
            })
            .unwrap_or_default();
        std::mem::take(&mut module_constant.credits)
    } else if no_behavior.sole_line_replacement {
        // A default edit inside a plain `@dataclass` class body, or an
        // operator swap around an imported call (#9619).
        owner_source
            .map(|source| {
                let edit = ModuleEdit {
                    file,
                    line,
                    line_text,
                    old_line_text,
                    new_source: source,
                };
                let default = dataclass_default_credits(
                    &edit,
                    owner,
                    owners
                        .iter()
                        .find(|candidate| candidate.is_module_owner() && candidate.file == file),
                    all_tests,
                );
                if default.is_empty() {
                    let imported = imported_call_credits(&edit, owner, owners, all_tests);
                    if let Some(raised) = no_behavior.raised_literal {
                        // A status or detail a request test pins (#20407).
                        imported_call = true;
                        raised_literal_credits(raised, owner, &related_candidates)
                            .into_iter()
                            .map(|read| {
                                if read.pins_new {
                                    module_constant.current_pins.push(read.credit.assertion);
                                }
                                read.credit
                            })
                            .collect()
                    } else if imported.is_empty() {
                        // A one-`return` owner read through a chain of
                        // one-`return` callers a test pins (#9226).
                        call_chain_credits(
                            &edit,
                            owner,
                            owners,
                            all_tests,
                            no_behavior.module_import_unshadowed,
                        )
                    } else {
                        imported_call = true;
                        imported
                    }
                } else {
                    default
                }
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut distinct_text = false;
    if module_value.is_empty()
        && let Some(used) = no_behavior.distinct_text
        // The text says where the value came from. A related test of the same
        // file, or an import of the package, says that these tests run this
        // project at all.
        && (used.imports_package
            || related_candidates
                .iter()
                .any(|candidate| candidate.test.file == used.test_file))
        && let Some((test, assertion)) = all_tests
            .iter()
            .find_map(|test| Some((test, used.assertion(test)?)))
    {
        distinct_text = true;
        module_value.push(ModuleValueCredit {
            test,
            assertion,
            constant: owner.name.clone(),
            old: used.old.clone(),
            new: used.new.clone(),
            reader: None,
        });
    }
    let bool_credit = if no_behavior.sole_line_replacement {
        owner_source.and_then(|source| {
            let module_owner = owners
                .iter()
                .find(|candidate| candidate.is_module_owner() && candidate.file == owner.file)?;
            dunder_truthiness::credit(
                &ModuleEdit {
                    file,
                    line,
                    line_text,
                    old_line_text,
                    new_source: source,
                },
                owner,
                module_owner,
                all_tests,
            )
        })
    } else {
        None
    };
    if let Some(credit) = &bool_credit {
        match related_candidates
            .iter_mut()
            .find(|candidate| std::ptr::eq(candidate.test, credit.test))
        {
            Some(candidate) => candidate.relation = PythonRelationKind::ProtocolEntryCall,
            None => related_candidates.push(PythonRelatedCandidate {
                test: credit.test,
                relation: PythonRelationKind::ProtocolEntryCall,
                forwarder: None,
            }),
        }
    }
    for credit in &module_value {
        match related_candidates
            .iter_mut()
            .find(|candidate| std::ptr::eq(candidate.test, credit.test))
        {
            // A request keeps its relation: that is how the test gets there.
            Some(candidate) if candidate.relation == PythonRelationKind::ApiClientRouteCall => {}
            Some(candidate) => candidate.relation = PythonRelationKind::ModuleValueCall,
            None => related_candidates.push(PythonRelatedCandidate {
                test: credit.test,
                relation: PythonRelationKind::ModuleValueCall,
                forwarder: None,
            }),
        }
    }
    for reading in &module_constant.weak_reads {
        match related_candidates
            .iter_mut()
            .find(|candidate| std::ptr::eq(candidate.test, reading.test))
        {
            Some(candidate) => candidate.relation = PythonRelationKind::ModuleValueRead,
            None => related_candidates.push(PythonRelatedCandidate {
                test: reading.test,
                relation: PythonRelationKind::ModuleValueRead,
                forwarder: None,
            }),
        }
    }
    if !module_value.is_empty() || !module_constant.weak_reads.is_empty() || bool_credit.is_some() {
        sort_related_candidates(&mut related_candidates);
    }
    // #15292: inside a relation-and-strength tie, a test that passes the
    // changed parameter by keyword leads the rows and the repair placement.
    prefer_candidates_passing_changed_parameters(
        &mut related_candidates,
        owner,
        line_text,
        old_line_text,
        &|test: &PythonTest| {
            helper_row_tests
                .iter()
                .any(|helper| std::ptr::eq(*helper, test))
                .then(|| names_changed_attribute(test))
        },
    );
    // Match the first runnable relation by oracle and verify command, as the
    // repair-placement producer does before its own filters. The method-owner
    // receiver filter (`repair_placement_from`, #11058) is not applied here:
    // this read only picks the module-constant sink a weak read names, and a
    // test it picks may still get no repair target. Strong credit elsewhere
    // already closes the finding.
    let module_read = module_value
        .is_empty()
        .then(|| {
            related_candidates
                .iter()
                .filter(|candidate| candidate.relation.uses_oracle())
                .find(|candidate| verify_command_for_test(candidate.test).is_some())
                .filter(|candidate| candidate.test.collected_from.is_none())
                .and_then(|candidate| {
                    module_constant
                        .weak_reads
                        .iter()
                        .find(|reading| std::ptr::eq(candidate.test, reading.test))
                })
        })
        .flatten();
    let module_string_sink = module_read.map(|reading| &reading.sink).or_else(|| {
        module_value
            .first()
            .and_then(|credit| module_constant.string_pin(credit.assertion))
            .map(|pin| &pin.sink)
    });
    let membership_sites = related
        .as_deref_mut()
        .map(|memo| memo.membership_sites(file))
        .unwrap_or_default();
    let mut memo = related;
    let mut related = related_tests_for_candidates(&related_candidates, Some(&focus));
    // A class-only exception assertion is exact only for this raised-type
    // replacement, with its own context call reaching the edited statement.
    let exception_variants = if no_behavior.sole_line_replacement
        && no_behavior.module_import_unshadowed
        && no_behavior.pytest_import_unshadowed
    {
        owner_source
            .zip(
                owners
                    .iter()
                    .find(|candidate| candidate.is_module_owner() && candidate.file == owner.file),
            )
            .map(|(source, module_owner)| {
                exception_variant_credits(
                    &ModuleEdit {
                        file,
                        line,
                        line_text,
                        old_line_text,
                        new_source: source,
                    },
                    owner,
                    module_owner,
                    &related_candidates,
                    no_behavior.imported_raise_class_sole_site,
                )
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    for credit in &exception_variants {
        if let Some(row) = related.iter_mut().find(|row| {
            row.file == credit.test.file
                && row.line == credit.test.line
                && row.name == credit.test.name
        }) {
            row.oracle = Some(credit.assertion.text.clone());
            row.oracle_kind = OracleKind::ExactErrorVariant;
            row.oracle_strength = OracleStrength::Strong;
        }
    }
    for credit in module_value
        .iter()
        .filter(|credit| distinct_text || module_constant.string_pin(credit.assertion).is_some())
    {
        if let Some(row) = related.iter_mut().find(|row| {
            row.file == credit.test.file
                && row.line == credit.test.line
                && row.name == credit.test.name
        }) {
            row.oracle = Some(credit.assertion.text.clone());
            row.oracle_kind = credit.assertion.oracle_kind.clone();
            row.oracle_strength = OracleStrength::Strong;
        }
    }
    if let Some(credit) = &bool_credit
        && let Some(row) = related.iter_mut().find(|row| {
            row.file == credit.test.file
                && row.line == credit.test.line
                && row.name == credit.test.name
        })
    {
        row.oracle = Some(credit.assertion.text.clone());
        row.oracle_kind = OracleKind::ExactValue;
        row.oracle_strength = OracleStrength::Strong;
    }
    // A write under an `if` guard counts as run only when every strong related
    // call provably enters the guard (#9833); otherwise it reads no effect.
    let guard_entered = owner_source.is_some_and(|source| {
        guard_activation::python_guard_entered_by_every_call(
            owner,
            source,
            line,
            &related_candidates,
            &focus,
        )
    });
    // #18851: an edit to a local that only feeds some keys of the returned
    // dict display is judged as an edit to those keys of the display.
    let literal_pair = owner_source.and_then(|source| {
        enclosing_literal_pair(source, line, line_text, old_line_text).or_else(|| {
            super::returned_dict_local::substituted_return_pair(
                source,
                owner,
                line,
                line_text,
                old_line_text,
            )
        })
    });
    // #20316: a condition that only chooses between same-length returned
    // list literals leaves their length and shared elements as they were.
    let chosen_lists = owner_source.and_then(|source| {
        super::chosen_return_lists::chosen_lists(source, owner, line_text, old_line_text)
    });
    let module_globals = owner_source
        .map(|source| owner_global_names(source, owner))
        .unwrap_or_default();
    // Only the owner-result branch reads this, for a method owner's changed
    // predicate; skip the parse for every other line.
    let feeds_return = matches!(
        owner.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    ) && matches!(
        super::probe_shape::classify_probe_shape(line_text).0,
        ProbeFamily::Predicate
    ) && owner_source.is_some_and(|source| {
        super::owner_method_result::changed_line_feeds_return(source, owner, line)
    });
    // #20314: a changed constructor argument that the returned class leaves
    // out of `==` is invisible to a whole-object comparison.
    let equality_blind = owner_source.is_some_and(|source| {
        super::sink_alignment::equality_blind::only_uncompared_arguments_changed(
            source,
            owner,
            line_text,
            old_line_text,
        )
    });
    let result_unread_effect = owner_source.is_some_and(|source| {
        let unread_by = |strict: bool| {
            super::print_readers::no_test_reads_output(
                source,
                owner,
                &related_candidates,
                all_tests,
                strict,
            )
        };
        if effect_alignment::result_cannot_read_effect(
            owner,
            source,
            line,
            line_text,
            old_line_text,
        ) {
            return !effect_alignment::writes_to_stream(line_text) || unread_by(false);
        }
        old_line_text.is_some_and(|old| {
            effect_alignment::prints_to_one_stream(line_text.trim(), old.trim())
                && super::stream_write::result_cannot_read_print(
                    source, owner, line, line_text, old,
                )
        }) && unread_by(true)
    });
    let fields_apart =
        owner_source.and_then(|source| FieldsApart::of(source, owner, line, old_line_text));
    let changed_local_unread = owner_source.is_some_and(|source| {
        super::dead_local_store::changed_local_rebound_unread(
            source,
            owner,
            line,
            line_text,
            old_line_text,
        )
    });
    let unread_store = owner_source.and_then(|source| {
        super::result_unread_store::UnreadStore::of(source, owner, line, line_text, old_line_text)
            .filter(|store| store.unseen_by(&related_candidates, all_tests, owner, source))
    });
    let line_facts = ChangedLineFacts {
        equality_blind,
        guard_entered,
        order_only: owner_source.and_then(|source| {
            super::coarse_projection::OrderOnly::of(source, old_line_text, line_text).filter(
                |edit| {
                    edit.is_unseen_by(&related_candidates, owner)
                        && super::constant_arithmetic::owner_calls_all_read(
                            owner,
                            owner_source,
                            &related_candidates,
                            (owners, all_tests),
                        )
                },
            )
        }),
        result_unread_effect,
        changed_local_unread,
        chosen_lists,
    };
    let result_selectors = super::method_result_local::changed_result_selectors(
        owner_source,
        owner,
        line,
        line_text,
        old_line_text,
    );
    // A changed store of one member of the returned object, which an assertion
    // on another member cannot observe (#17865 part B).
    let other_member = owner_source.and_then(|source| {
        super::result_other_member::MemberStore::of(source, owner, line, line_text, old_line_text)
    });
    // A changed `self.<field>` store whose field no `return`/`yield` that can
    // follow it reads cannot reach the returned value, so a bound-receiver
    // assertion on the result observes nothing of it (#19409).
    let field_store_carry = owner_source.map_or_else(Default::default, |source| {
        super::bound_receiver_guard::field_store_carry(source, owner, line, line_text)
    });
    let unreturned_field_store = matches!(
        field_store_carry,
        super::bound_receiver_guard::FieldStoreCarry::Unreturned
    );
    // Only a returned `self` carries the stored fields: a bound-receiver
    // assertion must read one of them (#19495 item 2).
    let self_returned_fields: &[String] = match &field_store_carry {
        super::bound_receiver_guard::FieldStoreCarry::SelfOnly(fields) => fields,
        _ => &[],
    };
    // A changed constructor argument of a returned object is seen only by a
    // read that can reach the attribute it is stored in (#20390).
    let unread_members = owner_source.map_or_else(Vec::new, |source| {
        super::built_object_member::members_without_changed_argument(
            owner,
            source,
            line,
            (old_line_text, line_text),
            (owners, all_tests),
        )
    });
    // The alignment index depends only on the owner and the run's tests, so a
    // run's memo builds it once per owner (#10914).
    let built_prep;
    let alignment_prep = match memo.as_deref_mut() {
        Some(memo) => memo.alignment_prep(owner, all_tests),
        None => {
            built_prep = AlignmentPrep::new(owner, all_tests);
            &built_prep
        }
    };
    let none_pins = if no_behavior.sole_line_replacement {
        old_line_text.zip(owner_source).and_then(|(old, source)| {
            super::direct_none::witnesses(owner, line, old, source, &related_candidates)
        })
    } else {
        None
    };
    let (alignment, row_alignments, other_member_asserted) = sink_alignment_and_rows(
        owner,
        &related,
        alignment_prep,
        line_facts,
        AlignmentSite {
            literal_pair: literal_pair.as_ref(),
            result_selectors: result_selectors.as_deref(),
            other_member: other_member.as_ref(),
            none_pins: none_pins.as_ref(),
            module_globals: &module_globals,
            feeds_return,
            unreturned_field_store,
            self_returned_fields,
            owner_source,
            fields_apart: fields_apart.as_ref(),
            unread_store: unread_store.is_some(),
            unread_members: &unread_members,
        },
        SinkAlignmentChange {
            line_text,
            old_line_text,
            membership_pins: &membership_pins,
        },
    );
    // The credit retains the original assertion and its parsed context;
    // another strong assertion in the same test cannot donate or erase it.
    let alignment = match exception_variants.first() {
        Some(credit) => SinkAlignment {
            changed_sink: alignment.changed_sink,
            observed_sink: Some(credit.assertion.gate_text.clone()),
            oracle_alignment: "direct".to_string(),
            alignment_reason: "strong_oracle_observes_changed_exception_variant".to_string(),
            superseded_alignment_reason: None,
            credited: Some(CreditedAssertion {
                test_name: credit.test.name.clone(),
                test_file: credit.test.file.clone(),
                text: credit.assertion.text.clone(),
                kind: OracleKind::ExactErrorVariant,
            }),
        },
        None => alignment,
    };
    let alignment = match module_value.first() {
        Some(credit) => SinkAlignment {
            changed_sink: alignment.changed_sink,
            observed_sink: Some(credit.assertion.text.clone()),
            oracle_alignment: "direct".to_string(),
            alignment_reason: "strong_oracle_observes_module_value".to_string(),
            superseded_alignment_reason: None,
            credited: Some(CreditedAssertion {
                test_name: credit.test.name.clone(),
                test_file: credit.test.file.clone(),
                text: credit.assertion.text.clone(),
                kind: if distinct_text || module_constant.string_pin(credit.assertion).is_some() {
                    credit.assertion.oracle_kind.clone()
                } else {
                    OracleKind::ExactValue
                },
            }),
        },
        None => match &bool_credit {
            Some(credit) => SinkAlignment {
                changed_sink: alignment.changed_sink,
                observed_sink: Some(credit.assertion.text.clone()),
                oracle_alignment: "direct".to_string(),
                alignment_reason: crate::domain::LIVE_PYTHON_TRUTHINESS_ALIGNMENT.to_string(),
                superseded_alignment_reason: None,
                credited: Some(CreditedAssertion {
                    test_name: credit.test.name.clone(),
                    test_file: credit.test.file.clone(),
                    text: credit.assertion.text.clone(),
                    kind: OracleKind::ExactValue,
                }),
            },
            None => alignment,
        },
    };
    // A removed `isinstance` operand guard on `__eq__`, observed by a test that
    // compares an instance with a foreign literal (#9619).
    let type_guard = (module_value.is_empty() && !alignment.observes())
        .then(|| {
            removed_type_guard_credit(
                owner,
                old_line_text,
                line_text,
                owner_source.unwrap_or(""),
                &related_candidates,
            )
        })
        .flatten();
    let alignment = match &type_guard {
        Some(credit) => SinkAlignment {
            changed_sink: alignment.changed_sink,
            observed_sink: Some(credit.assertion.text.clone()),
            oracle_alignment: "direct".to_string(),
            alignment_reason: "strong_oracle_observes_removed_type_guard".to_string(),
            superseded_alignment_reason: None,
            credited: Some(CreditedAssertion {
                test_name: credit.test.name.clone(),
                test_file: credit.test.file.clone(),
                text: credit.assertion.text.clone(),
                kind: OracleKind::RelationalCheck,
            }),
        },
        None => alignment,
    };
    // The bound result of a self-returning owner method, asserted exactly on
    // the changed field: the shape the unread-owner-result-field repair asks
    // for, credited so that repair can close. It also names a credit the
    // bound-receiver branch already gave through a result local (#17650):
    // this reader is the narrower owner of that shape.
    let owner_result_read = (module_value.is_empty()
        && (!alignment.observes()
            || alignment.alignment_reason
                == "strong_oracle_observes_owner_method_on_bound_receiver"))
        .then(|| {
            owner_source.and_then(|source| {
                owner_result_field_read(owner, source, line, &family, &related, &related_candidates)
            })
        })
        .flatten();
    let alignment = match owner_result_read {
        Some(read) => SinkAlignment {
            changed_sink: alignment.changed_sink,
            observed_sink: Some(read.assertion_text.clone()),
            oracle_alignment: "direct".to_string(),
            alignment_reason: "strong_oracle_observes_owner_result_field".to_string(),
            superseded_alignment_reason: None,
            credited: Some(CreditedAssertion {
                test_name: read.test_name,
                test_file: read.test_file,
                text: read.assertion_text,
                kind: OracleKind::ExactValue,
            }),
        },
        None => alignment,
    };
    // A strong exact read of a plain builtin `@property` owner (#15490): the
    // same credit that lifts its `decorator_indirection` limit.
    let property_read = (module_value.is_empty() && !alignment.observes())
        .then(|| {
            owner_source.and_then(|source| {
                super::property_read::property_read_credit(
                    owner,
                    source,
                    line_text,
                    &focus,
                    &related_candidates,
                )
            })
        })
        .flatten();
    let alignment = match property_read {
        Some(credit) => SinkAlignment {
            changed_sink: alignment.changed_sink,
            observed_sink: Some(credit.assertion.text.clone()),
            oracle_alignment: "direct".to_string(),
            alignment_reason: "strong_oracle_observes_property_read".to_string(),
            superseded_alignment_reason: None,
            credited: Some(CreditedAssertion {
                test_name: credit.test.name.clone(),
                test_file: credit.test.file.clone(),
                text: credit.assertion.text.clone(),
                kind: OracleKind::ExactValue,
            }),
        },
        None => alignment,
    };
    // An exception assertion whose body builds the owner's class runs a
    // constructor dunder the class calls on construction (#17856).
    let constructor_raise = (module_value.is_empty() && !alignment.observes())
        .then(|| {
            owner_source.and_then(|source| {
                super::constructor_raise::constructor_raise_credit(
                    owner,
                    source,
                    line,
                    &focus,
                    &related_candidates,
                )
            })
        })
        .flatten();
    let alignment = match constructor_raise {
        Some(credit) => SinkAlignment {
            changed_sink: alignment.changed_sink,
            observed_sink: Some(credit.assertion.text.clone()),
            oracle_alignment: "direct".to_string(),
            alignment_reason: "strong_oracle_observes_constructor_call".to_string(),
            superseded_alignment_reason: None,
            credited: Some(CreditedAssertion {
                test_name: credit.test.name.clone(),
                test_file: credit.test.file.clone(),
                text: credit.assertion.text.clone(),
                kind: OracleKind::ExactErrorVariant,
            }),
        },
        None => alignment,
    };
    // A constructor store, or the constructor default it reads, whose value
    // a strong literal comparison of the built instance's attribute pins on
    // exactly one side of the edit (#17857).
    let constructor_store = (module_value.is_empty() && !alignment.observes())
        .then(|| {
            owner_source.and_then(|source| {
                super::constructor_store::constructor_store_credit(
                    owner,
                    source,
                    line,
                    line_text,
                    old_line_text,
                    &focus,
                    &related_candidates,
                )
            })
        })
        .flatten();
    let alignment = match constructor_store {
        Some(credit) => SinkAlignment {
            changed_sink: alignment.changed_sink,
            observed_sink: Some(credit.assertion.text.clone()),
            oracle_alignment: "direct".to_string(),
            alignment_reason: "strong_oracle_observes_constructor_store".to_string(),
            superseded_alignment_reason: None,
            credited: Some(CreditedAssertion {
                test_name: credit.test.name.clone(),
                test_file: credit.test.file.clone(),
                text: credit.assertion.text.clone(),
                kind: OracleKind::ExactValue,
            }),
        },
        None => alignment,
    };
    let log_evidence = python_log_evidence(
        old_line_text,
        line_text,
        line,
        owner,
        owner_source,
        &related_candidates,
        &focus,
    );
    // Limits that apply when the leading one does not; re-read when the
    // imported-literal lift (#9226) drops the leading limit.
    let fallback_limits = || {
        cross_module_reach_limit(
            owner,
            &related_candidates,
            &helper_callers,
            cross_module_over_cap,
        )
        .or_else(|| opaque_decorated_caller_limit(owner, owners, all_tests, &related_candidates))
        .or_else(|| {
            let method_caller = caller_chain_cut
                .then(|| unfollowed_method_caller(owner, owners))
                .flatten();
            caller_chain_cut_limit(owner, &related_candidates, caller_chain_cut, method_caller)
        })
        .or_else(|| {
            caller_reach
                .as_ref()
                .filter(|_| related_candidates.is_empty())
                .map(|reach| caller_reach_limit(owner, reach))
        })
        .or_else(|| {
            module_object_rebind_limit(
                line_text,
                old_line_text,
                owner,
                &related_candidates,
                alignment.credited.as_ref().filter(|_| alignment.observes()),
            )
        })
        .or_else(|| implicit_dunder_dispatch_limit(owner, all_tests, &related_candidates))
        .or_else(|| {
            module_helper_dunder_caller_dispatch_limit(
                owner,
                owners,
                all_tests,
                &related_candidates,
            )
        })
        .or_else(|| {
            super::handed_object::handed_object_limit(owner, all_tests, &related_candidates)
        })
        .or_else(|| super::static_limits::generated_state_machine_limit(owner, &related_candidates))
        .or_else(|| {
            super::doctest_tests::examples_run_elsewhere_limit(
                owner,
                !related_candidates.is_empty(),
            )
        })
        .or_else(|| heuristic_only_relation_limit(owner, &related_candidates))
        .or_else(|| {
            unpinned_equality_dunder_limit(owner, &related_candidates, alignment.credited.is_some())
        })
        .or_else(|| {
            // #16009: a changed class-body dunder binding that no related test
            // dispatches through.
            super::class_attr_reader::python_dunder_alias_dispatch_limit(
                line_text,
                old_line_text,
                owner,
                owner_source,
                line,
                &related_candidates,
            )
        })
        .or_else(|| {
            // #20580: a module-level edit no test relates to, in a module a
            // test takes a name from, often through the package.
            related_candidates
                .is_empty()
                .then(|| {
                    super::static_limits::module_import_use_limit(
                        owner,
                        owners,
                        owner_source,
                        all_tests,
                    )
                })
                .flatten()
        })
    };
    // A literal keyword-argument line (`stacklevel=3,`) is read as the call it
    // continues (#16018), so the limits that look for that call see it.
    let limit_text = statement_text
        .as_deref()
        .filter(|_| super::no_behavior::is_literal_keyword_argument_line(line_text))
        .unwrap_or(line_text);
    // Which definition runs comes before anything about its tests (#20409).
    let static_limit = super::static_limits::conditional_definition_limit(owner)
        .or_else(|| removed_decorator_limit(no_behavior.removed_decorator, line_text, owner))
        // With no related test there is no path to either definition, which is
        // what the finding already says.
        .or_else(|| {
            super::static_limits::other_branch_method_limit(owner)
                .filter(|_| !related_candidates.is_empty())
        })
        .or_else(|| {
            super::static_limits::replaced_method_limit(owner).filter(|_| alignment.observes())
        })
        .or_else(|| {
            super::static_limits::skipped_method_limit(
                owner,
                alignment.credited.as_ref(),
                &related_candidates,
            )
        })
        .or_else(|| {
            static_limit_for_focused_change(
                limit_text,
        old_line_text,
        log_evidence.as_ref(),
        &focus,
        owner,
        PythonBandSource {
            text: owner_source.unwrap_or(""),
            old_text: no_behavior.old_source,
            sole_line_replacement: no_behavior.sole_line_replacement,
        },
        &related_candidates,
    )
        })
    .or_else(|| {
        super::range_activation::loop_context_limit(
            owner,
            owner_source.unwrap_or(""),
            line,
            line_text,
            old_line_text,
            no_behavior.sole_line_replacement,
            no_behavior.loop_edit,
        )
    })
    // A pinned lambda body edit or dataclass default edit is read by the
    // module-value credit, which lifts only the limit its own reading answers.
    .filter(|limit| {
        module_value.is_empty()
            // No replacement holds the text, so none can have supplied it.
            || (limit.evidence != LAMBDA_LIMIT_EVIDENCE
                && !(distinct_text && limit.kind == StaticLimitKind::MockedModule)
                && !((imported_call || distinct_text) && limit.evidence == IMPORTED_NAME_LIMIT_EVIDENCE)
                && !owner.decorators.iter().any(|decorator| {
                    limit.evidence == format!("static_limit decorator_indirection: `{decorator}`")
                }))
    })
    .or_else(|| {
        module_constant
            .unresolved_string_read
            .then(|| PythonStaticLimit {
                kind: StaticLimitKind::MissingImportGraph,
                evidence: "static_limit missing_import_graph: module string reader path unresolved"
                    .to_string(),
                missing: "Static limit `missing_import_graph`: the module string changed, but the preview adapter cannot resolve a reached reader and a deciding assertion under its binding, activation and value limits. The consumer path is unknown.".to_string(),
            })
    })
    // Every one of these limits says how the test reaches the line is not
    // known; a text only that line supplies answers it.
    .or_else(|| (!distinct_text).then(&fallback_limits).flatten());
    // #15490: a plain `@property` getter that membership-tests `self.<attr>`
    // is an indirection only until the membership rule names an altered
    // member no constructed instance carries; that gap is the finding.
    let property_member_gap = static_limit
        .as_ref()
        .filter(|limit| limit.evidence == "static_limit decorator_indirection: `property`")
        .and_then(|_| {
            owner_source.zip(old_line_text).and_then(|(source, old)| {
                super::membership_activation::python_property_member_gap(
                    &membership_sites,
                    owner,
                    source,
                    line,
                    line_text,
                    old,
                    all_tests,
                    &related_candidates,
                    &focus,
                )
            })
        });
    let static_limit = if property_member_gap.is_some() {
        None
    } else {
        static_limit
    };
    let has_oracle_eligible_relation = related_candidates
        .iter()
        .any(|candidate| candidate.relation.uses_oracle());
    // The strongest assertion of an oracle-eligible related test whose every
    // assertion observes another behavior family (#5572). Such a row has no
    // oracle for this change; the finding names what it does observe, and
    // its repair card is never delegated.
    let other_family_kind = related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .filter(|candidate| {
            select_relevant_assertion(&candidate.test.assertions, Some(&focus))
                == PythonAssertionSelection::NoFamilyRelevant
        })
        .filter_map(|candidate| {
            select_relevant_assertion(&candidate.test.assertions, None).assertion()
        })
        .max_by_key(|assertion| assertion.oracle_strength.rank())
        .map(|assertion| assertion.oracle_kind.clone());
    // Whether any oracle-eligible row projects a different assertion than the
    // pre-#5572 strength-only pick. Delegation stays fail-closed for such a
    // finding: its rows are not the rows the delegation rules were established on.
    let mut selection_moved = related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .any(|candidate| {
            let selected =
                select_relevant_assertion(&candidate.test.assertions, Some(&focus)).assertion();
            let strength_only = strength_only_assertion(&candidate.test.assertions);
            match (selected, strength_only) {
                (Some(selected), Some(strength_only)) => !std::ptr::eq(selected, strength_only),
                (None, None) => false,
                _ => true,
            }
        });
    // A mock assertion that pins the arguments of the call the changed line
    // makes observes that call exactly, so it ranks as a strong oracle for this
    // change (see `effect_alignment.rs`); elsewhere it stays medium.
    let mock_pins_changed_call = alignment.observes()
        && alignment
            .credited
            .as_ref()
            .is_some_and(|credited| matches!(credited.kind, OracleKind::MockExpectation));
    let strongest_strength = related
        .iter()
        .map(|test| test.oracle_strength.rank())
        .chain(mock_pins_changed_call.then(|| OracleStrength::Strong.rank()))
        .chain((!module_value.is_empty()).then(|| OracleStrength::Strong.rank()))
        .chain(type_guard.is_some().then(|| OracleStrength::Strong.rank()))
        .max()
        .unwrap_or(0);
    let strongest_kind = alignment
        .credited
        .as_ref()
        .filter(|_| alignment.observes())
        .map(|credited| credited.kind.clone())
        .or_else(|| {
            related
                .iter()
                .max_by_key(|test| test.oracle_strength.rank())
                .map(|test| test.oracle_kind.clone())
        })
        .unwrap_or(OracleKind::Unknown);
    // A raise / error-path change is discriminated only by an oracle that observes the
    // RAISED exception (#1290 Class C). The alignment enforces this per assertion
    // (RIPR-SPEC-0238 rule 6): for an error-path change only an
    // `exact_error_variant` assertion that itself credits a branch observes it,
    // so a strong normal-path value assertion, which never runs the changed
    // raise, falls through to the strong-but-orthogonal branch below.

    // A changed default VALUE is discriminated only by a call that OMITS the
    // parameter (and so reaches the default). If every strong related test binds
    // the changed parameter explicitly — `render("Sam", verbose=False)` for a
    // `verbose=True` default change — the changed default is never exercised, so a
    // strong observing oracle does not discriminate it (#1289 trap 45). Block
    // `exposed` in that case and name the parameter(s) to test by omission.
    let changed_defaults = super::no_behavior::changed_default_parameters(
        old_line_text,
        line_text,
        no_behavior.multi_line_def_header_line,
        owner,
    );
    let changed_default_override = changed_defaults
        .as_deref()
        .and_then(|params| {
            changed_default_overridden_params(params, owner, &related_candidates, &focus)
        })
        .or_else(|| {
            // A method's default, which the free-function gate does not read
            // (#21821).
            super::method_default::changed_method_default_overridden_params(
                old_line_text,
                line_text,
                no_behavior.multi_line_def_header_line,
                owner,
                &related_candidates,
                &focus,
                super::method_default::OwnerFile {
                    source: owner_source,
                    owners,
                    all_tests,
                },
            )
        });
    let changed_default_not_overridden = changed_default_override.is_none();
    // A call can omit a fallback yet return an item instead (#5573).
    let static_limit = static_limit.or_else(|| {
        if !changed_default_not_overridden
            || strongest_strength < OracleStrength::Strong.rank()
            || !alignment.observes()
        {
            return None;
        }
        conditional_default::fallback_limit(
            changed_defaults.as_deref()?,
            owner,
            owner_source?,
            &related_candidates,
            &focus,
        )
    });
    // The credited assertion can read a stand-in its own test assigned over
    // the owner (#17969). No stand-in holds a text that only the line holds.
    let static_limit = static_limit.or_else(|| {
        if distinct_text || strongest_strength < OracleStrength::Strong.rank() {
            return None;
        }
        if alignment.observes() {
            return super::owner_substitution::stand_in_limit(
                alignment.credited.as_ref(),
                &related_candidates,
                owner,
            );
        }
        // An edit inside a raise's arguments earns no credit from the class
        // name a test spells (#20640). When every strong test replaces the
        // owner, none of them runs the raise, so none is a test to strengthen.
        old_line_text
            .filter(|old| same_class_raise_argument_edit(old, line_text))
            .and_then(|_| {
                super::owner_substitution::every_strong_test_stand_in_limit(
                    &related_candidates,
                    owner,
                )
            })
    });
    // An added `name=<literal>` that restates the declared default of every
    // workspace definition the call can reach (#16011) binds the same value as
    // before, so an oracle on an ordinary call cannot tell the two apart. A
    // mock assertion that pins the call's keywords still sees the edit.
    let default_keyword = old_line_text
        .filter(|_| !mock_pins_changed_call)
        .and_then(|old| {
            super::default_equal_keyword::default_equal_keyword(old, line_text, file, owners)
        });
    // `x[0]` and `x[-1]` are one element where `x` is a list of length one,
    // so no assertion can tell the two lines apart.
    let sole_element = old_line_text
        .zip(owner_source)
        .filter(|_| !no_behavior.new_line_in_multiline_string)
        .and_then(|(old, source)| {
            super::sole_element::sole_element_index(old, line_text, line, source)
        });
    // A header edit that only moves the positional-only `/` marker (#16011)
    // changes behavior only for a call that passes a moved parameter by
    // keyword. With no strong related call doing so, the edit is unconfirmed.
    let positional_only_gap = super::positional_only_marker::positional_only_marker_gap(
        old_line_text,
        line_text,
        owner,
        &related_candidates,
        &focus,
    );
    // A forwarded defaulted parameter dropped or replaced by `None` (#17976)
    // changes behavior only for a call that passes that parameter.
    let forwarded_gap = super::forwarded_param::forwarded_param_gap(
        old_line_text,
        line_text,
        owner,
        &related_candidates,
        &focus,
        mock_pins_changed_call,
    );
    // A condition whose only edit swaps `and` for `or` (#16203) differs only
    // for inputs where its operands disagree. Every strong related call
    // making them agree leaves the swap unconfirmed.
    let connective_gap = old_line_text.and_then(|old| {
        super::connective_swap::python_connective_evidence(
            old,
            line_text,
            owner,
            &related_candidates,
            &focus,
        )
    });
    // An `and`/`or` operand the strong related calls never activate
    // (#18855, #18856): an operand to its left decides the chain, or an
    // added operand takes the chain's neutral value. A line inside a
    // multiline string is data, not a chain.
    let operand_gap = old_line_text
        .filter(|_| !no_behavior.new_line_in_multiline_string)
        .and_then(|old| {
            super::operand_activation::python_operand_evidence(
                old,
                line_text,
                owner,
                owner_source,
                &related_candidates,
                &focus,
            )
        })
        // A wrapped chain (#21863) is read only when no other path to the owner
        // may pass an input the rows do not show.
        .filter(|evidence| {
            !evidence.wrapped
                || super::constant_arithmetic::owner_calls_all_read(
                    owner,
                    owner_source,
                    &related_candidates,
                    (owners, all_tests),
                )
        });
    // An option default every test overrides, and error text no test reads
    // (#20394).
    let argparse_site = argparse_edit::ArgparseSite {
        old_line_text: old_line_text
            .filter(|_| static_limit.is_none() && !no_behavior.new_line_in_multiline_string),
        line,
        owner,
        owner_source,
        related: &related_candidates,
        run: (owners, all_tests),
    };
    // A strip side, `round` digit count, sort direction or `get` fallback
    // edit (#16203) differs only for an argument with whitespace on the
    // dropped side, more decimal places, two different elements, or no such
    // key. A line inside a multiline string is data, not a call.
    let same_answer = |related: &[PythonRelatedCandidate<'_>], focus: &PythonAssertionFocus| {
        old_line_text
            .filter(|_| !no_behavior.new_line_in_multiline_string)
            .and_then(|old| {
                super::call_variant::python_call_variant_evidence(
                    old,
                    line_text,
                    line,
                    owner,
                    owner_source,
                    related,
                    focus,
                )
                // A changed numeric literal inside arithmetic over stable
                // parameters (#16973) differs only for inputs the two
                // expressions evaluate differently.
                .or_else(|| {
                    super::constant_arithmetic::python_constant_arithmetic_evidence(
                        old,
                        line_text,
                        line,
                        owner,
                        owner_source,
                        related,
                        focus,
                    )
                })
                // An edited fallback or comprehension element that Python never
                // evaluates for the inputs these calls pass (#17965).
                .or_else(|| {
                    super::unevaluated_expression::python_unevaluated_expression_evidence(
                        old,
                        line_text,
                        line,
                        owner,
                        owner_source,
                        related,
                        focus,
                    )
                })
            })
    };
    let call_variant_gap = same_answer(&related_candidates, &focus)
        // The rows read only direct owner calls: a helper, the owner passed
        // as a value, or another call may reach it with an input no row
        // shows, so either gate holds only when every path is a direct call
        // (#16973 review). Checked last: it scans the run's tests.
        .filter(|_| {
            super::constant_arithmetic::rows_show_every_call(
                owner,
                owner_source,
                &related_candidates,
                (owners, all_tests),
            )
        })
        // A test with a weaker assertion stands in no row, and may notice
        // (`assert not total(3)`, #23150).
        .filter(|_| {
            let any_strength = focus.with_any_strength();
            let returned = old_line_text.and_then(|old| {
                super::constant_arithmetic::returned_values(
                    old,
                    line_text,
                    line,
                    owner,
                    owner_source,
                )
            });
            !super::weaker_checks::may_notice(
                owner,
                &related_candidates,
                &focus,
                |weaker| same_answer(std::slice::from_ref(weaker), &any_strength).is_some(),
                returned.as_ref().map(|returned| returned as _),
            )
        })
        .or_else(|| argparse_edit::overridden_option_default(argparse_site, &focus));

    // A changed relational predicate (`qty > on_hand` -> `qty >= on_hand`) only
    // behaves differently when its operands are equal, so a strong exact-value
    // oracle that calls the owner away from that boundary still passes after
    // the change. The same fail-closed rule covers an equality-to-equality
    // constant change (`n == 11` -> `n == 10`): input 20 takes the else branch
    // both ways, and a `!=` comparison whose operands changed. `is` and
    // operator flips stay outside the gate. Mirror the Rust
    // activation rule: once a strong related test calls the owner with literal
    // arguments, `exposed` requires one of those calls to bind both operands
    // to equal values (or, for `==` -> `==`, either compared literal).
    // Unresolved operands never count as observed, so this fails closed to
    // `weakly_exposed` without naming a boundary they may already reach. A
    // recognized owner call whose inputs went unread (`UnreadInput`, #15287)
    // fails closed the same way. With no recognized owner call at all the gate
    // cannot see the activation either way; that case keeps the oracle verdict
    // and carries a named `boundary_activation_unresolved` limitation instead.
    // #15632: an edit to the members of a literal collection in a membership
    // test changes the result only for an input equal to an altered member,
    // whatever statement holds the comparison.
    let membership_gap = static_limit
        .is_none()
        .then(
            || match (owner_source.zip(old_line_text), deleted_membership) {
                (Some((source, old)), _) => {
                    super::membership_activation::python_membership_member_gap(
                        &membership_sites,
                        owner,
                        source,
                        line,
                        line_text,
                        old,
                        Some(all_tests),
                        &related_candidates,
                        &focus,
                    )
                }
                (None, Some(view)) => super::membership_activation::python_membership_deleted_gap(
                    &membership_sites,
                    owner,
                    view.old_source,
                    view.old_line,
                    view.new_source,
                    line,
                    line_text,
                    &related_candidates,
                    &focus,
                ),
                (None, None) => None,
            },
        )
        .flatten();
    // An `and`/`or` swap (#16203) moves no comparison boundary, so its
    // comparisons' boundaries do not decide whether a call discriminates it;
    // the connective gate above reads that instead.
    let connective_swap_only = old_line_text
        .and_then(|old| super::connective_swap::swapped_connective(old, line_text))
        .is_some();
    let property_gap_note = property_member_gap.clone();
    // #20843: `==` and `is` agree on every value the strong calls show.
    let identity_gap = (static_limit.is_none()
        && no_behavior.sole_line_replacement
        && !no_behavior.abstain_boundary_readers())
    .then_some(old_line_text.zip(owner_source))
    .flatten()
    .and_then(|(old, source)| {
        super::boundary::identity_swap::same_object_gap(
            (line, line_text, old),
            owner,
            source,
            &related_candidates,
            &focus,
            || {
                super::constant_arithmetic::owner_paths_enumerated(
                    owner,
                    owner_source,
                    &related_candidates,
                    (owners, all_tests),
                )
            },
        )
    });
    let property_member_gap = property_member_gap.or(identity_gap);
    // Calls through a function that only hands its arguments on enter the
    // changed code, yet may get the same answer from both lines (#21491).
    let forwarded_tell_nothing = |forwarded: &[PythonRelatedCandidate<'_>]| {
        no_behavior.sole_line_replacement
            && owner_source
                .zip(old_line_text)
                .is_some_and(|(source, old_line_text)| {
                    let site = super::version_run::WitnessSite {
                        source,
                        line,
                        old_line_text,
                    };
                    super::version_run::forwarded_answers_alike(owner, site, forwarded, owners)
                })
    };
    let boundary = membership_gap.or(property_member_gap).or_else(|| {
        (static_limit.is_none()
            && !connective_swap_only
            && !no_behavior.abstain_boundary_readers()
            && matches!(family, ProbeFamily::Predicate))
        .then(|| {
            // `a * 2 if n > 3 else b` to `a * 3 if n > 3 else b` moves no limit.
            if let Some((old, source)) = old_line_text.zip(owner_source) {
                use super::version_run::{Told, WitnessSite, keeps_the_conditions, tests_tell};
                let told =
                    if no_behavior.sole_line_replacement && keeps_the_conditions(line_text, old) {
                        let site = WitnessSite {
                            source,
                            line,
                            old_line_text: old,
                        };
                        tests_tell(owner, site, &related_candidates, owners)
                    } else {
                        Told::Unread(related_candidates.to_vec())
                    };
                let settled = match told {
                    Told::Apart => true,
                    Told::Unread(unread) => {
                        super::conditional_expression::edits_an_arm_the_calls_settle(
                            owner,
                            source,
                            line,
                            (line_text, old),
                            (&related_candidates, &unread),
                            &focus,
                        )
                    }
                };
                if settled {
                    return None;
                }
            }
            if no_behavior.sole_line_replacement
                && let Some((old, source)) = old_line_text.zip(owner_source)
                && let Some(read) = super::boundary::splat_length::evidence(
                    line,
                    line_text,
                    old,
                    owner,
                    source,
                    &related_candidates,
                )
            {
                return Some(read);
            }
            if let (Some(old), Some(source)) = (old_line_text, owner_source)
                && let Some(gap) = super::boundary::predicate_edit::comparison_evidence(
                    (line, line_text, old),
                    no_behavior.sole_line_replacement,
                    (owner, owners),
                    source,
                    &related_candidates,
                    &focus,
                )
                && super::constant_arithmetic::owner_paths_enumerated(
                    owner,
                    owner_source,
                    &related_candidates,
                    (owners, all_tests),
                )
            {
                return Some(gap);
            }
            let read = |candidates: &[PythonRelatedCandidate<'_>]| {
                python_boundary_evidence(
                    line_text,
                    old_line_text,
                    owner,
                    owner_source,
                    candidates,
                    &focus,
                    no_behavior.added_code(line),
                )
            };
            let misses_the_boundary = |found: &super::boundary::PythonBoundaryEvidence| {
                matches!(
                    found.activation,
                    BoundaryActivation::Missing
                        | BoundaryActivation::UnreadInput
                        | BoundaryActivation::UnplacedOperand
                )
            };
            let evidence = read(&related_candidates);
            // #19441: the boundary rows come from owner calls in related tests
            // only. A strong test that calls a pure forwarder of the owner
            // (`check(x)` returning `big(x)`) passes the owner an input no row
            // holds, so a miss is read again with that test's forwarder calls
            // as owner rows, as the guarded-arm readers do (#19203).
            match (evidence, owner_source) {
                (Some(found), Some(source)) if misses_the_boundary(&found) => {
                    let forwarded = super::caller_rows::forwarded_caller_candidates(
                        owner, owners, all_tests, source, &focus,
                    );
                    super::forwarder_rows::read_with_forwarded(
                        Some(found),
                        &related_candidates,
                        forwarded,
                        read,
                        |evidence| evidence.as_ref().is_some_and(misses_the_boundary),
                        forwarded_tell_nothing,
                    )
                }
                (evidence, _) => evidence,
            }
            .map(|found| {
                // A call on the new boundary is no witness when the old
                // condition was no comparison and took the same branch
                // (`not n` to `n <= 0`, tested with 0; #23015).
                (found.activation == BoundaryActivation::Observed)
                    .then(|| {
                        super::boundary::predicate_edit::observed_call_gap(
                            (line, line_text, old_line_text?),
                            owner,
                            &related_candidates,
                            &focus,
                            owner_source,
                            || {
                                super::constant_arithmetic::owner_paths_enumerated(
                                    owner,
                                    owner_source,
                                    &related_candidates,
                                    (owners, all_tests),
                                )
                            },
                        )
                    })
                    .flatten()
                    .unwrap_or(found)
            })
            .or_else(|| {
                super::boundary::predicate_edit::whole_condition_gap(
                    (line, line_text, old_line_text?),
                    owner,
                    &related_candidates,
                    owner_source,
                )
                .filter(|_| {
                    super::constant_arithmetic::owner_paths_enumerated(
                        owner,
                        owner_source,
                        &related_candidates,
                        (owners, all_tests),
                    )
                })
            })
        })
        .flatten()
    });
    // A returned `n <= 1` changed to `n == 1` is a return-value probe, which
    // the boundary readers above do not take (#20411).
    let boundary = boundary.or_else(|| {
        if static_limit.is_some()
            || !no_behavior.sole_line_replacement
            || no_behavior.abstain_boundary_readers()
            || !matches!(family, ProbeFamily::ReturnValue)
        {
            return None;
        }
        super::boundary::predicate_edit::same_order::evidence(
            (line_text, old_line_text?),
            owner,
            owners,
            &related_candidates,
        )
        .filter(|_| {
            super::constant_arithmetic::owner_paths_enumerated(
                owner,
                owner_source,
                &related_candidates,
                (owners, all_tests),
            )
        })
    });
    let loop_boundary_unknown = boundary.as_ref().is_some_and(|e| {
        matches!(
            e.activation,
            BoundaryActivation::Unresolved
                | BoundaryActivation::UnreadInput
                | BoundaryActivation::UnplacedOperand
        ) || (e.activation == BoundaryActivation::Missing && e.discriminator.is_none())
    }) && super::boundary::unresolved_loop_list_boundary(
        line,
        line_text,
        old_line_text,
        owner_source,
        owner,
        &related_candidates,
        &focus,
    );
    // Paired case headers and literal continuation lines use the native match
    // statement on both sides. A pure deletion uses the existing base-side
    // source view, with the same symmetric arm-selection test.
    let pattern_line = |raw: &str| {
        (raw.contains('|') && (raw.trim_start().starts_with("case") || old_guard.is_some()))
            || ((no_behavior.brackets.new_in || no_behavior.brackets.old_in)
                && owner_source.is_some_and(|source| source.contains("case")))
    };
    let pattern_edit = pattern_line(line_text) || old_line_text.is_some_and(pattern_line);
    let match_gap =
        if static_limit.is_none() && (pattern_edit || no_behavior.whole_match_arm.is_some()) {
            let side = owner_source
                .map(|source| (owner, source, line))
                .or_else(|| {
                    old_guard
                        .as_ref()
                        .map(|view| (&view.owner, view.source, view.line))
                });
            side.and_then(|(site_owner, source, site_line)| {
                if let Some(edit) = no_behavior.whole_match_arm {
                    return edit.missing(site_owner, source, &related_candidates, &focus);
                }
                super::match_alternatives::missing(
                    site_owner,
                    source,
                    site_line,
                    old_line_text.unwrap_or(""),
                    no_behavior.sole_line_replacement || no_behavior.sole_unpaired_line,
                    &related_candidates,
                    &focus,
                )
            })
        } else {
            None
        };
    let missing_alternative = match_gap.is_some();
    let compound_atom_boundary = (static_limit.is_none()
        && !no_behavior.abstain_boundary_readers()
        && matches!(family, ProbeFamily::Predicate))
    .then(|| {
        super::compound_atom_boundary::python_compound_atom_boundary_evidence(
            line_text,
            old_line_text,
            owner,
            &related_candidates,
            &focus,
        )
    })
    .flatten();
    let compound_atom_downgrade = compound_atom_boundary.as_ref().and_then(|evidence| {
        if matches!(evidence.activation, BoundaryActivation::Observed) {
            None
        } else {
            Some((
                evidence.activation,
                evidence.discriminator.clone(),
                evidence.reason.clone(),
            ))
        }
    });
    // A matched assertion whose exact Python input flips the None result
    // already witnesses this edit. A textual argument reader can miss that
    // input (e.g. a string escape); keep its independently observed rows.
    let line_boundary = match_gap.or(boundary).filter(|evidence| {
        matches!(evidence.activation, BoundaryActivation::Observed)
            || !none_pins
                .as_ref()
                .zip(alignment.credited.as_ref())
                .is_some_and(|(pins, credit)| pins.credits(credit, &related_candidates))
    });
    // Fail closed (#15287): a boundary no strong related call is established to
    // reach is a gap whether the calls were readable and off the boundary
    // (`Missing`) or passed test-side inputs the reader cannot see
    // (`UnreadInput`: a `*args` row, a test local, a parametrize row naming a
    // value). `Unresolved` (no recognized owner call, or an operand the owner
    // rebinds while every call was read, none of them a table row passed as
    // `f(*args)`, #20516) keeps the oracle verdict with its named limitation.
    let boundary_gap: Option<PredicateBoundaryGap> = line_boundary
        .as_ref()
        .and_then(|evidence| {
            matches!(
                evidence.activation,
                BoundaryActivation::Missing
                    | BoundaryActivation::UnreadInput
                    | BoundaryActivation::UnplacedOperand
            )
            .then(|| PredicateBoundaryGap {
                activation: evidence.activation,
                discriminator: evidence.discriminator.clone(),
                reason: evidence.reason.clone(),
            })
        })
        .or_else(|| {
            // Returned multiline literals may still be `exposed` through the
            // return oracle. Assigned or embedded string data keeps the
            // predicate family without a readable boundary.
            (no_behavior.abstain_boundary_readers()
                && matches!(family, ProbeFamily::Predicate)
                && !no_behavior.multiline_string_return_literal_interior)
            .then(|| PredicateBoundaryGap {
                activation: BoundaryActivation::Missing,
                discriminator: None,
                reason:
                    "The changed line is multiline string literal data, not executable predicate code (#22316)."
                        .to_string(),
            })
        });
    let boundary = line_boundary.or(compound_atom_boundary);
    let boundary_gap_for_missing = boundary_gap.clone().or_else(|| {
        compound_atom_downgrade
            .as_ref()
            .map(|(activation, discriminator, reason)| PredicateBoundaryGap {
                activation: *activation,
                discriminator: discriminator.clone(),
                reason: reason.clone(),
            })
    });
    let mut boundary_downgraded = false;
    let mut connective_downgraded = false;
    let mut inactive_operand = None;
    let mut call_variant_downgraded = false;
    // A removed or added additive call term changes the result only where the
    // term is nonzero (#6733). When every strong related call gives it the
    // value 0, a strong oracle passes either way.
    let inactive_term = (static_limit.is_none()
        && boundary_gap.is_none()
        && !no_behavior.multi_line_def_header_line)
        .then(|| {
            old_line_text.and_then(|old| {
                python_inactive_term_evidence(
                    old,
                    line_text,
                    owner,
                    owners,
                    &related_candidates,
                    &focus,
                )
                // A changed literal argument of a short-circuiting local
                // closure (#18096) is never read when every strong related
                // call settles the closure's guard.
                .or_else(|| {
                    owner_source.and_then(|source| {
                        super::closure_argument::python_inactive_closure_argument_evidence(
                            line,
                            old,
                            line_text,
                            owner,
                            source,
                            &related_candidates,
                            &focus,
                        )
                    })
                })
            })
        })
        .flatten();
    let mut term_downgraded = false;
    // Guarded-arm activation gate (#7392): a return-value change inside a
    // guarding `if` arm executes only when the guarding comparisons accept a
    // call's inputs. When every strong related call provably fails the guard,
    // the changed line never runs under an observed input and a strong
    // exact-value oracle passes either way — the same fail-closed rule as the
    // predicate boundary gate, read on the reachability side instead of the
    // equality side. Unreadable guards, unbound operands, and rows without
    // literal inputs fail open and keep the existing oracle verdict.
    let read_guarded_arm = |related_candidates: &[PythonRelatedCandidate<'_>]| {
        let every_path_is_read = || {
            super::constant_arithmetic::owner_calls_all_read(
                owner,
                owner_source,
                related_candidates,
                (owners, all_tests),
            )
        };
        let guarded_arm_gap = (static_limit.is_none()
            && matches!(
                family,
                ProbeFamily::ReturnValue
                    | ProbeFamily::FieldConstruction
                    | ProbeFamily::Predicate
                    | ProbeFamily::SideEffect
                    | ProbeFamily::ErrorPath
            )
            && boundary_gap.is_none()
            && inactive_term.is_none()
            && !no_behavior.multi_line_def_header_line)
            .then(|| {
                owner_source.and_then(|source| {
                if matches!(family, ProbeFamily::Predicate)
                    && let Some(gap) = conditional_expression::python_conditional_expression_gap(
                        owner,
                        source,
                        line,
                        line_text,
                        old_line_text,
                        related_candidates,
                        &focus,
                    )
                {
                    // #9184: a conditional expression (`a if c else b`) reads
                    // as a predicate probe with its own unreached-arm reading.
                    return Some(gap);
                }
                // The enclosing-guard walk asks whether the changed line runs
                // at all, which does not depend on the line's shape: a local
                // assignment, a call, or the continuation line of a wrapped
                // call inside an arm no observed input enters is as
                // unexecuted as a `return` there, and so is a `raise` whose
                // message another arm's assertion happens to tell apart.
                // Those shapes are read only in a function or method body.
                // This is a conservative scope limit, not a repair: the rows
                // bind that owner's parameters and a class or module body
                // has none, and no observed case depends on the refusal.
                if matches!(
                    family,
                    ProbeFamily::Predicate | ProbeFamily::SideEffect | ProbeFamily::ErrorPath
                ) && owner.owner_kind.is_none()
                {
                    return None;
                }
                // A continuation line is nested where its statement opens,
                // not where it is indented.
                let statement_line = no_behavior
                    .brackets
                    .span
                    .map_or(line, |(open, _)| open.min(line));
                guard_activation::arm_gap_beside_raising_calls(
                    owner,
                    source,
                    statement_line,
                    related_candidates,
                    &focus,
                    &every_path_is_read,
                )
                .or_else(|| {
                    // #21599: an added `if` header whose condition no
                    // observed input makes true runs the old code for each
                    // of them.
                    (matches!(family, ProbeFamily::Predicate)
                        && old_line_text.is_none()
                        && no_behavior.added_if_arm_all_new)
                        .then(|| {
                            super::added_condition::python_added_condition_gap(
                                owner,
                                source,
                                statement_line,
                                related_candidates,
                                &focus,
                                all_tests,
                            )
                        })
                        .flatten()
                })
                .or_else(|| {
                    // #9429: a `match` arm or a `.get` default that no
                    // observed input reaches reads the same way.
                    arm_activation::python_unreached_arm_gap(
                        owner,
                        source,
                        line,
                        line_text,
                        old_line_text,
                        related_candidates,
                        &focus,
                    )
                })
                .or_else(|| {
                    // #9429: an owner observed only through a further method
                    // call on its result.
                    arm_activation::python_chained_receiver_gap(
                        owner,
                        source,
                        line,
                        line_text,
                        old_line_text,
                        related_candidates,
                        &focus,
                    )
                })
                .or_else(|| {
                    // #17965: an `except` handler or `try ... else` clause
                    // that provably no observed input enters.
                    handler_entry::python_unentered_try_clause_gap(
                        owner,
                        source,
                        statement_line,
                        related_candidates,
                        &focus,
                    )
                })
                .or_else(|| {
                    // #17965: the fall-through `return` of a search loop
                    // that provably every observed input returns inside.
                    loop_entry::python_unentered_loop_fallthrough_gap(
                        owner,
                        source,
                        statement_line,
                        related_candidates,
                        &focus,
                    )
                })
                .or_else(|| {
                    // #17965: an `if` arm inside a loop body that no
                    // observed element satisfies.
                    loop_entry::python_unentered_in_loop_if_gap(
                        owner,
                        source,
                        statement_line,
                        related_candidates,
                        &focus,
                    )
                })
                .or_else(|| {
                    // #23715: a changed condition on a loop element that
                    // decides every observed element as it did before.
                    loop_entry::python_in_loop_condition_same_answer_gap(
                        owner,
                        source,
                        line,
                        old_line_text,
                        related_candidates,
                        &focus,
                        all_tests,
                    )
                })
            })
            })
            .flatten();
        // #11889: a deleted line is read on the old side. When every strong related
        // call provably fails the guards that enclosed it there, the line never ran
        // under an observed input, so no strong oracle could notice its removal.
        guarded_arm_gap.or_else(|| {
            let view = old_guard.as_ref()?;
            (static_limit.is_none()
                && boundary_gap.is_none()
                && inactive_term.is_none()
                && !no_behavior.multi_line_def_header_line)
                .then(|| {
                    guard_activation::python_old_side_guarded_arm_gap(
                        &view.owner,
                        view.source,
                        view.line,
                        related_candidates,
                        &focus,
                        &every_path_is_read,
                        &view.parameters,
                    )
                })
                .flatten()
        })
    };
    let guarded_arm_gap = read_guarded_arm(&related_candidates);
    // #19203: the reading's rows come from owner calls in related tests only.
    // A strong test that calls a pure forwarder of the owner (`parse(s)`
    // returning `to_int(s)`) passes the owner an input no row holds, so the
    // reading is read again with that test's forwarder calls as owner rows.
    // Other callers are not read (`caller_rows.rs`). A gap about what the
    // assertion reads (`chained_receiver`) is not about inputs.
    // #21949: a test may also run the owner in a way no row shows (a caller, a
    // fixture, `run = pick`). The gap then speaks only for the calls that are
    // read: it stays a weak finding, but asks for no input that a test may
    // already pass.
    let mut other_route = None;
    let guarded_arm_gap = match (guarded_arm_gap, owner_source) {
        (Some(gap), Some(source)) if !gap.chained_receiver => {
            let forwarded = super::caller_rows::forwarded_caller_candidates(
                owner, owners, all_tests, source, &focus,
            );
            if !gap.no_input_runs {
                other_route = super::boundary::setup_side::another_route(
                    owner,
                    &related_candidates,
                    &forwarded,
                    &focus,
                    (owners, all_tests),
                )
                .or_else(|| super::boundary::setup_side::used_by_its_module(owner, source));
            }
            super::forwarder_rows::read_with_forwarded(
                Some(gap),
                &related_candidates,
                forwarded,
                read_guarded_arm,
                Option::is_some,
                forwarded_tell_nothing,
            )
        }
        (gap, _) => gap,
    };
    // #20271: an earlier arm of the chain can take every input first.
    let guarded_arm_gap = guarded_arm_gap.or_else(|| {
        let source = owner_source.filter(|_| {
            static_limit.is_none()
                && boundary_gap.is_none()
                && inactive_term.is_none()
                && !no_behavior.multi_line_def_header_line
                && matches!(
                    family,
                    ProbeFamily::ReturnValue
                        | ProbeFamily::FieldConstruction
                        | ProbeFamily::SideEffect
                        | ProbeFamily::ErrorPath
                )
        })?;
        let read = |candidates: &[PythonRelatedCandidate<'_>]| {
            super::boundary::condition_reach::earlier_arm_gap(
                owner, source, line, candidates, &focus, all_tests,
            )
        };
        let gap = read(&related_candidates)?;
        // A strong test that calls a pure forwarder of the owner hands it an
        // input no row holds (#19203), so the reading is taken again with
        // those calls as owner rows.
        let forwarded = super::caller_rows::forwarded_caller_candidates(
            owner, owners, all_tests, source, &focus,
        );
        if forwarded.is_empty() {
            return Some(gap);
        }
        let with_forwarded: Vec<PythonRelatedCandidate<'_>> = related_candidates
            .iter()
            .copied()
            .chain(forwarded)
            .collect();
        read(&with_forwarded)
    });
    // #19169: a test of an enclosing function can miss the nested call or
    // discard its result. Keep the ordinary guard and observation reporting.
    let nested_gap = (static_limit.is_none()
        && guarded_arm_gap.is_none()
        && boundary_gap.is_none()
        && inactive_term.is_none())
    .then(|| {
        super::nested_result::python_nested_result_gap(
            owner,
            owners,
            owner_source,
            line_text,
            old_line_text,
            &related_candidates,
            &focus,
        )
    })
    .flatten();
    let (guarded_arm_gap, nested_result_gap) = match nested_gap {
        Some(super::nested_result::NestedGap::Inactive(gap)) => (Some(gap), None),
        Some(super::nested_result::NestedGap::Discarded(gap)) => (None, Some(gap)),
        None => (guarded_arm_gap, None),
    };
    // #17847: Hypothesis `@example` rows are not every input a `@given`
    // test passes. An activation gap read off them (no example enters the
    // guard or sits on the boundary) abstains as `property_based_test` instead
    // of a weak finding that prescribes an input the strategy may already
    // generate. A chained-receiver gap is about what the assertion reads, not
    // which inputs run, so it stays.
    let example_rows_limit = (static_limit.is_none()
        && (boundary_gap.is_some()
            || guarded_arm_gap
                .as_ref()
                .is_some_and(|gap| !gap.chained_receiver)))
    .then(|| example_rows_leave_generated_inputs_open(&related_candidates))
    .flatten();
    let (static_limit, boundary_gap, guarded_arm_gap) = match example_rows_limit {
        Some(limit) => (Some(limit), None, None),
        None => (static_limit, boundary_gap, guarded_arm_gap),
    };
    let mut guarded_arm_downgraded = false;
    // Message-pin gate (#9185): a message-only change to a `raise` is
    // discriminated by a `match=` pattern only when the pattern accepts one
    // message and rejects the other. When every strong related error
    // assertion pins the exception with a literal pattern that matches the old
    // and the new message alike, it pins only the exception class. Unreadable
    // patterns, non-literal messages and other assertion shapes fail open. The
    // two-step `msg = "..."` / `raise Exc(msg)` form is a plain assignment
    // (predicate family) that the gate resolves through the owner's raise.
    let message_pin_gap = (static_limit.is_none()
        && matches!(family, ProbeFamily::ErrorPath | ProbeFamily::Predicate)
        && !no_behavior.multi_line_def_header_line)
        .then(|| {
            let message = message_pin::python_message_pin_gap(
                line_text,
                old_line_text,
                owner,
                owner_source,
                line,
                &related_candidates,
                &focus,
            );
            let argument_raise = || {
                // #18850: the expected message is none the owner raises, and
                // an argument call evaluated first can raise it instead. A
                // changed raise line (#19721) also counts its old message.
                use message_pin::argument_raise::ChangedLine;
                let changed = match family {
                    ProbeFamily::Predicate => Some(ChangedLine::Guard),
                    ProbeFamily::ErrorPath => {
                        old_line_text.map(|old_line_text| ChangedLine::Raise { old_line_text })
                    }
                    _ => None,
                }?;
                message_pin::argument_raise::python_argument_raise_gap(
                    owner,
                    owner_source,
                    line,
                    changed,
                    &related_candidates,
                    &focus,
                )
            };
            // Where every pattern matches neither message, advice to write a
            // better pattern still could not reach a raise that the argument
            // call pre-empts, so that cause is named instead (#19721).
            match message {
                Some(gap) if !gap.matches_neither_only => Some(gap),
                message => argument_raise().or(message),
            }
            .or_else(|| {
                // #15356: a raised-class swap that no assertion names exactly.
                // The credited exception-variant read (below) already granted
                // its own exact assertion, so it is not repeated here.
                exception_variants.is_empty().then(|| {
                    message_pin::python_raised_type_pin_gap(
                        line_text,
                        old_line_text,
                        owner,
                        owner_source,
                        &related_candidates,
                        &focus,
                        no_behavior.imported_raise_class_distinct,
                    )
                })?
            })
            .or_else(|| {
                // #21288: an added or multi-line `raise` whose message no
                // related `match=` pattern can match.
                message_pin::other_raise::python_other_raise_gap(
                    old_line_text,
                    owner,
                    owner_source,
                    line,
                    &related_candidates,
                    &focus,
                )
            })
            .or_else(|| {
                // #21907: an argument that only sets an attribute of the
                // error, which no assertion reads.
                message_pin::silent_argument::python_silent_argument_gap(
                    (line_text, old_line_text),
                    owner,
                    owner_source,
                    line,
                    &related_candidates,
                    &focus,
                    (owners, all_tests),
                )
            })
        })
        .flatten();
    // An undecided loop or `match` exit names no input, so it gives way to a
    // message-pin reading, which names the missing check (#20142).
    let guarded_arm_gap =
        guarded_arm_gap.filter(|gap| message_pin_gap.is_none() || !gap.passage_not_established());
    // Class-attribute text gate (#15294): a changed class-body string constant
    // is exposed only when a related assertion carries a literal that the old
    // text accepts and the new text rejects. A non-string value (#16009) is
    // exposed only when a related test reads the name or calls a method that
    // reads it. Other shapes fail open.
    let class_attr_gap = static_limit
        .is_none()
        .then(|| {
            // #20389: a changed field default whose only assertions read
            // another field, or a value the test passed for that field.
            super::class_field_default::python_class_field_default_gap(
                line_text,
                old_line_text,
                owner,
                owner_source,
                line,
                &related_candidates,
                all_tests,
            )
            .or_else(|| {
                class_attr_pin::python_class_attr_pin_gap(
                    line_text,
                    old_line_text,
                    owner,
                    owner_source,
                    line,
                    &related_candidates,
                )
            })
            .or_else(|| {
                // #16009: the same reading for a non-string class attribute
                // value, through the class methods that read the name.
                super::class_attr_reader::python_class_attr_reader_gap(
                    line_text,
                    old_line_text,
                    owner,
                    owner_source,
                    line,
                    &related_candidates,
                    all_tests,
                )
            })
        })
        .flatten();
    // `parser.error` text no related test reads (#20394) is the same gap as a
    // message pin that reads neither text.
    let message_pin_gap =
        message_pin_gap.or_else(|| argparse_edit::unread_error_text(argparse_site));
    // #23798: message text behind a receiver that only the wider fixture
    // reading resolves stays uncredited until an assertion is read to check
    // it (#23803). Credit the related tests earn without that reading stays:
    // the finding is read once more over those tests with their fixtures
    // as main read them, and the hold applies only when that reading is not
    // `exposed`.
    let fixture_text_hold = (message_pin_gap.is_none() && static_limit.is_none())
        .then(|| {
            message_pin::fixture_text::python_fixture_message_text_gap(
                line_text,
                old_line_text,
                owner,
                owner_source,
                line,
                &related_candidates,
            )
        })
        .flatten()
        .filter(|_| {
            let without_wider_reading =
                message_pin::fixture_text::tests_without_wider_reading(&related_candidates);
            !classify_with_mock_siblings(
                ChangeSite {
                    file,
                    line,
                    owner: site_owner,
                    old_guard: None,
                    deleted_membership: None,
                },
                line_text,
                old_line_text,
                owners,
                &without_wider_reading,
                no_behavior,
                owner_source,
                None,
                None,
                &[],
            )
            .is_some_and(|finding| finding.class == ExposureClass::Exposed)
        });
    let message_pin_gap = message_pin_gap.or(fixture_text_hold);
    // Recorded-container reader gate (#16010): a rewritten
    // `self.name.append(..)` or `NAME.append(..)` is observed only by a test
    // that reads the container or calls something that reads it. A pin on
    // the owner's own result reaches it without observing what it records.
    // Shapes whose readers cannot all be listed fail open.
    let self_container_read = static_limit
        .is_none()
        .then(|| {
            self_container_reader::python_self_container_reader_gap(
                &self_container_reader::ChangedRecord {
                    text: line_text,
                    old_text: old_line_text,
                    line,
                },
                owner,
                owners,
                owner_source,
                &related_candidates,
                all_tests,
            )
        })
        .flatten();
    let (static_limit, self_container_gap) = match self_container_read {
        Some(self_container_reader::ContainerObservation::Gap(gap)) => (static_limit, Some(gap)),
        Some(self_container_reader::ContainerObservation::Limited(limit)) => (Some(limit), None),
        None => (static_limit, None),
    };
    // #13622: an old-type exact assertion after a raised-type replacement is
    // recorded as advisory evidence only; it never changes the class here. The
    // gap-bound repair closure reads it (RIPR-SPEC-0310).
    let stale_raised_type_pins = if static_limit.is_none()
        && matches!(family, ProbeFamily::ErrorPath)
        && !no_behavior.multi_line_def_header_line
        && exception_variants.is_empty()
    {
        // Resolving an imported expectation requires both the framework
        // and the owner's actual module identity. Plain pins need neither.
        let alias_scope = if no_behavior.sole_line_replacement
            && no_behavior.module_import_unshadowed
            && no_behavior.pytest_import_unshadowed
        {
            owners
                .iter()
                .find(|candidate| candidate.is_module_owner() && candidate.file == owner.file)
                .map(|module| (owner, module))
        } else {
            None
        };
        super::exception_variant::stale_raised_type_pins(
            line_text,
            old_line_text,
            owner_source,
            &related_candidates,
            &focus,
            alias_scope,
        )
    } else {
        Vec::new()
    };
    let mut message_pin_downgraded = false;
    let mut class_attr_downgraded = false;
    let mut self_container_downgraded = false;
    // Table-driven expected values that never vary the changed returned
    // operand cannot discriminate `return default` -> `return None` (#6651).
    // The same gate evaluates simple integer arithmetic per row so a 20xx
    // year table cannot credit `year % 100` -> `year % 1000`. A non-table
    // strong test, a row that distinguishes the arithmetic, or an unreadable
    // table keeps the existing oracle verdict.
    let unvaried_table = (static_limit.is_none()
        && matches!(
            family,
            ProbeFamily::ReturnValue | ProbeFamily::FieldConstruction | ProbeFamily::Predicate
        )
        && boundary_gap.is_none()
        && inactive_term.is_none()
        && guarded_arm_gap.is_none())
    .then(|| {
        python_unvaried_table_operand(
            line_text,
            old_line_text,
            owner,
            &related_candidates,
            &focus,
            no_behavior.sole_line_replacement,
        )
    })
    .flatten()
    .or_else(|| nested_result_gap.filter(|_| static_limit.is_none()));
    let mut table_downgraded = false;
    // An `approx` band that provably admits both the old and the new result
    // lets a strong assertion pass either way (#9546, RIPR-SPEC-0238 rule 21).
    // The reading succeeds only on a `return` line or a straight-line body
    // assignment (#13723), whatever its probe family, and the static-limit
    // pass lifts the band limit on the same reading, so the gap applies to
    // every family: gating it on `ReturnValue` credited an absorbed edit to
    // an assignment as exposed.
    let band_gap = (static_limit.is_none()
        && boundary_gap.is_none()
        && inactive_term.is_none()
        && guarded_arm_gap.is_none()
        && unvaried_table.is_none()
        && !no_behavior.multi_line_def_header_line)
        .then(|| {
            match python_band_reading(
                old_line_text,
                line_text,
                owner,
                PythonBandSource {
                    text: owner_source.unwrap_or(""),
                    old_text: no_behavior.old_source,
                    sole_line_replacement: no_behavior.sole_line_replacement,
                },
                &related_candidates,
                &focus,
            ) {
                PythonBandReading::Read(evidence)
                    if evidence.verdict == PythonBandVerdict::Absorbs =>
                {
                    Some(evidence)
                }
                _ => None,
            }
        })
        .flatten();
    let mut band_downgraded = false;
    // The readers above name the input an edit needs from its shape. Where
    // none of them speaks, running both versions on every related call can
    // still show that no test gets another value from the new line, although
    // some input would.
    let inactive_term = inactive_term.or_else(|| {
        if static_limit.is_some()
            || boundary_gap.is_some()
            || guarded_arm_gap.is_some()
            || unvaried_table.is_some()
            || band_gap.is_some()
            || strongest_strength < OracleStrength::Strong.rank()
            || !no_behavior.sole_line_replacement
        {
            return None;
        }
        let site = super::version_run::WitnessSite {
            source: owner_source?,
            line,
            old_line_text: old_line_text?,
        };
        super::version_run::equal_answers(owner, site, &related_candidates, (owners, all_tests))
    });
    // #9226: an integer-literal edit on a line the imported-symbol limit would
    // abstain on. The callee is not evaluated, so a strong exact oracle that
    // observes the owner is not credited as a discriminator: the limit is
    // lifted to `weakly_exposed` with no repair signal. Any other oracle shape
    // keeps the abstention.
    let imported_literal_gap = static_limit
        .as_ref()
        .is_some_and(|limit| limit.evidence == IMPORTED_NAME_LIMIT_EVIDENCE)
        && old_line_text.is_some_and(|old| integer_literal_swap(old, line_text))
        && !contains_lambda_keyword(line_text)
        && log_evidence.is_none()
        && has_oracle_eligible_relation
        && strongest_strength >= OracleStrength::Strong.rank()
        && alignment.observes()
        && fallback_limits().is_none();
    // Resolve only the imported-name limit answered by this concrete
    // environment default, preserving every other static limitation.
    let environment = if no_behavior.sole_line_replacement
        && line_text.contains("environ")
        && static_limit
            .as_ref()
            .is_some_and(|limit| limit.evidence == IMPORTED_NAME_LIMIT_EVIDENCE)
        && fallback_limits().is_none()
    {
        owner_source.zip(old_line_text).and_then(|(source, old)| {
            let module = owners
                .iter()
                .find(|module| module.is_module_owner() && module.file == owner.file)?;
            super::environment_default::environment_default_reading(
                owner,
                &module.foreign_writes,
                source,
                line,
                old,
                line_text,
                &related_candidates,
            )
        })
    } else {
        None
    };
    let masked_environment = environment
        .as_ref()
        .filter(|reading| !reading.distinguishes);
    let uncredited_pin = none_pins.as_ref().filter(|pins| {
        matches!(family, ProbeFamily::Predicate)
            && !alignment.observes()
            && (pins.unresolved || pins.same_result.is_some())
    });
    let unread_return = || {
        format!(
            "An existing assertion checks whether `{}` returns None. Static analysis could not determine whether that call returns None on both versions of the predicate.",
            owner.name,
        )
    };
    // The return reader and the boundary reader answer different questions.
    // A computed return leaves the pin unresolved even if all the inputs are
    // known. Conversely a missing boundary without a value can hide an
    // unplaced call. In that case the existing limit must stand (#21964).
    let validator_gap = uncredited_pin.filter(|pins| {
        pins.validator_guard
            && strongest_strength >= OracleStrength::Strong.rank()
            && boundary_gap.as_ref().is_some_and(|gap| {
                gap.activation == BoundaryActivation::Missing && gap.discriminator.is_some()
            })
            && old_line_text.is_some_and(|old| {
                super::boundary::predicate_edit::moved_validator_input(
                    (line_text, old),
                    owner,
                    &related_candidates,
                    all_tests,
                )
            })
            && super::constant_arithmetic::owner_paths_enumerated(
                owner,
                owner_source,
                &related_candidates,
                (owners, all_tests),
            )
    });
    let static_limit = if annotation_read {
        Some(PythonStaticLimit {
            kind: StaticLimitKind::UnsupportedSyntax,
            evidence: format!(
                "static_limit unsupported_syntax: direct read of a changed annotation on `{}`",
                owner.name
            ),
            missing: format!(
                "A related test reads the changed annotation on `{}`. ripr cannot resolve its runtime value. Check whether the assertion distinguishes the old and new annotations.",
                owner.name
            ),
        })
    } else if imported_literal_gap || environment.is_some() {
        None
    } else {
        static_limit
            .or_else(|| {
                boundary
                    .as_ref()
                    .filter(|read| read.activation == BoundaryActivation::UnplacedSplat)
                    .map(|read| PythonStaticLimit {
                        kind: StaticLimitKind::UnsupportedSyntax,
                        evidence: format!("static_limit unsupported_syntax: {}", read.reason),
                        missing: read.reason.clone(),
                    })
            })
            .or_else(|| {
                (uncredited_pin.is_some_and(|pins| pins.unresolved) && validator_gap.is_none())
                    .then(|| PythonStaticLimit {
                        kind: StaticLimitKind::UnsupportedSyntax,
                        evidence: "static_limit unsupported_syntax: a direct None assertion observes the return, but the predicate path for its literal input could not be evaluated".to_string(),
                        missing: unread_return(),
                    })
            })
    };
    // An existing exact-list assertion cannot justify prescribing the same
    // assertion again when this bounded path cannot prove unequal values.
    let unproven_list_equality = !alignment.observes()
        && related.iter().any(|test| {
            test.oracle_strength == OracleStrength::Strong
                && test
                    .oracle
                    .as_deref()
                    .is_some_and(super::oracles::unittest_list::literal_text)
        })
        && !super::oracles::unittest_list::literal_change_discriminated(old_line_text, line_text);
    // Asked last, so every more specific limit keeps its name (#21313).
    let static_limit = static_limit.or_else(|| {
        (!has_oracle_eligible_relation
            && module_read.is_none()
            && !imported_literal_gap
            && environment.is_none())
        .then(|| {
            reached_through_caller_limit(owner, &related_candidates, &helper_callers).or_else(
                || {
                    let unrelated = related_candidates.is_empty();
                    unrelated
                        .then(|| reached_in_test_file_limit(owner))
                        .flatten()
                },
            )
        })
        .flatten()
    });

    // No test relates, and a test file leads here by name (#23080).
    let reached_by_name = related.is_empty()
        && static_limit
            .as_ref()
            .is_some_and(|limit| limit.kind == StaticLimitKind::PythonTransitiveReachUnresolved);

    // When the guard reader can name no input that reaches the line
    // (#20142), keep that refusal even for an inactive operand (#22311).
    // The assertion still gives only weak evidence for the operand.
    let operand_without_input = operand_gap.is_some()
        && guarded_arm_gap
            .as_ref()
            .is_some_and(|gap| gap.discriminator.is_empty());

    let (class, reach_state, observe_state, discriminate_state, mut missing) = if matches!(
        owner.conditional,
        ConditionalDefinition::Unestablished { .. } | ConditionalDefinition::MayBeMissing { .. }
    ) {
        // Related tests reach a name, not necessarily this definition of it.
        (
            ExposureClass::StaticUnknown,
            StageState::Unknown,
            StageState::Unknown,
            StageState::Unknown,
            Vec::new(),
        )
    } else if static_limit.is_some() {
        (
            ExposureClass::StaticUnknown,
            if module_constant.unresolved_string_read || reached_by_name {
                StageState::Unknown
            } else if related.is_empty() {
                StageState::No
            } else if has_oracle_eligible_relation {
                StageState::Yes
            } else {
                StageState::Weak
            },
            if module_constant.unresolved_string_read || reached_by_name {
                StageState::Unknown
            } else if related.is_empty() {
                StageState::No
            } else if has_oracle_eligible_relation {
                StageState::Yes
            } else {
                StageState::Weak
            },
            if module_constant.unresolved_string_read || reached_by_name {
                StageState::Unknown
            } else if related.is_empty() {
                StageState::No
            } else {
                StageState::Unknown
            },
            Vec::new(),
        )
    } else if related.is_empty() {
        (
            ExposureClass::NoStaticPath,
            StageState::No,
            StageState::No,
            StageState::No,
            vec![format!(
                "{NO_PYTHON_TEST_REFERENCE_PREFIX}{}; a test may still run it through a caller, class or fixture ripr does not trace. Check the existing tests before adding a pytest or unittest test that calls the changed owner.",
                owner.missing_test_reference()
            )],
        )
    } else if !has_oracle_eligible_relation
        && super::callee_patch::owner_patched_by_every_test(owner, &related_candidates)
    {
        // Every related test replaces the changed function itself, so none
        // runs the changed code: the tests reach its callers and reveal
        // nothing about the edit (#13632).
        (
            ExposureClass::ReachableUnrevealed,
            StageState::Weak,
            StageState::No,
            StageState::No,
            vec![format!(
                "Every related Python test replaces `{}` with a stand-in (patch or monkeypatch), so none of them runs the changed code; add a test that calls `{}` without patching it and asserts its result.",
                owner.name, owner.name
            )],
        )
    } else if let Some(reading) = module_read {
        (
            ExposureClass::WeaklyExposed,
            StageState::Yes,
            StageState::Weak,
            StageState::Weak,
            vec![format!(
                "Related Python test calls `{}` through `{}` and reads `{}`, whose return changes from {} to {}; its membership assertion accepts both values. Pin the intended return value.",
                reading.call, reading.reader, reading.constant, reading.old, reading.new
            )],
        )
    } else if !has_oracle_eligible_relation {
        // Every related test provably never runs (an unconditional skip, an
        // empty or refused parametrize table, a replacing later binding): the
        // repair is an active test, not a stronger assertion in a dead one.
        let never_run: Vec<(&str, &str)> = related_candidates
            .iter()
            .map_while(|candidate| {
                super::test_activation::never_runs(candidate.test)
                    .map(|control| (candidate.test.name.as_str(), control))
            })
            .collect();
        let others = never_run
            .iter()
            .map(|(test, _)| *test)
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            .saturating_sub(1);
        let missing = match never_run.as_slice() {
            [(test, control), ..] if never_run.len() == related_candidates.len() => {
                format!(
                    "Related test `{test}`{} never runs (`{control}`), so no test can notice this change to `{}`; {} an active pytest or unittest test with an exact-value assertion.",
                    if others == 0 {
                        String::new()
                    } else {
                        format!(" and {others} other related test(s)")
                    },
                    owner.name,
                    super::test_activation::how_to_run(control)
                )
            }
            // #18015: every related test reaches the owner only through a
            // same-module helper call chain. The link stays heuristic for
            // reach (the reach stage stays `Weak`), but the generic "name
            // proximity" text misstates it, so say what is known: no test
            // calls the owner and no assertion is graded through the chain.
            // A mixed set keeps the heuristic text. Cross-module-only sets
            // never get here (`cross_module_reach_limit`), and a cross-module
            // row beside a same-module one stays on the heuristic text.
            _ => match related_candidates.first() {
                Some(entry)
                    if related_candidates.iter().all(|candidate| {
                        candidate.relation == PythonRelationKind::HelperOwnerCall
                    }) =>
                {
                    format!(
                        "No related Python test calls `{}` directly; the related tests {} (for example `{}`), and ripr does not grade assertions through that chain (unsupported shape), so it cannot tell whether they notice this change; check those tests first, and add a direct pytest or unittest call to `{}` with an exact-value assertion only if none does.",
                        owner.name,
                        crate::domain::PYTHON_HELPER_ONLY_REACH_MARKER,
                        entry.test.name,
                        owner.name
                    )
                }
                _ => format!(
                    "Only heuristic Python test links were found for `{}`; verify the suggested test location or add a direct pytest or unittest call with an exact-value assertion.",
                    owner.name
                ),
            },
        };
        (
            ExposureClass::WeaklyExposed,
            StageState::Weak,
            StageState::Weak,
            StageState::Weak,
            vec![missing],
        )
    } else if let Some(reading) = &environment {
        if reading.distinguishes {
            (
                ExposureClass::Exposed,
                StageState::Yes,
                StageState::Yes,
                StageState::Yes,
                Vec::new(),
            )
        } else {
            (
                ExposureClass::WeaklyExposed,
                StageState::Yes,
                StageState::Yes,
                StageState::Weak,
                vec![format!(
                    "The related test sets environment key `{}` before checking the return. The supplied value hides the changed fallback. Check the return with the key absent.",
                    reading.key
                )],
            )
        }
    } else if let Some(credit) = log_evidence
        .as_ref()
        .filter(|evidence| evidence.verdict == PythonLogVerdict::Rejects)
    {
        // The test reads the formatted message of the changed logging call
        // (`<text> in caplog.text`), and static evaluation shows the edit
        // removes that text for every input it observes (#9546).
        (
            ExposureClass::Exposed,
            StageState::Yes,
            StageState::Yes,
            StageState::Yes,
            vec![format!(
                "Related Python test reaches `{}` and reads the logged text through `caplog`: {}.",
                owner.name, credit.reason
            )],
        )
    } else if strongest_strength >= OracleStrength::Strong.rank()
        && alignment.observes()
        && imported_literal_gap
    {
        (
            ExposureClass::WeaklyExposed,
            StageState::Yes,
            StageState::Yes,
            StageState::Weak,
            vec![format!(
                "A strong Python oracle reaches `{}`, but the changed integer literal feeds an imported call whose result the preview adapter does not evaluate, so static evidence cannot confirm the assertion notices the edit.",
                owner.name
            )],
        )
    } else if strongest_strength >= OracleStrength::Strong.rank()
        && alignment.observes()
        && loop_boundary_unknown
    {
        (
            ExposureClass::InfectionUnknown,
            StageState::Yes,
            StageState::Yes,
            StageState::Unknown,
            Vec::new(),
        )
    } else if strongest_strength >= OracleStrength::Strong.rank()
        && alignment.observes()
        && changed_default_not_overridden
        && default_keyword.is_none()
        && sole_element.is_none()
        && positional_only_gap.is_none()
        && forwarded_gap.is_none()
        && connective_gap.is_none()
        && operand_gap.is_none()
        && call_variant_gap.is_none()
        && boundary_gap.is_none()
        && compound_atom_downgrade.is_none()
        && inactive_term.is_none()
        && guarded_arm_gap.is_none()
        && message_pin_gap.is_none()
        && class_attr_gap.is_none()
        && self_container_gap.is_none()
        && unvaried_table.is_none()
        && band_gap.is_none()
    {
        (
            ExposureClass::Exposed,
            StageState::Yes,
            StageState::Yes,
            StageState::Yes,
            vec![if module_value
                .first()
                .is_some_and(|credit| module_constant.string_pin(credit.assertion).is_some())
            {
                format!(
                    "Related Python test reaches a string reader of `{}` with {} `{}` oracle. The evaluated comparison accepts exactly one of the old and new return values.",
                    owner.name,
                    indefinite_article(strongest_kind.as_str()),
                    strongest_kind.as_str()
                )
            } else {
                format!(
                    // #7752: the article follows the oracle-kind label ("an `exact_value`").
                    "Related Python test reaches `{}` with {} `{}` oracle. Static evidence suggests the changed behavior is observed under an exact-value check.",
                    owner.name,
                    indefinite_article(strongest_kind.as_str()),
                    strongest_kind.as_str()
                )
            }],
        )
    } else if strongest_strength >= OracleStrength::Strong.rank()
        && alignment.observes()
        && let Some(params) = &changed_default_override
    {
        // A strong oracle observes the owner's output, but every reaching call binds
        // the changed-default parameter(s), so the changed default is never
        // exercised. Fail closed to weakly_exposed and name the parameter(s) to test
        // by omission (#1289 trap 45).
        (
            ExposureClass::WeaklyExposed,
            StageState::Yes,
            StageState::Weak,
            StageState::Weak,
            vec![format!(
                "A strong Python oracle reaches `{}`, but every related call passes {} explicitly, so the changed default value is never exercised; static evidence cannot confirm the changed default is discriminated. Add a test that calls `{}` without {} to exercise the changed default.",
                owner.name,
                format_param_name_list(params),
                owner.name,
                format_param_name_list(params),
            )],
        )
    } else if strongest_strength >= OracleStrength::Strong.rank()
        && alignment.observes()
        && let Some(keyword) = &default_keyword
    {
        // The added keyword restates the callee's default (#16011): the call
        // binds the same value, so the strong oracle has nothing to tell apart.
        (
            ExposureClass::WeaklyExposed,
            StageState::Yes,
            StageState::Weak,
            StageState::Weak,
            vec![format!(
                "A strong Python oracle reaches `{}`, but the added argument `{}` equals the declared default of every workspace `{}` the call can reach, so the call binds the same value as before; static evidence does not credit an assertion for an edit with no value change. The calls differ only when unpacked keywords already hold that name.",
                owner.name, keyword.argument, keyword.callee,
            )],
        )
    } else if strongest_strength >= OracleStrength::Strong.rank()
        && alignment.observes()
        && let Some(list) = &sole_element
    {
        (
            ExposureClass::WeaklyExposed,
            StageState::Yes,
            StageState::Weak,
            StageState::Weak,
            vec![format!(
                "A strong Python oracle reaches `{}`, but `{list}[0]` and `{list}[-1]` read the same element where `len({list}) == 1`, so the line reads the same value as before; static evidence does not credit an assertion for an edit with no value change.",
                owner.name,
            )],
        )
    } else if strongest_strength >= OracleStrength::Strong.rank()
        && alignment.observes()
        && let Some(params) = &forwarded_gap
    {
        // No strong related call passes a dropped parameter, so the tests cannot
        // tell the owner's default from the callee's (#17976).
        (
            ExposureClass::WeaklyExposed,
            StageState::Yes,
            StageState::Weak,
            StageState::Weak,
            vec![format!(
                "A strong Python oracle reaches `{}`, but the edit stops forwarding {} and no related call passes {}, so a call that omits it behaves the same on the old and new line (unless, for a dropped argument, the owner's and the callee's defaults differ). Add a test that calls `{}` with {} set to a non-default value.",
                owner.name,
                format_param_name_list(params),
                if params.len() == 1 {
                    "it"
                } else {
                    "any of them"
                },
                owner.name,
                format_param_name_list(params),
            )],
        )
    } else if strongest_strength >= OracleStrength::Strong.rank()
        && alignment.observes()
        && let Some(params) = &positional_only_gap
    {
        // Only a call that passes a moved parameter by keyword runs
        // differently after a `/` marker edit (#16011).
        (
            ExposureClass::WeaklyExposed,
            StageState::Yes,
            StageState::Weak,
            StageState::Weak,
            vec![format!(
                "A strong Python oracle reaches `{}`, but the edit only changes which parameters are positional-only, and no related call passes {} by keyword; static evidence cannot confirm the changed signature is discriminated. Add a test that calls `{}` with {} by keyword.",
                owner.name,
                format_param_name_list(params),
                owner.name,
                format_param_name_list(params),
            )],
        )
    } else if strongest_strength >= OracleStrength::Strong.rank()
        && alignment.observes()
        && let Some(swap) = &connective_gap
    {
        // Every strong related call gives both operands the same truth
        // value, where `and` and `or` agree (#16203).
        connective_downgraded = true;
        (
            ExposureClass::WeaklyExposed,
            StageState::Yes,
            StageState::Weak,
            StageState::Weak,
            vec![format!(
                "A strong Python oracle reaches `{}`, but the edit only swaps `and`/`or` between `{}` and `{}`, and every strong related call makes both operands {}; the two connectives agree on those inputs, so static evidence cannot confirm the swap is discriminated. Add a test that calls `{}` with inputs where `{}` and `{}` differ.",
                owner.name,
                swap.left,
                swap.right,
                agreed_phrase(&swap.agreed),
                owner.name,
                swap.left,
                swap.right,
            )],
        )
    } else if strongest_strength >= OracleStrength::Strong.rank()
        && alignment.observes()
        && let Some(variant) = &call_variant_gap
    {
        // Every strong related call is read to pass an argument both
        // versions of the changed call treat alike (#16203); the message
        // claims only what was read, not what the suite would observe.
        call_variant_downgraded = true;
        (
            ExposureClass::WeaklyExposed,
            StageState::Yes,
            StageState::Weak,
            StageState::Weak,
            vec![format!(
                "A strong Python oracle reaches `{}`, but the edit only changes `{}` to `{}`, and no strong related call is seen to pass {}; whether these tests would notice the change is not established, so static evidence cannot confirm the change is discriminated. Add a test that calls `{}` with {}.",
                owner.name,
                variant.old_call,
                variant.new_call,
                variant.discriminator,
                owner.name,
                variant.discriminator,
            )],
        )
    } else if strongest_strength >= OracleStrength::Strong.rank()
        && alignment.observes()
        && compound_atom_downgrade.is_none()
        && boundary_gap
            .as_ref()
            .is_none_or(|gap| gap.discriminator.is_some())
        && !operand_without_input
        && let Some(gap) = &operand_gap
    {
        // No strong related call activates the edited `and`/`or` operand
        // (#18855, #18856). A call variant above names the input itself, so
        // it keeps its more specific advice. An atom on receiver state
        // (#18217) stays with the compound-atom arm below, which offers no
        // repair target for an operand no test input binds. So does a
        // boundary the rule below names no input for, such as a condition of
        // several comparisons (#13790): the repair start refuses on its reason.
        // An earlier exit can prevent the chain from running at all (#22311).
        // Keep the operand's verdict and whole discriminator. A mixed or
        // unreadable path only qualifies what would happen at the chain.
        let may_exit = owner_source.is_some_and(|source| {
            guard_activation::earlier_exit_may_intercept(
                owner,
                source,
                line,
                &related_candidates,
                &focus,
            )
        });
        let observed = guarded_arm_gap
            .as_ref()
            .filter(|guard| may_exit && !guard.chained_receiver)
            .map_or_else(|| gap.observed(may_exit), |guard| guard.reason.clone());
        let message = format!(
            "A strong Python oracle reaches `{}`, but the edit only touches the operand `{}`, and {observed}; static evidence cannot confirm the edit is discriminated. Add a test: {}.",
            owner.name,
            gap.operand,
            gap.discriminator(&owner.name),
        );
        inactive_operand = Some((gap, observed, may_exit));
        (
            ExposureClass::WeaklyExposed,
            StageState::Yes,
            StageState::Weak,
            StageState::Weak,
            vec![message],
        )
    } else if strongest_strength >= OracleStrength::Strong.rank()
        && (alignment.observes() || validator_gap.is_some())
        && let Some(gap) = boundary_gap.as_ref().filter(|gap| {
            // An unread boundary input names no discriminator; a message-pin
            // gap on the same edit (#18850: an argument call that raises
            // first) says more about why the oracle cannot observe it, so it
            // gives the reason instead (#18095).
            !(gap.activation == BoundaryActivation::UnreadInput
                && gap.discriminator.is_none()
                && message_pin_gap.is_some())
        })
    {
        // A strong oracle observes the owner's output, but no strong related
        // call is statically placed on the changed boundary. Unresolved calls
        // may still reach it at runtime.
        boundary_downgraded = true;
        (
            ExposureClass::WeaklyExposed,
            StageState::Yes,
            StageState::Yes,
            StageState::Weak,
            vec![if let Some(pins) = validator_gap
                && let Some(value) = &gap.discriminator
            {
                let note = pins
                    .same_result
                    .as_ref()
                    .filter(|_| !pins.unresolved)
                    .cloned()
                    .unwrap_or_else(unread_return);
                format!(
                    "{note} A strong check of the changed boundary `{value}` is missing. {}.",
                    gap.reason,
                )
            } else if gap.activation == BoundaryActivation::UnplacedOperand {
                // The first diagnostic belongs to the boundary producer. The
                // typed cap lets renderers repeat it without parsing it.
                gap.reason.clone()
            } else if no_behavior.wrapped_guard {
                let request = gap
                    .discriminator
                    .as_deref()
                    .map(|value| format!(" Check `{value}`."))
                    .unwrap_or_default();
                format!("{}.{request}", gap.reason)
            } else {
                format!(
                    "A strong Python oracle reaches `{}`, but static evidence does not place a related test input at the changed predicate boundary{}. {}.",
                    owner.name,
                    gap.discriminator
                        .as_deref()
                        .map(|value| format!(" `{value}`"))
                        .unwrap_or_default(),
                    gap.reason,
                )
            }],
        )
    } else if strongest_strength >= OracleStrength::Strong.rank()
        && alignment.observes()
        && boundary_gap.is_none()
        && let Some((activation, discriminator, reason)) = compound_atom_downgrade
    {
        // A changed atom inside a multi-atom condition on receiver state (#18217):
        // owner-result credit alone must not pretend activation when only the
        // call argument boundary was observed.
        boundary_downgraded = true;
        (
            ExposureClass::WeaklyExposed,
            StageState::Yes,
            StageState::Yes,
            StageState::Weak,
            vec![if activation == BoundaryActivation::UnplacedOperand {
                reason
            } else {
                format!(
                    "A strong Python oracle reaches `{}`, but static evidence does not place a related test input at the changed predicate boundary{}. {}.",
                    owner.name,
                    discriminator
                        .as_deref()
                        .map(|value| format!(" `{value}`"))
                        .unwrap_or_default(),
                    reason,
                )
            }],
        )
    } else if strongest_strength >= OracleStrength::Strong.rank()
        && alignment.observes()
        && let Some(gap) = guarded_arm_gap.as_ref()
    {
        // A strong oracle observes the owner's output, but every strong
        // related call provably fails the guarding arm's conditions, so the
        // changed line never executes under an observed input and the oracle
        // cannot discriminate a line it never runs (#7392).
        guarded_arm_downgraded = true;
        let loop_condition_gap = gap
            .reason
            .starts_with(super::loop_entry::LOOP_CONDITION_REASON);
        // A named element reads as code; the fallback is prose.
        let loop_check = if gap
            .discriminator
            .starts_with(super::loop_entry::LOOP_CONDITION_NO_ELEMENT)
        {
            gap.discriminator.clone()
        } else {
            format!("`{}`", gap.discriminator)
        };
        let message = if gap.passage_not_established() {
            format!(
                "A strong Python oracle reaches `{}`, but {}; whether any observed input runs the changed line is not established (observation_unverified).",
                owner.name, gap.reason,
            )
        } else if gap.way_in_not_named() {
            format!(
                "A strong Python oracle reaches `{}`, but {} (observation_unverified). ripr cannot name an input that runs it; check by hand whether one exists, and add a test with it if so.",
                owner.name, gap.reason,
            )
        } else if gap.chained_receiver {
            format!(
                "A strong Python oracle reaches `{}`, but every strong assertion reads its result only through a further method call, and that method does not return the edited state directly, so the edited value is not observed (observation_unverified). {}.",
                owner.name, gap.reason,
            )
        } else if gap.no_input_runs {
            format!(
                "A strong Python oracle reaches `{}`, but {}; no test input can run the changed line (observation_unverified).",
                owner.name, gap.reason,
            )
        } else if gap
            .reason
            .starts_with(super::added_condition::ADDED_CONDITION_REASON)
        {
            // The added header runs; what no input does is make it true.
            format!(
                "A strong Python oracle reaches `{}`, but {} (observation_unverified). Add a test input that satisfies the added condition.",
                owner.name, gap.reason,
            )
        } else if loop_condition_gap {
            // The changed header runs for every element; what no element
            // does is get another answer from it than before.
            format!(
                "A strong Python oracle reaches `{}`, but {}, so the loop takes the same path as before the change (observation_unverified). Add a test input that has {}.",
                owner.name, gap.reason, loop_check,
            )
        } else {
            format!(
                "A strong Python oracle reaches `{}`, but static evidence does not place a related test input inside the guarding arm `{}`; every observed input leaves the changed line unexecuted (observation_unverified). Add a test input that satisfies the guarding condition.",
                owner.name, gap.discriminator,
            )
        };
        // A route static evidence does not read may run the line, so the
        // plain "add an input" advice gives way to checking that test first.
        let message = match other_route.as_ref() {
            Some(route) if loop_condition_gap => {
                format!(
                    "A strong Python oracle reaches `{}`, but {}. Also, {route}, and static evidence does not read the inputs passed that way (observation_unverified). Check whether that test already has {loop_check} before adding one.",
                    owner.name, gap.reason,
                )
            }
            Some(route)
                if !gap.passage_not_established()
                    && !gap.chained_receiver
                    && !gap.no_input_runs =>
            {
                format!(
                    "A strong Python oracle reaches `{}`, but every direct test call leaves the changed line behind `{}` unexecuted. Also, {route}, and static evidence does not read the inputs passed that way (observation_unverified). Check whether that test runs the changed line before adding one.",
                    owner.name, gap.discriminator,
                )
            }
            _ => message,
        };
        (
            ExposureClass::WeaklyExposed,
            StageState::Yes,
            if operand_without_input {
                StageState::Weak
            } else {
                StageState::Yes
            },
            StageState::Weak,
            vec![message],
        )
    } else if strongest_strength >= OracleStrength::Strong.rank()
        && alignment.observes()
        && let Some(gap) = self_container_gap.as_ref()
    {
        // A strong oracle pins the method's result, but no related test
        // reads the container the changed line records into (#16010).
        self_container_downgraded = true;
        (
            ExposureClass::WeaklyExposed,
            StageState::Yes,
            StageState::Yes,
            StageState::Weak,
            vec![format!(
                "A strong Python oracle reaches `{}`, but {}. {}",
                owner.name, gap.reason, gap.advice,
            )],
        )
    } else if strongest_strength >= OracleStrength::Strong.rank()
        && alignment.observes()
        && let Some(gap) = class_attr_gap.as_ref()
    {
        // A strong oracle reaches the class, but no related assertion carries
        // a literal that tells the old attribute text from the new (#15294).
        class_attr_downgraded = true;
        (
            ExposureClass::WeaklyExposed,
            StageState::Yes,
            StageState::Yes,
            StageState::Weak,
            vec![format!(
                "A strong Python oracle reaches `{}`, but {}. {}",
                owner.name, gap.reason, gap.next_step,
            )],
        )
    } else if strongest_strength >= OracleStrength::Strong.rank()
        && alignment.observes()
        && let Some(gap) = message_pin_gap.as_ref()
    {
        // A strong error-variant oracle reaches the raise, but every message
        // pattern it pins matches the old and the new message alike, so the
        // assertion passes either way (#9185).
        message_pin_downgraded = true;
        (
            ExposureClass::WeaklyExposed,
            StageState::Yes,
            StageState::Yes,
            StageState::Weak,
            vec![format!(
                "A strong Python oracle reaches `{}`, but {}. {}",
                owner.name, gap.reason, gap.action,
            )],
        )
    } else if strongest_strength >= OracleStrength::Strong.rank()
        && alignment.observes()
        && let Some(term) = &inactive_term
    {
        term_downgraded = true;
        (
            ExposureClass::WeaklyExposed,
            StageState::Yes,
            StageState::Yes,
            StageState::Weak,
            vec![format!(
                "A strong Python oracle reaches `{}`, but {}. Add a test input where `{}`.",
                owner.name, term.reason, term.discriminator,
            )],
        )
    } else if strongest_strength >= OracleStrength::Strong.rank()
        && alignment.observes()
        && let Some(gap) = &unvaried_table
    {
        // A strong exact oracle observes the owner's output, but every
        // table-driven expected value comes from rows that never vary the
        // changed operand, so the assertion passes either way (#6651).
        table_downgraded = true;
        (
            ExposureClass::WeaklyExposed,
            StageState::Yes,
            StageState::Yes,
            StageState::Weak,
            vec![format!(
                "A strong Python oracle reaches `{}`, but {}; static evidence cannot confirm the changed operand is discriminated. {}",
                owner.name, gap.reason, gap.action,
            )],
        )
    } else if strongest_strength >= OracleStrength::Strong.rank()
        && alignment.observes()
        && let Some(gap) = &band_gap
    {
        band_downgraded = true;
        (
            ExposureClass::WeaklyExposed,
            StageState::Yes,
            StageState::Yes,
            StageState::Weak,
            vec![format!(
                "A strong Python oracle reaches `{}`, but {}. Tighten the `approx` tolerance or assert a value the edit moves outside it.",
                owner.name, gap.reason,
            )],
        )
    } else if strongest_strength >= OracleStrength::Strong.rank()
        && let Some(reason) = none_pins
            .as_ref()
            .and_then(|pins| pins.same_result.as_ref())
    {
        (
            ExposureClass::WeaklyExposed,
            StageState::Yes,
            StageState::Yes,
            StageState::Weak,
            vec![reason.clone()],
        )
    } else if strongest_strength >= OracleStrength::Strong.rank() {
        // A strong oracle reaches the owner, but its assertion observes a value
        // other than the changed owner's output, so static evidence cannot
        // confirm the changed behavior is discriminated. Fail closed to
        // weakly_exposed rather than crediting reach-plus-strong-oracle as
        // discrimination (which would degrade `exposed` back into coverage).
        (
            ExposureClass::WeaklyExposed,
            StageState::Yes,
            StageState::Weak,
            StageState::Weak,
            vec![if unproven_list_equality {
                format!(
                    "A strong Python list oracle reaches `{}`, but static evidence cannot establish that list equality discriminates this change. Review the old and new return values under Python equality; mixed scalar kinds and nonliteral returns remain outside this bounded evidence.",
                    owner.name
                )
            } else if changed_local_unread {
                // The changed store is replaced before anything reads it
                // (#18742), so another assertion on the same output cannot
                // tell the versions apart either (#19856 review).
                format!(
                    "A strong Python oracle reaches `{}`, but the changed value is replaced before `{}` reads it, so no assertion on its output can tell the two versions apart. Check whether the changed line still does anything, and remove it if not.",
                    owner.name, owner.name
                )
            } else if let Some(store) = &unread_store {
                store.missing_summary(&owner.name)
            } else if other_member_asserted && let Some(member) = &other_member {
                format!(
                    "A strong Python oracle reaches `{}`, but its assertion does not read `{}`, the part of the result the changed line stores. Add an assertion on `{}` of the result.",
                    owner.name, member.spelled, member.spelled
                )
            } else {
                output_not_observed_missing(owner)
            }],
        )
    } else {
        (
            ExposureClass::WeaklyExposed,
            StageState::Yes,
            StageState::Weak,
            StageState::Weak,
            vec![match &other_family_kind {
                // The line is an assignment, so say why its value assertions
                // do not count (#20284).
                Some(other_kind)
                    if focus.feeds_only_a_raise()
                        && strongest_strength <= OracleStrength::Unknown.rank() =>
                {
                    format!(
                        "Related Python test reaches `{}`, but the changed value leaves it only in a raised exception, and no related assertion is confirmed to pin it there (strongest: `{}`); add an assertion on the caught exception that fails with the old value, such as its exact message.",
                        owner.name,
                        other_kind.as_str()
                    )
                }
                Some(other_kind) if strongest_strength <= OracleStrength::Unknown.rank() => {
                    python_no_family_relevant_missing_summary(
                        owner,
                        focus.observed_family(),
                        other_kind,
                    )
                }
                _ => python_weak_missing_summary(owner, focus.observed_family(), &strongest_kind),
            }],
        )
    };
    let missing_branch = if class == ExposureClass::WeaklyExposed
        && !focus.feeds_only_a_raise()
        && static_limit.is_none()
        && let Some(old) = old_line_text
        && (family == ProbeFamily::ErrorPath
            || (family == ProbeFamily::ReturnValue && call_variant_downgraded))
    {
        owner_source.and_then(|source| {
            guard_activation::missing_branch_input(
                owner,
                source,
                line,
                (old, line_text),
                call_variant_gap
                    .as_ref()
                    .filter(|_| call_variant_downgraded),
                &related_candidates,
                (owners, all_tests),
            )
        })
    } else {
        None
    };
    if let Some(branch) = &missing_branch {
        missing = vec![branch.reason.clone()];
    } else if class == ExposureClass::WeaklyExposed
        && static_limit.is_none()
        && family == ProbeFamily::ErrorPath
        && let Some(reason) = old_line_text
            .and_then(|old| except_clause::changed_types_missing(&owner.name, old, line_text))
    {
        missing = vec![reason];
    }
    if let Some(limit) = &static_limit {
        missing.push(limit.missing.clone());
    }

    // Surface the sink alignment only where the classifier actually consulted a
    // strong oracle: the `exposed` branch and the strong-but-orthogonal
    // `weakly_exposed` branch. No-static-path, static-limit, heuristic-only, and
    // weak-oracle findings never computed owner alignment, so they read
    // `unknown` (the `changed_sink` of the changed line is still retained).
    let surfaced_alignment =
        if boundary_downgraded && validator_gap.is_some_and(|pins| pins.unresolved) {
            // This assertion checks the right owner, but its result is unknown.
            // Do not use the delegatable fallback for a missing strong oracle.
            SinkAlignment {
                alignment_reason: "unresolved_none_result".to_string(),
                ..SinkAlignment::unknown(alignment.changed_sink.clone())
            }
        } else if matches!(class, ExposureClass::Exposed)
            || (matches!(class, ExposureClass::WeaklyExposed)
                && static_limit.is_none()
                && has_oracle_eligible_relation
                && strongest_strength >= OracleStrength::Strong.rank())
        {
            alignment
        } else {
            SinkAlignment::unknown(alignment.changed_sink.clone())
        };
    // Resolve an exact-value tie using this row's own credit (#6910).
    // Only the text can change: kind, strength and shape already agree,
    // and the classifier has finished deciding class and stages.
    if matches!(family, ProbeFamily::Predicate | ProbeFamily::ReturnValue)
        && surfaced_alignment.observes()
    {
        for (row, state) in related.iter_mut().zip(&row_alignments) {
            if let Some(winner) = &state.exact_tie_winner {
                row.oracle = Some(winner.clone());
                selection_moved = true;
            }
        }
    }
    // Repair delegation stays fail-closed under family selection (#5572,
    // RIPR-SPEC-0224): a weakly exposed finding with a row that has no
    // family-relevant assertion, or whose row now shows a different assertion
    // than the strength-only pick, gets a reason the gap ledger never
    // delegates. `oracle_alignment` keeps what the selected assertions show.
    let family_selection_superseded = if matches!(class, ExposureClass::WeaklyExposed)
        && (other_family_kind.is_some() || selection_moved)
    {
        let strength_only_related = related_tests_for_candidates(&related_candidates, None);
        let strength_only = classify_sink_alignment_prepared(
            owner,
            &strength_only_related,
            alignment_prep,
            line_facts,
            AlignmentSite {
                literal_pair: literal_pair.as_ref(),
                result_selectors: result_selectors.as_deref(),
                other_member: other_member.as_ref(),
                none_pins: None,
                module_globals: &module_globals,
                feeds_return,
                unreturned_field_store,
                self_returned_fields,
                owner_source,
                fields_apart: fields_apart.as_ref(),
                unread_store: unread_store.is_some(),
                unread_members: &unread_members,
            },
            SinkAlignmentChange {
                line_text,
                old_line_text,
                membership_pins: &membership_pins,
            },
        );
        let reason = strength_only.alignment_reason;
        if reason == "no_strong_oracle"
            || matches!(
                reason.as_str(),
                "no_family_relevant_assertion" | "other_behavior_assertion_passed_over"
            )
        {
            None
        } else {
            Some(reason)
        }
    } else {
        None
    };
    let surfaced_alignment = if !matches!(class, ExposureClass::WeaklyExposed) {
        surfaced_alignment
    } else if other_family_kind.is_some() {
        surfaced_alignment.with_family_selection_reason(
            "no_family_relevant_assertion",
            family_selection_superseded.clone(),
        )
    } else if selection_moved {
        surfaced_alignment.with_family_selection_reason(
            "other_behavior_assertion_passed_over",
            family_selection_superseded,
        )
    } else {
        surfaced_alignment
    };

    let id_path: String = file
        .display()
        .to_string()
        .chars()
        .map(|c| if c == '/' || c == '\\' { '_' } else { c })
        .collect();
    let canonical_gap = (static_limit.is_none() && !imported_literal_gap)
        .then(|| canonical_python_gap_for(file, owner, &family, line_text));
    let owner_id = owner.symbol_id();
    let normalized = normalize_python_expression(line_text);
    let mut probe_id = fingerprint_probe_id(
        "probe",
        &id_path,
        "python_preview",
        owner_id.0.as_str(),
        &normalized,
        1,
    );
    let marker = if normalized.starts_with("\0python-literal-v1\0") {
        Some("v1-")
    } else if normalized.starts_with("\0python-uncertain-v1\0") {
        Some("v1u-")
    } else {
        None
    };
    if let (Some(marker), Some(separator)) = (marker, probe_id.0.rfind(':')) {
        probe_id.0.insert_str(separator + 1, marker);
    }
    let probe = Probe {
        before_condition: None,
        id: probe_id,
        location: SourceLocation::new(file.to_string_lossy().as_ref(), line, 1),
        owner: Some(owner.symbol_id()),
        family: family.clone(),
        delta: delta.clone(),
        before: None,
        after: Some(line_text.to_string()),
        expression: line_text.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };

    let related_count = related.len();
    let unbound_dunder_reach = related_count == 0
        && static_limit
            .as_ref()
            .is_some_and(super::static_limits::is_implicit_dunder_dispatch_limit);
    let generated_machine_reach = related_count == 0
        && static_limit
            .as_ref()
            .is_some_and(super::static_limits::is_generated_state_machine_limit);
    let caller_walk_reach = related_count == 0
        && static_limit
            .as_ref()
            .is_some_and(super::static_limits::is_caller_chain_cut_limit);
    let module_import_reach = related_count == 0
        && static_limit
            .as_ref()
            .is_some_and(super::static_limits::is_module_import_use_limit);
    let reach_not_established =
        unbound_dunder_reach || generated_machine_reach || caller_walk_reach || module_import_reach;
    let reach_state = if reach_not_established {
        StageState::Unknown
    } else {
        reach_state
    };
    let doctest_reach = related_count == 0
        && static_limit
            .as_ref()
            .is_some_and(super::doctest_tests::is_examples_run_elsewhere_limit);
    let reach_state = if doctest_reach {
        StageState::Unknown
    } else {
        reach_state
    };
    let reach_summary = if doctest_reach {
        format!(
            "The docstring examples of `{}` may run as doctests; ripr does not read which ones do, so test reach is not established.",
            owner.name
        )
    } else if generated_machine_reach {
        format!(
            "`{}` is called by a generated Hypothesis state-machine test whose rules the preview adapter does not analyze; test reach is not established.",
            owner.name
        )
    } else if caller_walk_reach {
        format!(
            "ripr related no test to `{}` or to any caller it followed, but a caller it did not follow may lead a test here; test reach is not established.",
            owner.name
        )
    } else if module_import_reach {
        "A Python test uses a name of this module, whose import runs the changed line; the preview adapter does not follow the value to the test.".to_string()
    } else if unbound_dunder_reach {
        format!(
            "`{}` may be reached through a dunder method Python invokes by syntax; the preview adapter cannot bind a test instance to its class, so test reach is not established.",
            owner.name
        )
    } else if module_constant.unresolved_string_read {
        "The preview adapter could not resolve the module string's consumer path.".to_string()
    } else if related_count == 0 {
        format!("0 related Python test(s) found for owner `{}`", owner.name)
    } else if has_oracle_eligible_relation {
        format!(
            "{} related Python test(s) found for owner `{}`",
            related_count, owner.name
        )
    } else {
        format!(
            "{} heuristic Python test link(s) found for owner `{}`; relation is uncertain",
            related_count, owner.name
        )
    };
    let handed_object_reach = related_count == 0
        && static_limit
            .as_ref()
            .is_some_and(super::handed_object::is_handed_object_limit);
    let (reach_state, reach_summary) = if handed_object_reach {
        let summary = format!(
            "A test hands an object of the class of `{}` to other code; the preview adapter does not follow it to the method, so test reach is not established.",
            owner.name
        );
        (StageState::Unknown, summary)
    } else {
        (reach_state, reach_summary)
    };
    let reach = StageEvidence::new(reach_state, Confidence::Low, &reach_summary);
    let infect = StageEvidence::new(
        if static_limit.is_some() || matches!(class, ExposureClass::InfectionUnknown) {
            StageState::Unknown
        } else if missing_branch.is_some()
            || boundary_downgraded
            || connective_downgraded
            || inactive_operand.is_some()
            || call_variant_downgraded
            || term_downgraded
            || guarded_arm_downgraded
            || table_downgraded
            || band_downgraded
            || imported_literal_gap
            || masked_environment.is_some()
        {
            StageState::Weak
        } else {
            StageState::Yes
        },
        Confidence::Low,
        if let Some(limit) = &static_limit {
            format!(
                "Static limit `{}` prevents a safe Python infection claim.",
                limit.kind.as_str()
            )
        } else if let Some(branch) = &missing_branch {
            branch.reason.clone()
        } else if matches!(class, ExposureClass::InfectionUnknown) {
            "Static evidence cannot determine whether the loop comparison reached its changed equality boundary.".to_string()
        } else if boundary_downgraded && no_behavior.wrapped_guard {
            "The tests do not establish both a call at the bound and one that skips the old body."
                .to_string()
        } else if boundary_downgraded {
            if boundary_gap
                .as_ref()
                .is_some_and(|gap| gap.discriminator.is_none())
            {
                "Related tests reach the changed predicate, but static evidence does not place a strong related test input at the changed boundary.".to_string()
            } else {
                "Related tests reach the changed predicate, but no strong related test call places an input at the changed boundary.".to_string()
            }
        } else if connective_downgraded {
            "Related tests reach the changed condition, but every strong related test call gives both operands the same truth value, where `and` and `or` agree.".to_string()
        } else if let Some((_, _, may_exit)) = &inactive_operand {
            let reached = if *may_exit { "owner" } else { "condition" };
            format!(
                "Related tests reach the changed {reached}, but no strong related test call activates the edited `and`/`or` operand."
            )
        } else if let Some(variant) = call_variant_gap
            .as_ref()
            .filter(|_| call_variant_downgraded)
        {
            format!(
                "Related tests reach the changed call, but no strong related test call is seen to pass {}, so whether `{}` and `{}` return different values there is not established.",
                variant.discriminator, variant.old_call, variant.new_call
            )
        } else if guarded_arm_downgraded
            && guarded_arm_gap
                .as_ref()
                .is_some_and(|gap| gap.chained_receiver)
        {
            "Related tests reach the changed owner, but every strong assertion reads its result only through a further method call that does not return the edited state.".to_string()
        } else if guarded_arm_downgraded
            && guarded_arm_gap
                .as_ref()
                .is_some_and(|gap| gap.no_input_runs && gap.discriminator.is_empty())
        {
            "Related tests reach the changed owner, but it is left before the changed line on every input.".to_string()
        } else if guarded_arm_downgraded
            && guarded_arm_gap
                .as_ref()
                .is_some_and(|gap| gap.no_input_runs)
        {
            "Related tests reach the changed owner, but the changed line sits in a clause that runs under no input.".to_string()
        } else if guarded_arm_downgraded
            && guarded_arm_gap.as_ref().is_some_and(|gap| {
                gap.reason
                    .starts_with(super::added_condition::ADDED_CONDITION_REASON)
            })
        {
            "Related tests reach the added condition, but no strong related test call makes it true, so only one of its outcomes is observed.".to_string()
        } else if guarded_arm_downgraded
            && guarded_arm_gap.as_ref().is_some_and(|gap| {
                gap.reason
                    .starts_with(super::loop_entry::LOOP_CONDITION_REASON)
            })
        {
            if other_route.is_some() {
                "Related tests reach the changed condition, but every element a direct strong related test call passes gets the same answer from it as before the change; another test may pass elements that are not read.".to_string()
            } else {
                "Related tests reach the changed condition, but every element a strong related test call passes gets the same answer from it as before the change, so the loop takes the same path.".to_string()
            }
        } else if guarded_arm_downgraded
            && guarded_arm_gap
                .as_ref()
                .is_some_and(|gap| gap.passage_not_established())
        {
            "Related tests reach the changed owner, but no strong related test input is shown to get past an earlier exit.".to_string()
        } else if guarded_arm_downgraded && other_route.is_some() {
            format!(
                "Every direct call of the changed owner in a strong related test fails the guarding arm{}; another test may run the changed line with inputs that are not read.",
                if guarded_arm_gap
                    .as_ref()
                    .is_some_and(|gap| gap.some_call_raises)
                {
                    " or raises above it"
                } else {
                    ""
                }
            )
        } else if guarded_arm_downgraded
            && guarded_arm_gap
                .as_ref()
                .is_some_and(|gap| gap.some_call_raises)
        {
            "Related tests reach the changed owner, but every strong related test call provably fails the guarding arm or raises above it, so the changed line never executes under an observed input.".to_string()
        } else if guarded_arm_downgraded {
            "Related tests reach the changed owner, but every strong related test call provably fails the guarding arm, so the changed line never executes under an observed input.".to_string()
        } else if term_downgraded {
            inactive_term
                .as_ref()
                .map(|term| term.infection.clone())
                .unwrap_or_default()
        } else if let Some(reading) = masked_environment {
            format!(
                "The related test sets environment key `{}` before the call, so the edited fallback is not used.",
                reading.key
            )
        } else if imported_literal_gap {
            "Related tests reach the changed line, but its integer literal feeds an imported call the adapter does not evaluate.".to_string()
        } else if band_downgraded {
            "Related tests reach the changed return, but the asserted `approx` band admits both the old and the new result.".to_string()
        } else if table_downgraded {
            format!(
                "Related tests reach the changed operand, but {}.",
                unvaried_table
                    .as_ref()
                    .map(|gap| gap.reason.as_str())
                    .unwrap_or("table rows do not vary the changed operand")
            )
        } else {
            python_infection_evidence(&family, line_text).summary
        },
    );
    let propagate = if module_string_sink.is_some() && static_limit.is_none() {
        StageEvidence::new(
            StageState::Yes,
            Confidence::Low,
            "The resolved module reader returns different strings before and after the edit.",
        )
    } else {
        python_propagation_evidence(&family, line_text, static_limit.as_ref())
    };
    let flow_sink = (static_limit.is_none() && !imported_literal_gap)
        .then(|| {
            module_string_sink
                .cloned()
                .or_else(|| python_flow_sink_for(&family, owner, line, line_text))
        })
        .flatten();
    // #17344: an uncredited `assertFalse(owner(x))` / `assert not owner(x)`
    // whose call already sits on the changed boundary may catch the edit, so
    // naming a missing discriminator or a repair target would send the user
    // to write a test the suite already has. The verdict stays weak (the
    // assertion is still unread as a pin); the repair is withheld and the
    // call is disclosed instead.
    let uncredited_boundary_assertion = (static_limit.is_none()
        && !no_behavior.abstain_boundary_readers()
        && matches!(class, ExposureClass::WeaklyExposed)
        && matches!(family, ProbeFamily::Predicate))
    .then(|| {
        let read = |candidates: &[PythonRelatedCandidate<'_>]| {
            super::uncredited_bool_boundary::uncredited_bool_assertion_at_boundary(
                line_text,
                old_line_text,
                owner,
                owner_source,
                candidates,
                &focus,
                no_behavior.added_code(line),
            )
        };
        let direct = read(&related_candidates);
        if direct.is_some() || !no_behavior.wrapped_guard {
            return direct;
        }
        // A strong assertion through a pure forwarder can supply the
        // other input. Apply the boundary reader's route checks to the
        // advice too, leaving the weak verdict and its tests alone.
        let forwarded = super::caller_rows::forwarded_caller_candidates(
            owner,
            owners,
            all_tests,
            owner_source?,
            &focus,
        );
        super::forwarder_rows::read_with_forwarded(
            direct,
            &related_candidates,
            forwarded,
            read,
            Option::is_none,
            forwarded_tell_nothing,
        )
    })
    .flatten();
    // #17435: an uncredited `assertNotIn(owner(..), cache)` / `assert owner(..)
    // in seen` compares the owner's whole returned value against a
    // collection, so it may already catch a return-value edit. Same handling
    // as the boundary case: the verdict stays, the repair is withheld and the
    // assertion is disclosed.
    // A test whose calls all skip the changed line checks nothing there, so
    // the input that reaches the line is what is missing (#21981).
    let mut uncredited_membership_assertion = None;
    let mut membership_arm_gap = None;
    if uncredited_boundary_assertion.is_none()
        && static_limit.is_none()
        && matches!(class, ExposureClass::WeaklyExposed)
        && matches!(family, ProbeFamily::ReturnValue)
    {
        for (candidate, assertion) in super::uncredited_membership::uncredited_membership_assertions(
            owner,
            &related_candidates,
        ) {
            let gap = owner_source.and_then(|source| {
                guard_activation::one_test_guarded_arm_gap(owner, source, line, candidate, &focus)
            });
            if gap.is_none() {
                uncredited_membership_assertion = Some((candidate.test.name.clone(), assertion));
                membership_arm_gap = None;
                break;
            }
            membership_arm_gap = membership_arm_gap.or(gap);
        }
    }
    if let Some(gap) = &membership_arm_gap {
        missing.clear();
        // No input is named where none runs the line (#20142).
        let advice = if gap.no_input_runs {
            String::new()
        } else {
            format!(
                " Add a test input that satisfies `{}` and assert the exact result.",
                gap.discriminator
            )
        };
        missing.push(format!(
            "No related test call runs the changed line in `{}`: {}.{advice}",
            owner.name, gap.reason
        ));
    }
    let repair_withheld_by_existing_assertion =
        uncredited_boundary_assertion.is_some() || uncredited_membership_assertion.is_some();
    if let Some((test_name, assertion)) = &uncredited_membership_assertion {
        missing.clear();
        missing.push(format!(
            "`{test_name}` already checks the result of `{}` against a collection in `{assertion}`, but static evidence does not read that membership check as an exact check. Run that test against the change before adding another one.",
            owner.name
        ));
    }
    let checked_input = if no_behavior.wrapped_guard {
        "at one of the two inputs this condition needs"
    } else {
        "on the changed boundary"
    };
    if let Some((test_name, assertion)) = &uncredited_boundary_assertion {
        // Replace the generic "add or strengthen an assertion" advice: the
        // suite may already hold that assertion.
        missing.clear();
        missing.push(format!(
            "`{test_name}` already calls `{}` {checked_input} in `{assertion}`, but static evidence does not read that assertion as an exact check. Run that test against the change before adding another one.",
            owner.name
        ));
    }
    let missing_discriminators = if static_limit.is_none()
        && matches!(class, ExposureClass::WeaklyExposed)
        && has_oracle_eligible_relation
        && !unproven_list_equality
        && !imported_literal_gap
        && !repair_withheld_by_existing_assertion
    {
        if let Some(reading) = masked_environment {
            vec![MissingDiscriminatorFact {
                value: format!("environment key `{}` absent", reading.key),
                reason: "Setting the key supplies the same value on both versions. Removing it exercises the changed fallback.".to_string(),
                flow_sink: flow_sink.clone(),
                shape: DiscriminatorShape::Other,
                drafted_boundary: None,
            }]
        } else if let Some(branch) = &missing_branch {
            let mut facts = vec![MissingDiscriminatorFact {
                value: branch.input.clone(),
                reason: branch.reason.clone(),
                flow_sink: flow_sink.clone(),
                shape: DiscriminatorShape::Other,
                drafted_boundary: None,
            }];
            if family == ProbeFamily::ErrorPath {
                facts.extend(python_missing_discriminators(
                    &family,
                    line,
                    line_text,
                    old_line_text,
                    owner,
                    flow_sink.as_ref(),
                ));
            }
            facts
        } else if let Some(gap) = &membership_arm_gap {
            Some(gap)
                .filter(|gap| !gap.no_input_runs)
                .map(|gap| {
                    MissingDiscriminatorFact::equality_spelled(
                        gap.discriminator.clone(),
                        gap.reason.clone(),
                        flow_sink.clone(),
                    )
                })
                .into_iter()
                .collect()
        } else if let Some(reading) = module_read {
            vec![MissingDiscriminatorFact {
                value: format!("{} == {}", reading.call, reading.new),
                reason: format!(
                    "the selected reader returns {} before and {} after the edit, while `{}` accepts both",
                    reading.old, reading.new, reading.assertion.text
                ),
                flow_sink: Some(reading.sink.clone()),
                shape: DiscriminatorShape::Other,
                drafted_boundary: None,
            }]
        } else if boundary_downgraded || missing_alternative {
            // The boundary downgrade names the equality that would activate the
            // changed predicate, with the reason listing the operand values the
            // strong related calls actually bind. For a changed `case a | b`
            // alternative the reason names the match subject, the discriminator
            // is the missing value, and the observed list is empty.
            boundary_gap_for_missing
                .and_then(|gap| {
                    gap.discriminator
                        .as_ref()
                        .map(|value| MissingDiscriminatorFact {
                            value: value.clone(),
                            reason: gap.reason.clone(),
                            flow_sink: flow_sink.clone(),
                            // An inserted strict guard can name its condition
                            // (`a < b`), which is no equality (#21929).
                            shape: if no_behavior.inserted_guard && value.contains(['<', '>']) {
                                DiscriminatorShape::Other
                            } else {
                                DiscriminatorShape::Boundary
                            },
                            drafted_boundary: None,
                        })
                })
                .into_iter()
                .collect()
        } else if let Some(gap) = property_gap_note.as_ref() {
            // #15490: a weak oracle reads the property of instances no test
            // constructs with the altered member; the finding still names it.
            gap.discriminator
                .as_ref()
                .map(|value| MissingDiscriminatorFact {
                    value: value.clone(),
                    reason: gap.reason.clone(),
                    flow_sink: flow_sink.clone(),
                    shape: DiscriminatorShape::Boundary,
                    drafted_boundary: None,
                })
                .into_iter()
                .collect()
        } else if guarded_arm_downgraded {
            // The guarded-arm downgrade names the guarding condition a call
            // input would need to satisfy, with the reason listing the values
            // the strong related calls actually bind.
            guarded_arm_gap
                .as_ref()
                .filter(|_| other_route.is_none())
                // No input is invented where none can be named (#20142).
                .filter(|gap| !gap.discriminator.is_empty())
                .map(|gap| {
                    MissingDiscriminatorFact::equality_spelled(
                        gap.discriminator.clone(),
                        gap.reason.clone(),
                        flow_sink.clone(),
                    )
                })
                .into_iter()
                .collect()
        } else if self_container_downgraded {
            self_container_gap
                .as_ref()
                .map(|gap| {
                    MissingDiscriminatorFact::equality_spelled(
                        gap.discriminator.clone(),
                        gap.reason.clone(),
                        flow_sink.clone(),
                    )
                })
                .into_iter()
                .collect()
        } else if class_attr_downgraded {
            class_attr_gap
                .as_ref()
                .map(|gap| {
                    MissingDiscriminatorFact::equality_spelled(
                        gap.discriminator.clone(),
                        gap.reason.clone(),
                        flow_sink.clone(),
                    )
                })
                .into_iter()
                .collect()
        } else if message_pin_downgraded {
            // The message-pin downgrade names the changed message a
            // distinguishing pattern must reject the old text for.
            message_pin_gap
                .as_ref()
                .map(|gap| {
                    MissingDiscriminatorFact::equality_spelled(
                        gap.discriminator.clone(),
                        gap.reason.clone(),
                        flow_sink.clone(),
                    )
                })
                .into_iter()
                .collect()
        } else if term_downgraded {
            inactive_term
                .as_ref()
                .map(|term| {
                    MissingDiscriminatorFact::equality_spelled(
                        term.discriminator.clone(),
                        term.reason.clone(),
                        flow_sink.clone(),
                    )
                })
                .into_iter()
                .collect()
        } else if band_downgraded {
            band_gap
                .as_ref()
                .map(|gap| {
                    MissingDiscriminatorFact::equality_spelled(
                        gap.discriminator.clone(),
                        gap.reason.clone(),
                        flow_sink.clone(),
                    )
                })
                .into_iter()
                .collect()
        } else if table_downgraded {
            unvaried_table
                .as_ref()
                .map(|gap| {
                    MissingDiscriminatorFact::equality_spelled(
                        gap.discriminator.clone(),
                        gap.reason.clone(),
                        flow_sink.clone(),
                    )
                })
                .into_iter()
                .collect()
        } else if (default_keyword.is_some() || sole_element.is_some())
            && changed_default_override.is_none()
        {
            // Neither edit has a value for a test input to discriminate.
            Vec::new()
        } else if let Some(params) = forwarded_gap
            .as_ref()
            .filter(|_| changed_default_override.is_none())
        {
            vec![MissingDiscriminatorFact {
                value: format!(
                    "call `{}` with {} set to a non-default value",
                    owner.name,
                    format_param_name_list(params)
                ),
                reason: format!(
                    "the change at line {line} stops forwarding {}, and no related call passes it",
                    format_param_name_list(params)
                ),
                flow_sink: flow_sink.clone(),
                shape: DiscriminatorShape::Other,
                drafted_boundary: None,
            }]
        } else if let Some(params) = positional_only_gap
            .as_ref()
            .filter(|_| changed_default_override.is_none())
        {
            vec![MissingDiscriminatorFact {
                value: format!(
                    "call `{}` with {} by keyword",
                    owner.name,
                    format_param_name_list(params)
                ),
                reason: format!(
                    "the change at line {line} only moves the positional-only marker, and no related call passes {} by keyword",
                    format_param_name_list(params)
                ),
                flow_sink: flow_sink.clone(),
                shape: DiscriminatorShape::Other,
                drafted_boundary: None,
            }]
        } else if let Some((gap, observed, _)) = inactive_operand
            && changed_default_override.is_none()
        {
            vec![MissingDiscriminatorFact {
                value: gap.discriminator(&owner.name),
                reason: format!(
                    "the change at line {line} only touches the operand `{}`, and {observed}",
                    gap.operand
                ),
                flow_sink: flow_sink.clone(),
                shape: DiscriminatorShape::Other,
                drafted_boundary: None,
            }]
        } else if let Some(swap) = connective_gap
            .as_ref()
            .filter(|_| changed_default_override.is_none())
        {
            vec![MissingDiscriminatorFact {
                value: format!(
                    "call `{}` with inputs where `{}` and `{}` differ",
                    owner.name, swap.left, swap.right
                ),
                reason: format!(
                    "the change at line {line} only swaps `and`/`or`, and every related call makes both operands {}",
                    agreed_phrase(&swap.agreed)
                ),
                flow_sink: flow_sink.clone(),
                shape: DiscriminatorShape::Other,
                drafted_boundary: None,
            }]
        } else if let Some(variant) = call_variant_gap
            .as_ref()
            .filter(|_| changed_default_override.is_none())
        {
            vec![MissingDiscriminatorFact {
                value: format!("call `{}` with {}", owner.name, variant.discriminator),
                reason: format!(
                    "the change at line {line} only changes `{}` to `{}`, and no related call is seen to pass {}; whether the current tests would notice the change is not established",
                    variant.old_call, variant.new_call, variant.discriminator
                ),
                flow_sink: flow_sink.clone(),
                shape: DiscriminatorShape::Other,
                drafted_boundary: None,
            }]
        } else if let Some(params) = &changed_default_override {
            // The override downgrade names a specific, actionable missing
            // discriminator — "call the owner WITHOUT the changed-default
            // parameter(s)" — that the generic `python_missing_discriminators`
            // cannot derive for a `def` header (no comparison operator to read).
            // Populate it directly so the structured field (repair card,
            // recommended_next_step) carries the omission guidance, not just the
            // top-level `missing` string.
            vec![MissingDiscriminatorFact {
                value: format!(
                    "call `{}` without {}",
                    owner.name,
                    format_param_name_list(params)
                ),
                reason: format!(
                    "changed default parameter(s) {} at line {line} are always explicitly bound, so the default is never exercised",
                    format_param_name_list(params)
                ),
                flow_sink: flow_sink.clone(),
                shape: DiscriminatorShape::Other,
                drafted_boundary: None,
            }]
        } else if let Some(fact) = python_multiline_return_dict_entry_discriminator(
            line,
            line_text,
            no_behavior.brackets.span,
            owner_source,
            owner,
            flow_sink.as_ref(),
        ) {
            vec![fact]
        } else if let Some(fact) = matches!(focus.observed_family(), ProbeFamily::ErrorPath)
            .then(|| {
                python_raised_message_discriminator(
                    line,
                    line_text,
                    old_line_text,
                    owner_source,
                    flow_sink.as_ref(),
                )
            })
            .flatten()
        {
            vec![fact]
        } else if focus.feeds_only_a_raise() {
            // The line's own shape would name a returned value, a call effect
            // or a boundary; `missing` already asks for the exception (#20284).
            Vec::new()
        } else if let Some(asked) = owner_source
            .filter(|_| {
                (no_behavior.inserted_guard || no_behavior.wrapped_guard)
                    && matches!(family, ProbeFamily::Predicate)
            })
            .and_then(|source| {
                super::boundary::inserted_guard::asked_input(
                    line,
                    no_behavior.wrapped_guard,
                    source,
                    owner,
                    &related_candidates,
                )
            })
        {
            // A strict new arm needs an entering call. A wrapped inclusive
            // guard needs both the bound and a call that skips the body.
            let ask = |asked: String| {
                let reason = if no_behavior.wrapped_guard {
                    format!(
                        "The new condition at line {line} runs the old body at equality. Check the bound and an input that skips the body"
                    )
                } else {
                    format!(
                        "changed predicate at line {line} is a guard this change adds; a test needs an input that enters it"
                    )
                };
                MissingDiscriminatorFact::equality_spelled(asked, reason, flow_sink.clone())
            };
            Some(asked)
                .filter(|asked| !asked.is_empty())
                .map(ask)
                .into_iter()
                .collect()
        } else {
            python_missing_discriminators(
                &family,
                line,
                line_text,
                old_line_text,
                owner,
                flow_sink.as_ref(),
            )
        }
    } else {
        Vec::new()
    };
    let observe = StageEvidence::new(
        observe_state,
        Confidence::Low,
        match &other_family_kind {
            Some(other_kind) if strongest_strength <= OracleStrength::Unknown.rank() => format!(
                "No related Python assertion observes the changed {}; the strongest related assertion observes another behavior (`{}`).",
                focus.observed_family().as_str().replace('_', " "),
                other_kind.as_str()
            ),
            _ => format!(
                "Strongest extracted Python oracle kind: `{}` (rank {})",
                strongest_kind.as_str(),
                strongest_strength
            ),
        },
    );
    let discriminate_summary = if let Some(limit) = &static_limit {
        format!(
            "Static limit `{}` prevents a safe Python discriminator claim.",
            limit.kind.as_str()
        )
    } else if matches!(class, ExposureClass::Exposed) {
        format!(
            // #7752: the article follows the oracle-kind label ("an `exact_value`").
            "Related Python test uses {} `{}` oracle; static evidence suggests the changed behavior is discriminated.",
            indefinite_article(strongest_kind.as_str()),
            strongest_kind.as_str()
        )
    } else if strongest_strength >= OracleStrength::Strong.rank() {
        // Strength alone cannot override the classifier's alignment, error-path,
        // or default-activation decision. Keep the narrative at that verdict.
        format!(
            // #7752: the article follows the oracle-kind label ("an `exact_value`").
            "Related Python test uses {} `{}` oracle, but static evidence does not establish discrimination of the changed behavior.",
            indefinite_article(strongest_kind.as_str()),
            strongest_kind.as_str()
        )
    } else if let Some((_, assertion)) = &uncredited_boundary_assertion {
        format!(
            "`{assertion}` calls the owner {checked_input}, but static evidence cannot read it as an exact check; no repair is suggested."
        )
    } else if let Some((_, assertion)) = &uncredited_membership_assertion {
        format!(
            "`{assertion}` checks the owner's result against a collection, but static evidence cannot read it as an exact check; no repair is suggested."
        )
    } else {
        missing_discriminators
            .first()
            .map(|missing| {
                format!(
                    "Python preview adapter found no strong discriminator; missing proof: `{}`.",
                    missing.value
                )
            })
            .unwrap_or_else(|| {
                "Python preview adapter found no strong discriminator; typed repair guidance is unavailable for this shape.".to_string()
            })
    };
    let discriminate =
        StageEvidence::new(discriminate_state, Confidence::Low, discriminate_summary);

    let repair_family = if module_read.is_some() {
        ProbeFamily::ReturnValue
    } else if focus.feeds_only_a_raise() {
        // The card asks for the exception the value ends up in (#20284).
        ProbeFamily::ErrorPath
    } else {
        family.clone()
    };
    // Only explain the producer decision that actually capped this finding.
    let unplaced_operand = boundary_downgraded
        && boundary_gap
            .as_ref()
            .is_some_and(|gap| gap.activation == BoundaryActivation::UnplacedOperand);
    let recommended = if let Some(branch) = &missing_branch {
        let assertion = if family == ProbeFamily::ErrorPath {
            missing_discriminators.get(1).map_or_else(
                || "check the raised exception".to_string(),
                |fact| format!("check that it {}", fact.value),
            )
        } else {
            "check the returned fallback value".to_string()
        };
        Some(format!(
            "Add a test case that calls `{}` with {} and {assertion}.",
            owner.name, branch.input
        ))
    } else if unplaced_operand {
        Some(format!(
            "Inspect the related test inputs to `{}` and run the focused test to check whether it distinguishes this boundary change.",
            owner.name
        ))
    } else {
        python_recommended_next_step(
            &class,
            owner,
            &repair_family,
            has_oracle_eligible_relation,
            python_method_owner_has_no_bound_test(owner, &related_candidates)
                .then_some(owner.qualified_name.as_str()),
            &missing_discriminators,
        )
    };
    // #17853: when a strong related call already places the changed boundary,
    // another boundary case is not what is missing; the finding stays weak
    // because static evidence cannot tie that test's assertion to the owner.
    let recommended = match (&class, missing_discriminators.first(), &boundary) {
        (ExposureClass::WeaklyExposed, Some(missing), Some(evidence))
            if missing_branch.is_none()
                && matches!(evidence.activation, BoundaryActivation::Observed)
                && evidence.discriminator.as_deref() == Some(missing.value.as_str()) =>
        {
            Some(format!(
                "Python preview: a related test already calls `{}` with `{}`, but static evidence cannot confirm its assertion reads that call's result; check that the assertion observes the changed behavior rather than adding another boundary case.",
                owner.name, missing.value
            ))
        }
        _ => recommended,
    };
    // The value presentation (#13587) applies only to the plain no-card case.
    // A repair card requires a missing discriminator and keys its wording on
    // the family, so a finding with one keeps the analysis family: a message
    // pin never reads as an "exact return-value assertion".
    let presentation_allowed = missing_discriminators.is_empty();
    let mut repair_placement = (!unproven_list_equality
        && !imported_literal_gap
        && !repair_withheld_by_existing_assertion)
        .then(|| {
            // #19813: the changed raise's builtin class, so an error-path card
            // skips a test whose expected classes cannot catch it.
            let raised_chain = owner_source.and_then(|source| {
                super::exception_variant::raised_builtin_chain(line_text, source)
            });
            python_repair_placement_for_owner(
                &class,
                Some(owner),
                &related_candidates,
                &repair_family,
                raised_chain.as_deref(),
            )
        })
        .flatten();
    if missing_branch.is_some()
        && let Some(placement) = &mut repair_placement
    {
        placement.location_reason = "add the missing input case to the related test";
    }
    // #20225: the class build in the selected test's exception assertion has
    // other code beside it, which withholds the constructor-raise credit; a
    // stronger `match=` alone leaves that code in place.
    let runs_first = matches!(class, ExposureClass::WeaklyExposed)
        .then(|| {
            owner_source
                .zip(repair_placement.as_ref())
                .and_then(|(source, placement)| {
                    super::constructor_raise::placement_runs_first(
                        owner,
                        source,
                        &focus,
                        placement,
                        &related_candidates,
                    )
                })
        })
        .flatten();
    let recommended = match (runs_first, missing_discriminators.first()) {
        (Some(runs_first), Some(missing)) if missing_branch.is_none() => Some(format!(
            "Python preview: {}, so the related test's exception assertion is not shown to reach the constructor; {}, then check `{}`.",
            runs_first.what(),
            runs_first.repair(),
            missing.value
        )),
        _ => recommended,
    };
    // #19498: the selected test already holds an assertion, but an early exit
    // it always takes stands before it. Strengthening that assertion in place
    // changes nothing; name the exit instead. Wording only: the class and the
    // placement are unchanged.
    let recommended = match (
        repair_placement
            .as_ref()
            .and_then(|placement| placement.suggested_test_early_exit.as_ref()),
        missing_discriminators.first(),
    ) {
        // A finding whose related calls never enter the changed branch keeps
        // the missing-input step: running the assertion would still miss it.
        (Some(exit), Some(missing)) if missing_branch.is_none() => Some(format!(
            "Python preview: the related test always leaves early at {exit}, so its assertions after that line never run; change that condition or remove the exit, or assert before it, so a check of `{}` runs.",
            missing.value
        )),
        _ => recommended,
    };
    // #19942: with the method or its class replaced at import, neither the
    // related test nor a new one on the class is known to run the change.
    let recommended = if matches!(class, ExposureClass::WeaklyExposed)
        && recommended.is_some()
        && owner.class_facts.replaced_at_import
        && matches!(
            owner.owner_kind,
            Some(OwnerKind::Method | OwnerKind::ClassMethod)
        ) {
        Some(format!(
            "Python preview: ripr cannot rule out that `{}` or its class is replaced where its module or package is imported (that code, or a workspace module it imports, writes an attribute named like the method, the class or a special method, binds the class name again, holds the method's name as a string, hands the class to a call of something imported from the workspace, builds the class through its own decorator, metaclass, base class or lookup hook, spells a dynamic writer such as `setattr` or `globals`, or could not be read), so a test that builds the class may not run the changed code; check that before adding an assertion.",
            owner.qualified_name
        ))
    } else {
        recommended
    };
    let confidence_value = if matches!(class, ExposureClass::Exposed) {
        0.6
    } else if matches!(class, ExposureClass::StaticUnknown) {
        0.2
    } else {
        0.4
    };
    // #10700 / #12419: the score above is a per-class constant, so name why it
    // is capped. Evidence-derived and explanatory only: it never changes the
    // score or any actionability decision.
    let strong_oracle_present = strongest_strength >= OracleStrength::Strong.rank();
    let boundary_input_matched = !strong_oracle_present || boundary_gap.is_none();
    let mut confidence_basis = crate::domain::ConfidenceCap::for_preview(
        &class,
        &crate::domain::ConfidenceBasisInputs {
            has_related_test: has_oracle_eligible_relation,
            has_heuristic_related_test: !has_oracle_eligible_relation
                && !related_candidates.is_empty(),
            strong_oracle_present,
            boundary_input_matched,
        },
    );
    if unplaced_operand
        && let Some(cap) = confidence_basis
            .iter_mut()
            .find(|cap| **cap == crate::domain::ConfidenceCap::BoundaryInputNotMatched)
    {
        *cap = crate::domain::ConfidenceCap::BoundaryInputNotEstablished;
    }

    // No related test holds a graded assertion on the changed behavior, yet
    // one does hold a strong assertion on another: the cap is the missing
    // observation, not a weak assertion (#20254). A graded weak assertion on
    // the changed behavior stays the reason the finding is capped.
    if strongest_strength <= OracleStrength::Unknown.rank()
        && related_candidates
            .iter()
            .filter(|candidate| candidate.relation.uses_oracle())
            .flat_map(|candidate| &candidate.test.assertions)
            .any(|assertion| assertion.oracle_strength == OracleStrength::Strong)
    {
        for cap in &mut confidence_basis {
            if *cap == crate::domain::ConfidenceCap::OracleBelowStrong {
                *cap = crate::domain::ConfidenceCap::ObservationNotConfirmed;
            }
        }
    }

    // The general preview cap reads the family-selected assertion. Here
    // the observed inputs already establish which earlier stage is missing.
    if missing_branch.is_some() {
        use crate::domain::ConfidenceCap;
        for cap in &mut confidence_basis {
            if matches!(
                cap,
                ConfidenceCap::OracleBelowStrong | ConfidenceCap::ObservationNotConfirmed
            ) {
                *cap = ConfidenceCap::BoundaryInputNotMatched;
            }
        }
    }

    let mut evidence = vec![
        format!("owner: {}", owner.qualified_name),
        format!("owner_kind: {}", owner.kind_label()),
    ];
    if let Some(reading) = &environment {
        let reason = if reading.distinguishes {
            "the test removes the key before an exact assertion that distinguishes the old and new fallback"
        } else {
            "the test supplies the key before an exact assertion satisfied by that value on both versions"
        };
        evidence.push(format!("environment_default: `{}`: {reason}", reading.key));
    }
    if matches!(class, ExposureClass::Exposed) {
        if let Some(boundary) = &boundary {
            evidence.extend(boundary.headline_observers(
                owner,
                &related,
                &row_alignments,
                &related_candidates,
            ));
        } else if related.len() > 1 {
            surfaced_alignment.append_headline_observers(&related, &row_alignments, &mut evidence);
        }
    }
    if !owner.decorators.is_empty() {
        evidence.push(format!("owner_decorators: {}", owner.decorators.join(", ")));
    }
    if let Some(limit) = &static_limit {
        evidence.push(limit.evidence.clone());
    }
    // Name the unresolved boundary activation only where it qualifies a credited
    // `exposed` verdict; a finding that is already weak gains nothing from it.
    if matches!(class, ExposureClass::Exposed)
        && let Some(unresolved) = boundary
            .as_ref()
            .filter(|evidence| evidence.activation == BoundaryActivation::Unresolved)
    {
        evidence.push(format!(
            "boundary_activation_unresolved: {}",
            unresolved.reason
        ));
    }
    if let Some(branch) = &missing_branch {
        evidence.push(format!("missing_activation_input: {}", branch.input));
    }
    if let Some((test_name, assertion)) = &uncredited_boundary_assertion {
        evidence.push(format!(
            "uncredited_boundary_assertion: {assertion} ({test_name})"
        ));
    }
    if let Some((test_name, assertion)) = &uncredited_membership_assertion {
        evidence.push(format!(
            "uncredited_membership_assertion: {assertion} ({test_name})"
        ));
    }
    for discriminator in &missing_discriminators {
        evidence.push(format!("missing_discriminator: {}", discriminator.value));
    }
    if let Some(placement) = &repair_placement {
        evidence.push(format!(
            "suggested_repair_action: {}",
            placement.repair_action
        ));
        evidence.push(format!(
            "suggested_test_file: {}",
            placement.suggested_test_file
        ));
        evidence.push(format!(
            "suggested_test_name: {}",
            placement.suggested_test_name
        ));
        if let Some(line) = placement.suggested_test_line {
            evidence.push(format!("suggested_test_line: {line}"));
        }
        if let Some(node_id) = &placement.suggested_test_node_id {
            evidence.push(format!("suggested_test_node_id: {node_id}"));
        }
        if let Some(qualified_name) = &placement.suggested_test_qualified_name {
            evidence.push(format!("suggested_test_qualified_name: {qualified_name}"));
        }
        evidence.push(format!(
            "suggested_verify_command: {}",
            placement.verify_command
        ));
        evidence.push(format!(
            "suggested_verify_command_confidence: {}",
            placement.verify_command_confidence
        ));
        evidence.push(format!(
            "suggested_test_location_reason: {}",
            placement.location_reason
        ));
        if let Some(exit) = &placement.suggested_test_early_exit {
            evidence.push(format!("suggested_test_early_exit: {exit}"));
        }
        // #20225: the class build in the selected test's exception assertion
        // has other code beside it, so the card says to move that code out.
        if let Some(runs_first) = runs_first {
            evidence.push(format!(
                "suggested_test_raises_first: {}",
                runs_first.as_str()
            ));
        }
    }
    // The unread-owner-result-field fact is evidence only: it never changes
    // the class or the alignment above. It is read only where the strong
    // oracle observes a different sink, so the gap ledger can delegate that
    // one bounded shape and keep every other orthogonal finding denied.
    if matches!(class, ExposureClass::WeaklyExposed)
        && static_limit.is_none()
        && repair_placement.is_some()
        && surfaced_alignment.oracle_alignment == "orthogonal"
        && surfaced_alignment.alignment_reason == "strong_oracle_observes_different_sink"
        && let Some(fact) = owner_source.and_then(|source| {
            unread_owner_result_field(owner, source, line, &family, &related, &related_candidates)
        })
    {
        evidence.push(fact.evidence_line());
    }
    // Row-local misses are explanation only (#5491): written after the class
    // and every stage are final, and read by no decision above.
    annotate_row_misses(
        &mut related,
        &related_candidates,
        &class,
        static_limit.is_some(),
        &RowMissChange {
            owner,
            line_text,
            old_line_text,
            line_facts,
            feeds_return,
            literal_pair: literal_pair.as_ref(),
            module_globals: &module_globals,
            result_selectors: result_selectors.as_deref(),
            other_member: other_member.as_ref(),
            unreturned_field_store,
            self_returned_fields,
            owner_source,
            fields_apart: fields_apart.as_ref(),
            unread_store: unread_store.is_some(),
            unread_members: &unread_members,
            focus: &focus,
            boundary_fact: crate::domain::input_boundary_fact(
                &missing_discriminators,
                &ProbeFamily::Predicate,
            ),
            exact_discriminator_fact: crate::domain::row_exact_discriminator_fact(
                &missing_discriminators,
                &family,
            ),
        },
        alignment_prep,
    );
    // The rows just said which strong assertion ripr could not judge, and a
    // changed condition can reach any assertion. The reason must not claim
    // that such an assertion misses the output (#22151).
    if missing.first() == Some(&output_not_observed_missing(owner))
        && let Some(row) = unconfirmed_strong_row(&related, &related_candidates, line_text)
    {
        missing[0] = match class_no_related_test_names(owner, &related_candidates, all_tests) {
            // #22984: `x.process(...)` relates a test of any class with a
            // `process`. Running one of those tests would answer nothing.
            Some((class, Some(file))) => format!(
                "The related tests call a method named `{}`, but none of their files imports `{class}`, so they may run another class. `{file}` imports `{class}`, but {}. Break the changed line and run the tests in `{file}`; if they still pass, add an assertion there that fails when the line is wrong.",
                owner.name,
                crate::domain::PYTHON_UNCONFIRMED_ORACLE_MARKER,
            ),
            Some((class, None)) => format!(
                "`{}` ({}:{}) calls a method named `{}`, but ripr found no test file that imports `{class}`, so it may run another class, and {}. Break the changed line and run the tests; if none fails, add a test that calls `{}` on a `{class}`.",
                row.name,
                super::normalized_path(&row.file),
                row.line,
                owner.name,
                crate::domain::PYTHON_UNCONFIRMED_ORACLE_MARKER,
                owner.name,
            ),
            None => format!(
                "A strong Python oracle reaches `{}`, but {}. Break the changed line and run `{}` ({}:{}); if it still passes, check that a test runs `{}`, and add an assertion that fails when the line is wrong.",
                owner.name,
                crate::domain::PYTHON_UNCONFIRMED_ORACLE_MARKER,
                row.name,
                super::normalized_path(&row.file),
                row.line,
                owner.name
            ),
        };
    }
    evidence.extend(
        stale_raised_type_pins
            .iter()
            .map(crate::analysis::stale_raised_type_pin::StaleRaisedTypePin::evidence_line),
    );
    for candidate in related_candidates {
        let test = candidate.test;
        evidence.push(format!(
            "test_framework: {} ({})",
            test.framework.as_str(),
            test.name
        ));
        if !test.fixtures.is_empty() {
            evidence.push(format!(
                "test_fixtures: {} ({})",
                test.fixtures.join(", "),
                test.name
            ));
        }
        if test.parametrized {
            evidence.push(format!("test_parametrized: pytest ({})", test.name));
        }
        if candidate.relation.uses_oracle()
            && static_limit
                .as_ref()
                .is_some_and(|limit| limit.kind == StaticLimitKind::UnresolvedPytestFixture)
        {
            // An argname whose `indirect=` the read cannot settle is a
            // parametrize value that may or may not pass through a fixture;
            // only the rest are fixtures ripr knows the test takes.
            let (routed, fixtures): (Vec<&str>, Vec<&str>) =
                unresolved_pytest_fixture_names(test, owner)
                    .into_iter()
                    .partition(|name| test.unsettled_indirect.iter().any(|n| n == name));
            for (prefix, names) in [
                ("unresolved_fixtures", fixtures),
                ("unsettled_indirect_params", routed),
            ] {
                if !names.is_empty() {
                    evidence.push(format!("{prefix}: {} ({})", names.join(", "), test.name));
                }
            }
        }
        if let Some(command) = verify_command_for_test(test) {
            evidence.push(format!("test_verify_command: {command} ({})", test.name));
        }
        evidence.push(format!(
            "related_test_relation: {} ({})",
            candidate.relation.as_str(),
            test.name
        ));
        if let Some(credit) = module_value
            .iter()
            .find(|credit| std::ptr::eq(credit.test, test))
        {
            let current_pin = module_constant
                .current_pins
                .iter()
                .any(|assertion| std::ptr::eq(*assertion, credit.assertion));
            let prefix = if current_pin {
                "module_value_current_pin"
            } else {
                "module_value_read"
            };
            let outcome = if current_pin {
                "rejects the old value with"
            } else {
                "fails"
            };
            evidence.push(if distinct_text {
                format!(
                    "distinct_text: the project writes the compared text only on this line; \
                     `{}` holds only while the line supplies it ({})",
                    credit.assertion.text, test.name
                )
            } else {
                format!(
                    "{prefix}: `{}` {} -> {}{} {outcome} `{}` ({})",
                    credit.constant,
                    credit.old,
                    credit.new,
                    credit
                        .reader
                        .as_ref()
                        .map(|reader| format!(" through `{reader}`"))
                        .unwrap_or_default(),
                    credit.assertion.text,
                    test.name
                )
            });
        }
        if let Some(reading) = module_constant
            .weak_reads
            .iter()
            .find(|reading| std::ptr::eq(reading.test, test))
        {
            evidence.push(format!(
                "module_value_reader: `{}` through `{}` returns {} -> {}; `{}` accepts both ({})",
                reading.constant,
                reading.call,
                reading.old,
                reading.new,
                reading.assertion.text,
                test.name
            ));
        }
        if candidate.relation.is_uncertain() {
            // A heuristic namesake in another file must not veto this
            // finding's exact observer. Preserve legacy evidence when the
            // name alone is unique or a source path is not representable.
            let mut item = format!(
                "related_test_uncertain: {} ({})",
                candidate.relation.as_str(),
                test.name
            );
            if related
                .iter()
                .filter(|row| row.name == test.name)
                .nth(1)
                .is_some()
                && let Some(path) = test.file.to_str()
            {
                item.push_str(&format!(" at {}:{}", path.replace('\\', "/"), test.line));
            }
            evidence.push(item);
        }
        if let Some(control) = super::test_activation::never_runs(test) {
            evidence.push(format!(
                "related_test_never_runs: `{control}` ({})",
                test.name
            ));
        }
        if let Some(helper) = helper_callers
            .iter()
            .find(|helper| std::ptr::eq(helper.candidate.test, test) && helper.import_time)
        {
            evidence.push(format!(
                "helper_owner_call: module-level code calls {} at import time; the test imports its module through {} ({})",
                owner.name, helper.caller, test.name
            ));
        } else if let Some(helper) = helper_callers
            .iter()
            .find(|helper| std::ptr::eq(helper.candidate.test, test))
        {
            // Name the functions between the caller the test calls and the
            // owner, so the reach reads as the real call chain (#17855).
            let through = if helper.via.is_empty() {
                String::new()
            } else {
                format!(" through {}", helper.via.join(" -> "))
            };
            evidence.push(format!(
                "{}: {} calls {}{through} ({})",
                if helper.candidate.relation == PythonRelationKind::RouteHelperCall {
                    "route_helper_call"
                } else if helper.cross_module {
                    "cross_module_caller_call"
                } else {
                    "helper_owner_call"
                },
                helper.caller,
                owner.name,
                test.name
            ));
        }
        let selection = candidate
            .relation
            .uses_oracle()
            .then(|| select_relevant_assertion(&test.assertions, Some(&focus)));
        if let Some(credit) = bool_credit
            .as_ref()
            .filter(|credit| std::ptr::eq(credit.test, test))
        {
            evidence.push(format!("dunder_truthiness_read: integer construction passes before and fails after `{}` ({})", credit.assertion.text, test.name));
            evidence.push(format!("test_oracle: exact_value strong ({})", test.name));
        } else if let Some(credit) = exception_variants
            .iter()
            .find(|credit| std::ptr::eq(credit.test, test))
        {
            let (rejected, accepted) = if credit.pins_old {
                (&credit.new_type, &credit.old_type)
            } else {
                (&credit.old_type, &credit.new_type)
            };
            evidence.push(format!(
                "exception_variant_read: `{}` rejects `{}` and accepts `{}` at the changed raise ({})",
                credit.assertion.text, rejected, accepted, test.name
            ));
            evidence.push(format!(
                "test_oracle: exact_error_variant strong ({})",
                test.name
            ));
            evidence.push(format!(
                "test_oracle_shape: exception_assertion ({})",
                test.name
            ));
        } else if let Some(credit) = module_value.iter().find(|credit| {
            std::ptr::eq(credit.test, test)
                && (distinct_text || module_constant.string_pin(credit.assertion).is_some())
        }) {
            evidence.push(format!(
                "test_oracle: {} strong ({})",
                credit.assertion.oracle_kind.as_str(),
                test.name
            ));
        } else if let Some(PythonAssertionSelection::Selected(assertion)) = selection {
            evidence.push(format!(
                "test_oracle: {} {} ({})",
                assertion.oracle_kind.as_str(),
                assertion.oracle_strength.as_str(),
                test.name
            ));
            if assertion.oracle_shape != PythonOracleShape::ExactAssertion {
                evidence.push(format!(
                    "test_oracle_shape: {} ({})",
                    assertion.oracle_shape.as_str(),
                    test.name
                ));
            }
        } else if let Some(PythonAssertionSelection::NoFamilyRelevant) = selection {
            // Assertions exist, but each observes another behavior family;
            // none is credited for this change (#5572).
            evidence.push(format!(
                "test_oracle_shape: no_{}_relevant_assertion ({})",
                focus.observed_family().as_str(),
                test.name
            ));
        } else if candidate.relation.uses_oracle() {
            evidence.push(format!("test_oracle_shape: reach_only ({})", test.name));
            // No recognized assertion is not the same as no assertion: say
            // which one this row is (#5571).
            evidence.push(format!(
                "test_assertion_admission: {} ({})",
                test.assertion_admission.as_str(),
                test.name
            ));
        }
    }

    // Resolved from the probe's own delta evidence (#3281) before the probe
    // moves into the finding: Python probes are seeded from head-side added
    // lines.
    let source_currentness = crate::domain::SourceCurrentness::from_probe_delta(
        probe.before.as_deref(),
        probe.after.as_deref(),
    );

    let (activation, files) = crate::value_origins::LocatedActivationEvidence {
        // A term downgrade names `f(...) != 0`; show the values that
        // support it even when a predicate line also has boundary values.
        observed_values: if term_downgraded {
            inactive_term
                .map(|term| term.observed_values)
                .unwrap_or_default()
        } else if band_downgraded {
            band_gap.map(|gap| gap.observed_values).unwrap_or_default()
        } else if guarded_arm_downgraded {
            // A guarded-arm downgrade names the guarding comparison; show
            // the literal inputs the strong related calls actually bind.
            guarded_arm_gap
                .map(|gap| gap.observed_values)
                .unwrap_or_default()
        } else {
            boundary
                .map(|evidence| evidence.observed_values)
                .unwrap_or_default()
        },
        missing_discriminators,
    }
    .into_public();
    let infection_unknown = matches!(class, ExposureClass::InfectionUnknown);
    let mut finding = Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis,
        id: probe.id.0.clone(),
        canonical_gap,
        probe,
        class,
        ripr: RiprEvidence {
            reach,
            infect,
            propagate,
            reveal: RevealEvidence {
                observe,
                discriminate,
            },
        },
        confidence: confidence_value,
        evidence,
        missing,
        flow_sinks: flow_sink.into_iter().collect(),
        activation,
        stop_reasons: if infection_unknown {
            vec![crate::domain::StopReason::InfectionEvidenceUnknown]
        } else {
            static_limit
                .as_ref()
                .map(stop_reason_for_python_static_limit)
                .into_iter()
                .collect()
        },
        related_tests_matched_total: None,
        related_tests: related,
        recommended_next_step: recommended,
        language: Some(DomainLanguageId::Python),
        language_status: Some(LanguageStatus::Preview),
        owner_kind: owner.owner_kind,
        static_limit_kind: static_limit.map(|limit| limit.kind),
        changed_sink: surfaced_alignment.changed_sink,
        observed_sink: surfaced_alignment.observed_sink,
        oracle_alignment: Some(surfaced_alignment.oracle_alignment),
        alignment_reason: Some(surfaced_alignment.alignment_reason),
        superseded_alignment_reason: surfaced_alignment.superseded_alignment_reason,
        // Resolved above, before the probe moved into the finding (#3281).
        source_currentness,
        base_line: None,
        base_file: None,
    };
    if focus.feeds_only_a_raise() && finding.canonical_gap.is_some() {
        // One name whether or not a check is missing. A gap that changes its
        // name once a test closes it can never be verified as closed.
        finding.canonical_gap = Some(canonical_python_gap_for(
            file,
            owner,
            &ProbeFamily::ErrorPath,
            line_text,
        ));
        finding.probe.family = ProbeFamily::ErrorPath;
        finding.probe.delta = crate::domain::DeltaKind::Control;
    } else if presentation_allowed && finding.canonical_gap.is_some() {
        let (presented_family, presented_delta) = super::probe_shape::presented_python_shape(
            owner,
            &finding.probe.family,
            &finding.probe.delta,
            line_text,
        );
        if presented_family != finding.probe.family {
            finding.canonical_gap = Some(canonical_python_gap_for(
                file,
                owner,
                &presented_family,
                line_text,
            ));
            finding.probe.family = presented_family;
            finding.probe.delta = presented_delta;
        }
    }
    apply_python_no_static_path_limit(&mut finding, owner, owners, all_tests);
    note_runner_invocation(&mut finding, owner, all_tests, memo.as_deref());
    // #10708: the with-no-static-link guidance is pre-limit advice. The
    // post-classification step can only attach the Python transitive-reach
    // limitation to a NoStaticPath finding with no related tests (`apply_
    // python_no_static_path_limit`); a static limit already classifies
    // conservatively elsewhere. When that witness lands, the direct-call
    // target is no longer established, so silence the stale advice.
    if finding.class == ExposureClass::NoStaticPath
        && finding.static_limit_kind == Some(StaticLimitKind::PythonTransitiveReachUnresolved)
    {
        finding.recommended_next_step = None;
    }
    if let Some(origins) = value_origins {
        origins.record(&finding, files);
    }
    Some(finding)
}

/// #11069: keep `no_static_path`, but when a test that imports the owner's
/// package runs commands through a recognised `CliRunner.invoke(...)`, say so
/// instead of asking for a new test the project may already have. Only
/// replaces the generic [`NO_PYTHON_TEST_REFERENCE_PREFIX`] line; never changes class.
fn note_runner_invocation(
    finding: &mut Finding,
    owner: &PythonOwner,
    tests: &[PythonTest],
    related: Option<&RelatedCandidateMemo<'_>>,
) {
    if !(finding.class == ExposureClass::NoStaticPath
        && finding.related_tests.is_empty()
        && finding.static_limit_kind.is_none())
    {
        return;
    }
    let Some(test) = super::cli_runner::runner_invoking_test(owner, tests, |test| {
        related.is_none_or(|memo| memo.tested_project_holds(&test.file, &owner.file))
    }) else {
        return;
    };
    let Some(line) = finding
        .missing
        .iter_mut()
        .find(|line| line.starts_with(NO_PYTHON_TEST_REFERENCE_PREFIX))
    else {
        return;
    };
    *line = format!(
        "No static test path reaches `{}`. Tests of this package run commands through `CliRunner.invoke(...)` (for example `{}:{}`) and may exercise it; ripr does not follow into command internals, so check those tests before adding a new one.",
        owner.name,
        test.file.display(),
        test.line
    );
    finding.recommended_next_step = None;
}

/// Number a file's candidate-side findings that share a probe id (#10450).
/// The id's eight-hex fingerprint can collide for different lines, and
/// identical lines at one owner share it outright. Rank each group by full
/// payload digest so the numbering does not follow diff order, leave the
/// first unsuffixed, and move any value-origin receipts to the renamed probe.
pub(super) fn number_colliding_candidates(
    findings: &mut [Finding],
    value_origins: &mut crate::value_origins::ValueOrigins,
    context: Option<&super::PythonIdentityContext<'_>>,
) {
    let keys: Vec<[u8; 32]> = findings
        .iter()
        .map(|finding| {
            collision_rank_key(
                &finding.probe.id.0,
                finding
                    .probe
                    .owner
                    .as_ref()
                    .map_or("", |owner| owner.0.as_str()),
                &context
                    .and_then(|context| {
                        context.normalize(finding.probe.location.line, &finding.probe.expression)
                    })
                    .unwrap_or_else(|| normalize_python_expression(&finding.probe.expression)),
            )
        })
        .collect();
    let entries: Vec<(&str, [u8; 32])> = findings
        .iter()
        .zip(&keys)
        .map(|(finding, key)| (finding.probe.id.0.as_str(), *key))
        .collect();
    let ordinals = collision_ordinals(&entries);
    for (finding, ordinal) in findings.iter_mut().zip(ordinals) {
        if ordinal <= 1 {
            continue;
        }
        let original = finding.probe.clone();
        finding.probe.id.0 = format!("{}.{ordinal}", finding.probe.id.0);
        finding.id = finding.probe.id.0.clone();
        value_origins.rebind_probe(&original, &finding.probe);
    }
}

/// "true", "false", or "true or false" for the values both operands of a
/// swapped connective share across the related calls (#16203).
fn agreed_phrase(agreed: &[bool]) -> &'static str {
    match (agreed.contains(&true), agreed.contains(&false)) {
        (true, false) => "true",
        (false, true) => "false",
        _ => "true or both false",
    }
}

/// The attribute names a line reads through `self.` / `cls.`, each also
/// without its leading underscores (`self._max_table_width` gives
/// `_max_table_width` and `max_table_width`), the public spelling a test
/// sets through a property. A method call (`self._clamp(`) is not an
/// attribute read, and a receiver must start a name (`myself.`, `a.self.`
/// and `self.self.` inner receivers do not count).
///
/// A plain or annotated assignment target (`self.output = ...`,
/// `self.output: int = ...`, `self.a, self.b = ...`) is a store, not a read
/// (#18375 review); an augmented target (`self.count += 1`) reads the
/// attribute first and stays. A line that only stores gives no names, so it
/// leaves the row order as it was. A continuation line of a longer statement
/// stores nothing as far as this line shows, so all its attributes read.
fn self_attribute_names(line: &str) -> Vec<String> {
    let is_ident = |c: char| crate::analysis::is_name_letter(c) || c == '_';
    let targets_end = assignment_targets_end(line);
    let code = attribute_code_mask(line);
    let mut names = Vec::new();
    for receiver in ["self.", "cls."] {
        for (index, _) in line.match_indices(receiver) {
            // A comment or a plain string literal names no attribute read.
            if !code[index] {
                continue;
            }
            if line[..index]
                .chars()
                .next_back()
                .is_some_and(|c| is_ident(c) || c == '.')
            {
                continue;
            }
            let after = &line[index + receiver.len()..];
            let name: String = after.chars().take_while(|c| is_ident(*c)).collect();
            let rest = after[name.len()..].trim_start();
            if rest.starts_with('(') {
                continue;
            }
            if is_store_target(line, index, rest, targets_end) {
                continue;
            }
            let public = name.trim_start_matches('_').to_string();
            for candidate in [name, public] {
                if !candidate.is_empty() && !names.contains(&candidate) {
                    names.push(candidate);
                }
            }
        }
    }
    names
}

/// Whether the `self.` / `cls.` attribute at byte `index`, followed by
/// `rest`, is a store target of the line: a whole target (next comes `=`,
/// `,`, or an annotation `:` at the start of the statement) at bracket depth
/// zero, left of the last plain
/// top-level `=` (`targets_end`), or the whole subject of a bare annotation
/// (`self.output: int`). A subscript or deeper attribute (`self.items[0] =`,
/// `self.a.b =`) reads the attribute, and so does an augmented target.
fn is_store_target(line: &str, index: usize, rest: &str, targets_end: Option<usize>) -> bool {
    // An annotation (`self.output: int`) only starts a statement; elsewhere
    // a `:` closes a compound header (`if self.ready: x = 1`), which reads.
    let starts_statement = line[..index].trim().is_empty();
    // `(self.a, self.b) = ...` / `[self.a, self.b] = ...`: the targets are
    // one bracket group, whose direct elements are stores at depth one.
    let grouped =
        targets_end.is_some_and(|end| index < end && targets_are_one_bracket_group(&line[..end]));
    let whole_target = rest.starts_with(',')
        || (rest.starts_with(':') && starts_statement)
        || (rest.starts_with('=') && !rest.starts_with("=="))
        || (grouped && rest.starts_with([')', ']']));
    if !whole_target {
        return false;
    }
    let mut depth_at_index = None;
    scan_line_code(line, |offset, _, depth| {
        if offset >= index {
            depth_at_index = Some(depth);
            return false;
        }
        true
    });
    if depth_at_index != Some(usize::from(grouped)) {
        return false;
    }
    match targets_end {
        Some(end) => index < end,
        None => {
            rest.starts_with(':')
                && starts_statement
                && !line.trim_end().ends_with(':')
                && !ends_like_statement_piece(line)
        }
    }
}

/// Whether the assignment targets `segment` (the line up to its `=`) are one
/// parenthesized or bracketed group, as in `(self.a, self.b) `.
fn targets_are_one_bracket_group(segment: &str) -> bool {
    let trimmed = segment.trim();
    if !trimmed.starts_with(['(', '[']) {
        return false;
    }
    let mut depth = 0usize;
    for (offset, byte) in trimmed.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return offset + 1 == trimmed.len();
                }
            }
            _ => {}
        }
    }
    false
}

/// Per byte of `line`, whether it is code: false inside a `#` comment and
/// inside a plain string literal. An f-string body stays code, since its
/// replacement fields read attributes.
fn attribute_code_mask(line: &str) -> Vec<bool> {
    let bytes = line.as_bytes();
    let mut mask = vec![true; bytes.len()];
    let mut quote: Option<(u8, bool)> = None;
    let mut escaped = false;
    for (offset, &byte) in bytes.iter().enumerate() {
        if let Some((open, formatted)) = quote {
            if !formatted {
                mask[offset] = false;
            }
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == open {
                quote = None;
            }
            continue;
        }
        if byte == b'#' {
            mask[offset..].fill(false);
            break;
        }
        if byte == b'\'' || byte == b'"' {
            let formatted = offset > 0 && matches!(bytes[offset - 1], b'f' | b'F')
                || offset > 1
                    && matches!(bytes[offset - 1], b'r' | b'R' | b'b' | b'B')
                    && matches!(bytes[offset - 2], b'f' | b'F');
            quote = Some((byte, formatted));
            mask[offset] = formatted;
        }
    }
    mask
}

/// The byte offset of the last plain `=` at bracket depth zero outside a
/// string (not `==`, `!=`, `<=`, `>=`, `:=` or an augmented `+=`), which
/// ends the assignment targets of the line; `None` when the line assigns
/// nothing.
///
/// A line that cannot be told from a piece of a longer statement is read as
/// assigning nothing, so its attributes stay reads: one whose code ends with
/// `,` outside its own brackets or closes a bracket it did not open (a
/// continuation line of a call
/// such as `width=self.width, indent=self.indent,`, where `=` binds a
/// keyword argument), and one that starts with `return`, `yield`, `assert`
/// or `raise` (`return self.a, lambda v=1: v`).
fn assignment_targets_end(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let first_word = line
        .trim_start()
        .split(|c: char| !crate::analysis::is_name_letter(c) && c != '_')
        .next();
    if matches!(first_word, Some("return" | "yield" | "assert" | "raise")) {
        return None;
    }
    if ends_like_statement_piece(line) {
        return None;
    }
    let mut end = None;
    scan_line_code(line, |offset, byte, depth| {
        if byte == b'=' && depth == 0 {
            let compound = offset
                .checked_sub(1)
                .and_then(|at| bytes.get(at))
                .is_some_and(|prev| b"=!<>:+-*/%&|^@".contains(prev));
            if !compound && bytes.get(offset + 1) != Some(&b'=') {
                end = Some(offset);
            }
        }
        true
    });
    end
}

/// Whether the code of `line` ends with a `,` outside any bracket the line
/// opened, or closes a bracket it did not open: a piece of a statement that
/// spans lines, not the start of one (`self.out = call(a,` starts one).
fn ends_like_statement_piece(line: &str) -> bool {
    let mut ends_with_open_comma = false;
    let mut closes_unopened_bracket = false;
    scan_line_code(line, |_, byte, depth| {
        if !byte.is_ascii_whitespace() {
            ends_with_open_comma = byte == b',' && depth == 0;
        }
        if depth == 0 && matches!(byte, b')' | b']' | b'}') {
            closes_unopened_bracket = true;
        }
        true
    });
    closes_unopened_bracket || ends_with_open_comma
}

/// Visits each byte of `line` outside string literals, up to a `#` comment,
/// with the bracket depth before it, until `visit` returns false.
fn scan_line_code(line: &str, mut visit: impl FnMut(usize, u8, usize) -> bool) {
    let mut depth = 0usize;
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    for (offset, &byte) in line.as_bytes().iter().enumerate() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == open {
                quote = None;
            }
            continue;
        }
        if byte == b'#' {
            return;
        }
        if !visit(offset, byte, depth) {
            return;
        }
        match byte {
            b'\'' | b'"' => quote = Some(byte),
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
}

/// Whether `text` holds `name` as a whole identifier, not inside a longer one.
fn text_names_identifier(text: &str, name: &str) -> bool {
    let is_ident = |c: char| crate::analysis::is_name_letter(c) || c == '_';
    text.match_indices(name).any(|(index, _)| {
        !text[..index].chars().next_back().is_some_and(is_ident)
            && !text[index + name.len()..]
                .chars()
                .next()
                .is_some_and(is_ident)
    })
}

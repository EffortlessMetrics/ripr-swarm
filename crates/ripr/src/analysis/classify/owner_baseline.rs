//! #15272: a related test that asserts the owner only at inputs where the
//! changed owner and its base side return the same value is no discriminator,
//! whatever the changed syntax is.
//!
//! `largest(2, 2)` cannot tell `if a > b { a } else { b }` from the swapped
//! arms; `pair(5) == (5, true)` cannot tell `(a, a > 0)` from `(a, a >= 0)`.
//! The predicate lens credits a literal that sits on the changed boundary and
//! the return-value lens credits any reaching exact assertion, so both read
//! `exposed` on a test that passes identically on the two versions.
//!
//! Like the unary-tail (#14815) and literal-condition (#14816) readings, this
//! one reads the diff itself: inside the owner's span the diff must replace
//! exactly the probe's line, and the base-side item
//! [`crate::analysis::diff::verified_base_owner`] establishes must be the
//! current item with that line restored. The infection stage then folds both
//! versions at the related tests' asserted literal calls
//! ([`crate::analysis::test_grip_evidence::owner_change_visibility`]).
//!
//! Withholding only: the reading can turn a credited infection weak, never
//! the reverse, and anything the fold cannot read keeps today's reading. An
//! equivalent rewrite, which no input separates, is not claimed, since the
//! gap statement would send the reader after a test that cannot exist.

mod removed_constant;

use self::removed_constant::Constant;
use super::activation::{UnreadItems, unread_expansion_looked_past};
use super::unary_tail::{
    SoleReplacedLine, another_definition_may_answer_the_name, base_item_is_the_restored_owner,
    sole_replaced_line,
};
use crate::analysis::diff::{ChangedFile, ModuleDeclarations};
use crate::analysis::facts::TestFact as TestSummary;
use crate::analysis::facts::{FunctionImplContext, FunctionSummary};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::test_grip_evidence::{
    RangeChangeVisibility, ReceiverConstructors, UnseenCondition, condition_agrees_at_every_call,
    owner_change_visibility_at_receiver, same_wrapped_literal_count,
};
use crate::domain::{Confidence, Probe, ProbeFamily, StageEvidence, StageState};
use ra_ap_syntax::{AstNode, SyntaxNode, ast, ast::HasAttrs};

pub(in crate::analysis) enum OwnerBaseline {
    AgreeingInputs(String),
    /// #21311: the changed condition gives one answer on both versions at every
    /// call the tests make. Carries one such call.
    AgreeingCondition(UnseenCondition),
    EquivalentRangeCount,
    /// The old owner returned this constant from the replaced line (#21011).
    RemovedConstant(RemovedConstant),
}

/// The constant the replaced line returned, and its spelling there.
pub(in crate::analysis) struct RemovedConstant {
    value: Constant,
    spelled: String,
}

/// Agreement evidence for `owner`, a free function or a method of a named
/// self type, when `probe` is a predicate or return-value change on the one
/// line the diff replaces inside it. The two versions agree either at each
/// asserted input or on the primitive range itself.
///
/// The fold runs first, on the unverified line pairing: establishing the
/// base-side item parses the whole file on both sides, and almost no probe
/// has agreeing inputs to withhold.
pub(in crate::analysis) fn sole_line_owner_baseline(
    probe: &Probe,
    owner: &FunctionSummary,
    tests: &[&TestSummary],
    changed: &ChangedFile,
    index: &RustIndex,
    modules: &ModuleDeclarations,
) -> Option<OwnerBaseline> {
    if !matches!(
        probe.family,
        ProbeFamily::Predicate | ProbeFamily::ReturnValue
    ) || matches!(owner.impl_context, FunctionImplContext::Unknown)
        || tests.is_empty()
        || super::owner_uses_rebound_integer_name(owner, index)
    {
        return None;
    }
    let line = probe.location.line;
    let replaced = sole_replaced_line(owner, changed, line)?;
    let removed_constant = (probe.family == ProbeFamily::ReturnValue)
        .then(|| removed_constant::removed_constant(&replaced))
        .flatten()
        .filter(|value| {
            removed_constant::every_use_pins(&owner.name, value, tests, false).is_some()
        });
    let SoleReplacedLine {
        current,
        old,
        baseline,
        ..
    } = replaced;
    let constructors = receiver_constructors(owner, index);
    let constructors_baseline = receiver_constructors_baseline(owner, index, changed);
    let agreement = if matches!(
        owner_change_visibility_at_receiver(
            owner,
            &baseline,
            tests,
            false,
            constructors.as_ref(),
            constructors_baseline.as_ref(),
            Some(index),
        ),
        RangeChangeVisibility::EveryAssertedInputAgrees(_)
    ) {
        OwnerBaseline::AgreeingInputs(baseline)
    } else if probe.family == ProbeFamily::ReturnValue
        && same_wrapped_literal_count(&owner.body, &baseline)
        && owner_keeps_count_prelude(owner, changed, index)
    {
        OwnerBaseline::EquivalentRangeCount
    } else if probe.family == ProbeFamily::Predicate {
        OwnerBaseline::AgreeingCondition(condition_agrees_at_every_call(
            owner,
            &baseline,
            tests,
            Some(index),
            &|name| unchanged_constant(name, owner, changed, index),
        )?)
    } else {
        OwnerBaseline::RemovedConstant(RemovedConstant {
            value: removed_constant?,
            spelled: old.trim().to_string(),
        })
    };
    base_item_is_the_restored_owner(
        owner,
        changed,
        index,
        modules,
        line,
        (&current, &old),
        unread_items(index, tests),
    )
    .then_some(agreement)
}

/// #21321: the integer that the constant `name` of the owner's file holds on
/// both versions. Its declaration stands on one line that the diff did not add.
fn unchanged_constant(
    name: &str,
    owner: &FunctionSummary,
    changed: &ChangedFile,
    index: &RustIndex,
) -> Option<String> {
    let source = &index.files().get(&owner.file)?.source;
    let declared = |line: &str| {
        let words = ["const", "static"];
        line.trim_end().ends_with(';')
            && line
                .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
                .collect::<Vec<_>>()
                .windows(2)
                .any(|pair| words.contains(&pair[0]) && pair[1] == name)
    };
    let mut lines = source.lines().zip(1..).filter(|(line, _)| declared(line));
    let (_, line) = lines.next().filter(|_| lines.next().is_none())?;
    if changed.added_lines.iter().any(|added| added.line == line) {
        return None;
    }
    let value = crate::analysis::value_resolution::named_constant(source, name);
    Some(value.value()?.to_string())
}

/// #16197: an agreement only withholds credit, so it looks past the unread
/// `include!` the owner-value pin looks past.
fn unread_items(index: &RustIndex, tests: &[&TestSummary]) -> UnreadItems {
    if unread_expansion_looked_past(index, tests) {
        UnreadItems::LookPast
    } else {
        UnreadItems::Refuse
    }
}

/// A custom count without the implicit prelude can select a different range
/// element type. Read the actual owner and its module declarations: a sibling
/// module, comment, string or unrelated attribute cannot change this scope.
fn owner_keeps_count_prelude(
    owner: &FunctionSummary,
    changed: &ChangedFile,
    index: &RustIndex,
) -> bool {
    // The replaced count may also accompany removal of an attribute outside
    // the function. In that case read the base declaration at its original
    // line. A removed comment that merely mentions a flag is harmless.
    if changed.removed_lines.iter().any(|line| {
        ["no_implicit_prelude", "no_core", "prelude_import"]
            .iter()
            .any(|flag| line.text.contains(flag))
    }) {
        let Some(facts) = index.files().get(&owner.file) else {
            return false;
        };
        let Some(lines) =
            crate::analysis::diff::reconstruct_old_lines_with_origins(&facts.source, changed)
        else {
            return false;
        };
        let Some(at) = lines
            .iter()
            .position(|(origin, _)| *origin == Some(owner.start_line))
        else {
            return false;
        };
        let source = lines
            .into_iter()
            .map(|(_, text)| text)
            .collect::<Vec<_>>()
            .join("\n");
        let old_owner = FunctionSummary {
            start_line: at + 1,
            ..owner.clone()
        };
        if !crate::analysis::syntax::SourceSnapshot::new(&source)
            .declaration(&old_owner)
            .is_some_and(|item| scope_keeps_count_prelude(item.syntax()))
        {
            return false;
        }
    }
    let Some(declaration) = index
        .source_syntax
        .get(index, &owner.file)
        .and_then(|snapshot| snapshot.declaration(owner))
    else {
        return false;
    };
    scope_keeps_count_prelude(declaration.syntax())
        && crate::analysis::syntax::enclosing_module_files_where(
            &owner.file,
            |path| index.source_syntax.get(index, path)?.tree(),
            |root| super::call_identity::manifest_confirms_crate_root(index, root),
            |module| scope_keeps_count_prelude(module.syntax()),
        )
        .is_some()
}

fn scope_keeps_count_prelude(node: &SyntaxNode) -> bool {
    fn names_flag(meta: ast::Meta, names: &[&str]) -> bool {
        match meta {
            ast::Meta::PathMeta(meta) => meta
                .path()
                .and_then(|path| path.as_single_name_ref())
                .is_some_and(|path| names.contains(&path.text().trim_start_matches("r#"))),
            ast::Meta::CfgAttrMeta(cfg) => cfg.metas().any(|meta| names_flag(meta, names)),
            _ => false,
        }
    }
    node.ancestors().all(|scope| {
        !scope
            .children()
            .filter_map(ast::Attr::cast)
            .filter_map(|attr| attr.meta())
            .any(|meta| names_flag(meta, &["no_implicit_prelude", "no_core"]))
            && !scope.children().filter_map(ast::Use::cast).any(|import| {
                import
                    .attrs()
                    .filter_map(|attr| attr.meta())
                    .any(|meta| names_flag(meta, &["prelude_import"]))
            })
    })
}

/// #18865: the constructors of the owner's self type that the fold may read a
/// receiver through, when the owner's own file establishes them.
fn receiver_constructors(
    owner: &FunctionSummary,
    index: &RustIndex,
) -> Option<ReceiverConstructors> {
    // The index read is left alone unless the owner reads a receiver field.
    if !owner.body.as_str().contains("self.") {
        return None;
    }
    let file = index.files().get(&owner.file)?;
    ReceiverConstructors::beside_owner(&file.source, owner)
}

fn receiver_constructors_baseline(
    owner: &FunctionSummary,
    index: &RustIndex,
    changed: &crate::analysis::diff::ChangedFile,
) -> Option<ReceiverConstructors> {
    if !owner.body.as_str().contains("self.") {
        return None;
    }
    let file = index.files().get(&owner.file)?;
    let baseline = crate::analysis::diff::reconstruct_old_source(&file.source, changed)?;
    ReceiverConstructors::beside_owner(&baseline, owner)
}

const REMOVED_CONSTANT_PREFIX: &str = "The replaced line returned ";

impl OwnerBaseline {
    /// The missing check and the next step when `infect` is the weak reading
    /// of a [`Self::RemovedConstant`].
    pub(in crate::analysis) fn removed_constant_guidance(
        &self,
        infect: &StageEvidence,
    ) -> Option<(String, String)> {
        let Self::RemovedConstant(RemovedConstant { spelled, .. }) = self else {
            return None;
        };
        infect.summary.starts_with(REMOVED_CONSTANT_PREFIX).then(|| {
            (
                format!(
                    "No test expects a result other than `{spelled}`, which the replaced line returned"
                ),
                format!(
                    "Add a test whose input gives a result other than `{spelled}` and assert that result; the replaced line returned `{spelled}`, so the present tests pass on both versions."
                ),
            )
        })
    }
}

/// The weak infection that replaces a credited one when every related test
/// asserts the owner where both versions agree, or when the changed count
/// itself operates on an identical primitive range.
pub(in crate::analysis) fn agreeing_inputs_infection(
    owner: &FunctionSummary,
    baseline: &OwnerBaseline,
    tests: &[&TestSummary],
    owner_has_other_callers: bool,
    index: &RustIndex,
    owner_file_changed: Option<&crate::analysis::diff::ChangedFile>,
) -> Option<StageEvidence> {
    let reason = match baseline {
        OwnerBaseline::EquivalentRangeCount if !owner_has_other_callers => {
            "Both versions count the same primitive range after the endpoint literals are converted to their element type, so the return value is unchanged".to_owned()
        }
        OwnerBaseline::AgreeingCondition(UnseenCondition::SameResult(call))
            if !owner_has_other_callers =>
        {
            format!("Every related test expects a value that the owner returns with the changed condition and with its baseline (for example `{call}`), so no test input shows the difference")
        }
        OwnerBaseline::AgreeingCondition(UnseenCondition::SameAnswer(call))
            if !owner_has_other_callers =>
        {
            format!("Every related test calls the owner only with literal inputs at which the changed condition and its baseline give the same answer (for example `{call}`), so no test input reaches a difference")
        }
        OwnerBaseline::AgreeingCondition(_) => return None,
        OwnerBaseline::EquivalentRangeCount if !owner_has_other_callers => {
            "Both versions count the same primitive range after the endpoint literals are converted to their element type, so the return value is unchanged".to_owned()
        }
        OwnerBaseline::EquivalentRangeCount => return None,
        OwnerBaseline::RemovedConstant(RemovedConstant { value, spelled }) => {
            let pin = removed_constant::every_use_pins(
                &owner.name,
                value,
                tests,
                owner_has_other_callers,
            )?;
            format!("{REMOVED_CONSTANT_PREFIX}`{spelled}`, and every related test expects that same value (for example `{pin}`), so the tests pass on both versions; no test input reaches a difference")
        }
        OwnerBaseline::AgreeingInputs(baseline) => {
            let constructors = receiver_constructors(owner, index);
            let constructors_baseline = owner_file_changed
                .and_then(|changed| receiver_constructors_baseline(owner, index, changed));
            let RangeChangeVisibility::EveryAssertedInputAgrees(call) =
                owner_change_visibility_at_receiver(
                    owner,
                    baseline,
                    tests,
                    owner_has_other_callers,
                    constructors.as_ref(),
                    constructors_baseline.as_ref(),
                    Some(index),
                )
            else {
                return None;
            };
            format!("Every related test asserts the owner only at literal inputs where the changed owner and its baseline evaluate to the same value (for example `{call}`), so no test input reaches a difference")
        }
    };
    // Last, since it scans the index: the bare call must name this owner.
    if another_definition_may_answer_the_name(owner, index, unread_items(index, tests)) {
        return None;
    }
    Some(StageEvidence::new(
        StageState::Weak,
        Confidence::Medium,
        reason,
    ))
}

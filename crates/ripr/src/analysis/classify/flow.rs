use super::super::rust_index::{FunctionSummary, RustIndex};
use super::propagation_witness::{
    PropagationWitnessV1, complete_direct_witness, flow_sink_identity,
    is_direct_collection_state_write, valid_owner_bound_partial_witness,
};
use super::text::{
    changed_error_variant, exact_error_variant, question_mark_error_variant, spells_result_err,
};
use crate::domain::*;

mod deferred_body;
mod returned_path;

pub(in crate::analysis) fn propagation_evidence(
    probe: &Probe,
    flow_sinks: &[FlowSinkFact],
) -> StageEvidence {
    if matches!(probe.family, ProbeFamily::StaticUnknown) {
        return StageEvidence::new(
            StageState::Unknown,
            Confidence::Low,
            "No propagation model is available for this changed syntax",
        );
    }

    if let Some(sink) = flow_sinks
        .iter()
        .find(|sink| sink.kind != FlowSinkKind::Unknown)
    {
        StageEvidence::new(
            StageState::Yes,
            Confidence::Medium,
            format!(
                "Changed behavior appears to influence {}: {}",
                sink.kind.label(),
                sink.text
            ),
        )
    } else {
        StageEvidence::new(
            StageState::Unknown,
            Confidence::Low,
            "Propagation is not statically obvious from syntax-first analysis",
        )
    }
}

/// Production propagation gate for PR-B's bounded direct sink slice.  The
/// legacy helper above remains available to characterization tests and to
/// effect-family callers; only this path can upgrade direct return/error/field
/// sinks from syntax evidence to `Yes`.
pub(in crate::analysis) fn propagation_evidence_with_witness(
    probe: &Probe,
    flow_sinks: &[FlowSinkFact],
    witness: Option<&PropagationWitnessV1>,
) -> StageEvidence {
    if matches!(probe.family, ProbeFamily::StaticUnknown) {
        return propagation_evidence(probe, flow_sinks);
    }

    let sink = if let Some(witness) = witness {
        flow_sinks.iter().find(|sink| {
            sink.owner.as_ref() == Some(&witness.behavior.owner)
                && sink.kind.as_str() == witness.sink.kind
                && flow_sink_identity(&sink.text) == witness.sink.identity
        })
    } else {
        flow_sinks
            .iter()
            .find(|sink| sink.kind != FlowSinkKind::Unknown)
    };

    let Some(sink) = sink else {
        if !flow_sinks
            .iter()
            .any(|sink| sink.kind != FlowSinkKind::Unknown)
        {
            return propagation_evidence(probe, flow_sinks);
        }
        return StageEvidence::new(
            StageState::Weak,
            Confidence::Low,
            "No complete owner-bound propagation witness found for direct sink".to_string(),
        );
    };

    if requires_complete_direct_witness(probe, sink) {
        if sink.owner.as_ref() == probe.owner.as_ref()
            && complete_direct_witness(probe, witness)
            && witness.is_some_and(|witness| {
                witness.sink.kind == sink.kind.as_str()
                    && witness.sink.identity == flow_sink_identity(&sink.text)
            })
        {
            return StageEvidence::new(
                StageState::Yes,
                Confidence::High,
                format!(
                    "Complete propagation witness reaches {}: {}",
                    sink.kind.label(),
                    sink.text
                ),
            );
        }
        let summary = if !valid_owner_bound_partial_witness(probe, witness) {
            format!(
                "No complete owner-bound propagation witness found for {}: {}",
                sink.kind.label(),
                sink.text
            )
        } else {
            format!(
                "Propagation witness is incomplete for {}: {}",
                sink.kind.label(),
                sink.text
            )
        };
        return StageEvidence::new(StageState::Weak, Confidence::Low, summary);
    }

    propagation_evidence(probe, flow_sinks)
}

fn requires_complete_direct_witness(probe: &Probe, sink: &FlowSinkFact) -> bool {
    let value_direct = matches!(
        sink.kind,
        FlowSinkKind::ReturnValue | FlowSinkKind::ErrorVariant | FlowSinkKind::StructField
    ) && integrated_direct_family(&probe.family);
    value_direct || is_direct_collection_state_write(probe, sink)
}

fn integrated_direct_family(family: &ProbeFamily) -> bool {
    matches!(
        family,
        ProbeFamily::ReturnValue | ProbeFamily::ErrorPath | ProbeFamily::FieldConstruction
    )
}

/// #21796: whether the return sink of `probe` is an enum variant on a line of
/// its own whose `==` may take the other version's value for it. An exact pin
/// then says nothing about the change, so the caller reads the sink as unknown.
pub(in crate::analysis) fn returned_variant_compares_leniently(
    probe: &Probe,
    owner: Option<&FunctionSummary>,
    index: &RustIndex,
) -> bool {
    let returned = match probe.family {
        ProbeFamily::Predicate => returned_path::condition_selects_variant(probe, owner),
        ProbeFamily::ReturnValue => returned_path::changed_variant_returned(probe, owner),
        _ => None,
    };
    returned.zip(owner).is_some_and(|(returned, owner)| {
        super::custom_eq::returned_variant_may_compare_leniently(
            &returned.text,
            super::impl_self_type_name(&owner.id.0).as_deref(),
            index,
        )
    })
}

/// #21796: the enum variant the changed line of `probe` returns on a line of
/// its own, and the type a `Self` there stands for.
pub(in crate::analysis) fn changed_returned_variant(
    probe: &Probe,
    owner: Option<&FunctionSummary>,
) -> Option<(String, Option<String>)> {
    if !matches!(probe.family, ProbeFamily::ReturnValue) {
        return None;
    }
    let returned = returned_path::changed_variant_returned(probe, owner)?;
    Some((returned.text, super::impl_self_type_name(&owner?.id.0)))
}

/// A paired whole-function arm already carries the parser's return location.
pub(in crate::analysis) fn diff_flow_sinks(
    probe: &Probe,
    owner: Option<&FunctionSummary>,
    paired_whole_function_arm: bool,
) -> Vec<FlowSinkFact> {
    if paired_whole_function_arm && !constructs_result_error(&probe.expression) {
        return vec![flow_sink(
            FlowSinkKind::ReturnValue,
            return_sink_text(&probe.expression),
            probe.location.line,
            owner.map(|function| function.id.clone()),
        )];
    }
    local_flow_sinks(probe, owner)
}

pub(in crate::analysis) fn local_flow_sinks(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
) -> Vec<FlowSinkFact> {
    let owner = owner_fn.map(|function| function.id.clone());
    let mut sinks = match probe.family {
        ProbeFamily::StaticUnknown => vec![flow_sink(
            FlowSinkKind::Unknown,
            "unknown sink",
            probe.location.line,
            owner.clone(),
        )],
        // #18694: an error built inside a closure or `async` block is that
        // body's value; the owner may never run it, so the owner's exit pins
        // cannot witness it.
        ProbeFamily::ErrorPath
            if deferred_body::error_built_in_closure_or_async_block(probe, owner_fn) =>
        {
            vec![flow_sink(
                FlowSinkKind::Unknown,
                "error value is built in a closure or async block, not returned by the owner; propagation unknown",
                probe.location.line,
                owner.clone(),
            )]
        }
        ProbeFamily::ErrorPath => vec![flow_sink(
            FlowSinkKind::ErrorVariant,
            error_path_sink_text(probe, owner_fn),
            probe.location.line,
            owner.clone(),
        )],
        ProbeFamily::SideEffect | ProbeFamily::CallDeletion => {
            // A discarded value (`drop(Err::<(), E>(E::X))`, `let _ = ..`)
            // propagates nowhere, whatever it constructs, so the discard is
            // read before any error or return sink (#7063 review).
            if value_is_swallowed(&probe.expression) {
                vec![flow_sink(
                    FlowSinkKind::Unknown,
                    "value is discarded at the call-chain tail; propagation unknown",
                    probe.location.line,
                    owner.clone(),
                )]
            } else if constructs_result_error(&probe.expression) {
                vec![flow_sink(
                    FlowSinkKind::ErrorVariant,
                    result_error_text(&probe.expression),
                    probe.location.line,
                    owner.clone(),
                )]
            } else if probe.expression.starts_with("return ")
                || probe.expression.contains("Ok(")
                || probe.expression.contains("Some(")
            {
                vec![flow_sink(
                    FlowSinkKind::ReturnValue,
                    return_sink_text(&probe.expression),
                    probe.location.line,
                    owner.clone(),
                )]
            } else if is_non_escaping_effect(&probe.expression, owner_fn) {
                vec![flow_sink(
                    FlowSinkKind::Unknown,
                    "effect does not escape the function scope; propagation unknown",
                    probe.location.line,
                    owner.clone(),
                )]
            } else {
                vec![flow_sink(
                    effect_sink_kind(&probe.expression),
                    call_effect_text(&probe.expression),
                    probe.location.line,
                    owner.clone(),
                )]
            }
        }
        ProbeFamily::FieldConstruction => vec![flow_sink(
            FlowSinkKind::StructField,
            field_sink_text(&probe.expression),
            probe.location.line,
            owner.clone(),
        )],
        ProbeFamily::MatchArm => vec![match_arm_sink(probe, owner_fn, owner.clone())],
        ProbeFamily::ReturnValue => vec![return_value_sink(probe, owner_fn, owner.clone())],
        ProbeFamily::Predicate => predicate_flow_sinks(probe, owner_fn, owner.clone()),
    };

    sinks.sort_by(|a, b| {
        a.kind
            .as_str()
            .cmp(b.kind.as_str())
            .then(a.line.cmp(&b.line))
            .then(a.text.cmp(&b.text))
    });
    sinks.dedup_by(|a, b| a.kind == b.kind && a.line == b.line && a.text == b.text);
    sinks
}

fn predicate_flow_sinks(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    owner: Option<SymbolId>,
) -> Vec<FlowSinkFact> {
    // #10875: the comparison's value is bound by a `let` nothing reads, so no
    // later return, error or field can depend on it.
    if let Some(binding) = dead_let_bound_comparison(probe, owner_fn) {
        return vec![flow_sink(
            FlowSinkKind::Unknown,
            format!("binding `{binding}` is never read; propagation unknown"),
            probe.location.line,
            owner,
        )];
    }
    if let Some(error) = first_error_return(owner_fn, probe.location.line) {
        return vec![flow_sink(
            FlowSinkKind::ErrorVariant,
            result_error_text(&error.text),
            error.line,
            owner,
        )];
    }
    // A statement `if` whose arms do the same thing cannot decide any value
    // the function produces, however the tail then uses it (#10880).
    if statement_if_arms_repeat(owner_fn, probe.location.line) {
        return Vec::new();
    }
    // RIPR-SPEC-0265 rule 3: a comparison that is the whole closure body of
    // an admitted iterator-adaptor tail decides, per element, what the tail
    // (the owner's whole body) returns.
    if let Some((owner_fn, tail)) = owner_fn.and_then(|function| {
        super::owner_pin::closure_adaptor::owner_adaptor_tail(function)
            .filter(|tail| tail.closure_body_is(&probe.expression))
            .map(|tail| (function, tail))
    }) {
        return vec![flow_sink(
            FlowSinkKind::ReturnValue,
            tail.tail.clone(),
            owner_fn.start_line + tail.tail_line_offset,
            owner,
        )];
    }
    if let Some(tail) = predicate_as_owner_tail(probe, owner_fn) {
        return vec![flow_sink(
            FlowSinkKind::ReturnValue,
            tail.text,
            tail.line,
            owner,
        )];
    }
    if let Some(tail) = predicate_in_returned_tuple_tail(probe, owner_fn) {
        return vec![flow_sink(
            FlowSinkKind::ReturnValue,
            return_sink_text(&tail.text),
            tail.line,
            owner,
        )];
    }
    if let Some(branch) = tail_if_branch_value(probe, owner_fn) {
        return vec![flow_sink(
            FlowSinkKind::ReturnValue,
            branch.text,
            branch.line,
            owner,
        )];
    }
    // An `if` that sets a local which the function returns (#21472).
    if let Some((function, local)) = owner_fn.and_then(|function| {
        super::returned_local::local_changed_under(&function.body, &probe.expression)
            .map(|local| (function, local))
    }) {
        return vec![flow_sink(
            FlowSinkKind::ReturnValue,
            local,
            tail_line(function),
            owner,
        )];
    }
    if let Some(branch) = tail_if_parameter_branches(probe, owner_fn) {
        return vec![flow_sink(
            FlowSinkKind::ReturnValue,
            branch.text,
            branch.line,
            owner,
        )];
    }
    if let Some(branch) = returned_path::condition_selects_variant(probe, owner_fn) {
        return vec![flow_sink(
            FlowSinkKind::ReturnValue,
            branch.text,
            branch.line,
            owner,
        )];
    }
    if predicate_branch_side_effect_only(owner_fn, probe.location.line) {
        return Vec::new();
    }
    if let Some(return_fact) = nearest_return(owner_fn, probe.location.line)
        && let Some(owner_fn) = owner_fn
        && deferred_body::predicate_return_matches_probe_enclosure(
            probe,
            owner_fn,
            return_fact.line,
        )
    {
        return vec![flow_sink(
            FlowSinkKind::ReturnValue,
            return_sink_text(&return_fact.text),
            return_fact.line,
            owner,
        )];
    }
    let operands = predicate_operand_tokens(&probe.expression);
    if let Some(field) = first_field_construction(owner_fn, probe.location.line, &operands) {
        return vec![flow_sink(
            FlowSinkKind::StructField,
            field_sink_text(&field.text),
            field.line,
            owner,
        )];
    }
    if let Some(branch) = next_branch_value(owner_fn, probe.location.line, &operands)
        && let Some(owner_fn) = owner_fn
        && deferred_body::predicate_return_matches_probe_enclosure(probe, owner_fn, branch.line)
    {
        return vec![flow_sink(
            FlowSinkKind::ReturnValue,
            branch.text,
            branch.line,
            owner,
        )];
    }
    // #21446: the condition that alone decides which elements a loop or a chain
    // counts or collects reaches the count or the list that the owner returns.
    if let Some(owner_fn) = owner_fn
        && let Some(result) = crate::analysis::test_grip_evidence::list_result_of_condition(
            &owner_fn.body,
            probe.expression.trim(),
        )
    {
        return vec![flow_sink(
            FlowSinkKind::ReturnValue,
            return_sink_text(&result),
            probe.location.line,
            owner,
        )];
    }
    Vec::new()
}

/// The binding name (`_` for a wildcard) when the changed line is exactly one
/// `let <name>[: T] = <comparison>;` statement in the probe's owner and that
/// name occurs nowhere else in the owner, so the comparison's value is dead.
///
/// Fails closed: the initializer must be the bare comparison (a call or other
/// wrapper may act on it), the pattern a plain identifier or `_`, and any other
/// occurrence of the identifier in the owner text, including a shadowing
/// rebind, a macro or closure body, an inline format argument or a comment,
/// counts as a use. The scan is over the raw owner text, not a masked copy,
/// so string-embedded `{name}` captures are uses too.
fn dead_let_bound_comparison(probe: &Probe, owner_fn: Option<&FunctionSummary>) -> Option<String> {
    use crate::analysis::syntax::parse_clean_source_file;
    use ra_ap_syntax::{
        AstNode,
        ast::{self, HasName},
    };

    let owner = owner_fn?;
    if probe.owner.as_ref() != Some(&owner.id) || !probe.location.file.ends_with(&owner.file) {
        return None;
    }
    let code = |text: &str| {
        crate::analysis::language::mask_rust_comments_and_strings(text)
            .trim()
            .to_string()
    };
    let expression = code(&probe.expression);
    let offset = probe.location.line.checked_sub(owner.start_line)?;
    let parse = parse_clean_source_file(&owner.body)?;
    let mut lets = parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::LetStmt::cast)
        .filter(|statement| {
            let start = usize::from(statement.syntax().text_range().start());
            owner.body.get(..start).is_some_and(|before| {
                before.bytes().filter(|byte| *byte == b'\n').count() == offset
            })
        });
    let statement = lets.next()?;
    if lets.next().is_some()
        || statement.let_else().is_some()
        || statement.syntax().text().to_string().contains('\n')
    {
        return None;
    }
    let mut initializer = statement.initializer()?;
    while let ast::Expr::ParenExpr(parenthesized) = initializer.clone() {
        initializer = parenthesized.expr()?;
    }
    if let ast::Expr::TupleExpr(tuple) = &initializer {
        let line = owner.body.lines().nth(offset)?;
        let matching_field = tuple.fields().find(|field| {
            predicate_comparison_matches_probe(
                probe,
                field,
                owner,
                probe.location.line,
                &expression,
                &code,
            )
        })?;
        if !comparison_expression_effect_free(&matching_field)
            || code(line).matches(expression.as_str()).count() != 1
        {
            return None;
        }
        return match statement.pat()? {
            ast::Pat::WildcardPat(_) => Some("_".to_string()),
            ast::Pat::IdentPat(ident)
                if ident.ref_token().is_none() && ident.at_token().is_none() =>
            {
                let name = ident.name()?.text().to_string();
                if name.starts_with("r#") {
                    return None;
                }
                let bytes = owner.body.as_bytes();
                let uses = owner
                    .body
                    .match_indices(name.as_str())
                    .filter(|(start, text)| {
                        let before_ok = *start == 0
                            || !bytes
                                .get(start - 1)
                                .is_some_and(|byte| is_ident_byte(*byte));
                        let after_ok = !bytes
                            .get(start + text.len())
                            .is_some_and(|byte| is_ident_byte(*byte));
                        before_ok && after_ok
                    })
                    .count();
                (uses == 1).then_some(name)
            }
            _ => None,
        };
    }
    let ast::Expr::BinExpr(binary) = &initializer else {
        return None;
    };
    if !matches!(binary.op_kind(), Some(ast::BinaryOp::CmpOp(_))) {
        return None;
    }
    let comparison = code(&initializer.syntax().text().to_string());
    // The probe is the comparison itself or the whole `let` statement; a larger
    // expression that merely encloses the `let` (a block condition) is that
    // expression's own sink, not this binding's.
    let statement_text = code(&statement.syntax().text().to_string());
    let probe_text = expression.trim_end_matches(';').trim_end();
    if probe_text.is_empty()
        || (probe_text != comparison.trim_end_matches(';').trim_end()
            && probe_text != statement_text.trim_end_matches(';').trim_end())
    {
        return None;
    }
    if !comparison_expression_effect_free(&initializer) {
        return None;
    }
    // The same comparison text elsewhere on the line (an `if` condition ahead
    // of the `let`) may be the changed probe, so the line must hold it once.
    let line = owner.body.lines().nth(offset)?;
    if code(line).matches(comparison.as_str()).count() != 1 {
        return None;
    }
    match statement.pat()? {
        ast::Pat::WildcardPat(_) => Some("_".to_string()),
        ast::Pat::IdentPat(ident) if ident.ref_token().is_none() && ident.at_token().is_none() => {
            let name = ident.name()?.text().to_string();
            // `r#flag` is read as plain `flag`, a spelling the scan below
            // would not count.
            if name.starts_with("r#") {
                return None;
            }
            let bytes = owner.body.as_bytes();
            let uses = owner
                .body
                .match_indices(name.as_str())
                .filter(|(start, text)| {
                    let before_ok = *start == 0
                        || !bytes
                            .get(start - 1)
                            .is_some_and(|byte| is_ident_byte(*byte));
                    let after_ok = !bytes
                        .get(start + text.len())
                        .is_some_and(|byte| is_ident_byte(*byte));
                    before_ok && after_ok
                })
                .count();
            (uses == 1).then_some(name)
        }
        _ => None,
    }
}

/// The line of the last code before the function's closing brace.
fn tail_line(function: &FunctionSummary) -> usize {
    let masked = crate::analysis::extract::mask_comments_and_strings(&function.body);
    let before_brace = masked.trim_end().trim_end_matches('}').trim_end();
    function.start_line + before_brace.matches('\n').count()
}

/// Whether the plain `if` / `else` that starts on `probe_line` (one line or
/// rustfmt layout) has two text-identical arm bodies, so which arm runs is
/// unobservable for every input. Mirrors the repeat rule of the tail-`if` form
/// (#9843) for arms that are statements (`r = 1;`) rather than a tail value.
/// An `else if` ladder is not read: a later arm can still differ from the
/// first for some inputs. Anything unbalanced or unrecognised answers no,
/// which leaves the existing sink selection as it is.
fn statement_if_arms_repeat(owner_fn: Option<&FunctionSummary>, probe_line: usize) -> bool {
    let Some(function) = owner_fn else {
        return false;
    };
    let masked = crate::analysis::extract::mask_comments_and_strings(&function.body);
    let raw = function.body.as_ref();
    if masked.len() != raw.len() {
        return false;
    }
    let line_start: usize = masked
        .split_inclusive('\n')
        .take(probe_line.saturating_sub(function.start_line))
        .map(str::len)
        .sum();
    let from_line = &masked[line_start..];
    let line = from_line.lines().next().unwrap_or("");
    if !line.trim_start().starts_with("if ") {
        return false;
    }
    let mut cursor = line_start + from_line.find("if ").unwrap_or(0);
    let mut arms: Vec<String> = Vec::new();
    loop {
        let Some(open) = masked[cursor..].find('{').map(|at| cursor + at) else {
            return false;
        };
        let Some((body, end)) = braced_block_range(&masked[open..]) else {
            return false;
        };
        let text: String = raw[open + body.start..open + body.end]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        arms.push(text);
        cursor = open + end;
        let rest = masked[cursor..].trim_start();
        let Some(after_else) = rest.strip_prefix("else") else {
            break;
        };
        cursor = masked.len() - after_else.len();
        let after_else = after_else.trim_start();
        // An `else if` makes a ladder (or an `if` with no final `else`), whose
        // arms can differ for some inputs; only a bare `else {` closes a pair.
        if !after_else.starts_with('{') {
            return false;
        }
    }
    matches!(arms.as_slice(), [then_arm, else_arm]
        if !then_arm.is_empty() && then_arm == else_arm && !branch_is_diverging(then_arm))
}

/// The declared name of one generic parameter item (`E: From<X>` -> `E`,
/// `const N: usize` -> `N`); `None` for a lifetime or an empty item.
fn generic_item_name(item: &str) -> Option<&str> {
    let item = item.trim();
    let item = item.strip_prefix("const ").unwrap_or(item).trim_start();
    if item.starts_with('\'') {
        return None;
    }
    let end = item
        .find(|character: char| !(crate::analysis::is_name_letter(character) || character == '_'))
        .unwrap_or(item.len());
    (end > 0).then(|| &item[..end])
}

/// Identifier-like tokens (`amount`, `threshold`, …) referenced by a predicate
/// expression such as `amount >= threshold`. Used to require that a forward
/// text scan for a flow sink only credits a line that plausibly derives from
/// the changed predicate, instead of the first colon- or value-shaped line
/// found anywhere later in the function body regardless of relevance.
fn predicate_operand_tokens(expression: &str) -> Vec<String> {
    expression
        .split(|ch: char| !crate::analysis::is_name_letter(ch) && ch != '_')
        .filter(|token| !token.is_empty())
        .filter(|token| {
            token
                .chars()
                .next()
                .is_some_and(|ch| ch == '_' || ch.is_alphabetic())
        })
        .filter(|token| !token.chars().all(|ch| ch == '_'))
        .map(str::to_string)
        .collect()
}

/// Whether `text` references `token` as a whole identifier (not merely a
/// substring of a longer identifier).
fn contains_operand_token(text: &str, token: &str) -> bool {
    if token.is_empty() {
        return false;
    }
    text.match_indices(token).any(|(start, _)| {
        let end = start.saturating_add(token.len());
        let before_ok = start == 0
            || !text
                .as_bytes()
                .get(start - 1)
                .is_some_and(|byte| is_ident_byte(*byte));
        let after_ok = end >= text.len()
            || !text
                .as_bytes()
                .get(end)
                .is_some_and(|byte| is_ident_byte(*byte));
        before_ok && after_ok
    })
}

fn is_ident_byte(byte: u8) -> bool {
    (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_'
}

fn return_value_sink(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    owner: Option<SymbolId>,
) -> FlowSinkFact {
    return_value_reading(probe, owner_fn, owner).0
}

/// #13037 review: whether the return sink of `probe` is the bare-name tail
/// reading. That reading sees only the new-side owner, so the classifier
/// asks the shared owner's gate decision
/// ([`crate::analysis::diff::owner_may_be_swapped`], #15104) for these
/// probes, as it does for the legacy constant-tail edge: a `cfg` twin the
/// tests run instead would otherwise be credited through this owner's tail.
pub(in crate::analysis) fn returns_bare_name_tail(probe: &Probe, owner: &FunctionSummary) -> bool {
    probe.family == ProbeFamily::ReturnValue && return_value_reading(probe, Some(owner), None).1
}

/// The return sink, and whether the bare-name tail rule produced it.
fn return_value_reading(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    owner: Option<SymbolId>,
) -> (FlowSinkFact, bool) {
    if constructs_result_error(&probe.expression) {
        return (
            flow_sink(
                FlowSinkKind::ErrorVariant,
                result_error_text(&probe.expression),
                probe.location.line,
                owner,
            ),
            false,
        );
    }
    // #7100: the payload line of a multi-line `return Err(..)` holds only the
    // payload, so the line alone does not read as an error construction and
    // the nearest later return (an unrelated `Ok(..)` tail) was named instead.
    // The sink text is the payload, as the error-path probe on the same line
    // reads it, so both probes share one error identity.
    if is_multi_line_err_payload(probe, owner_fn) {
        return (
            flow_sink(
                FlowSinkKind::ErrorVariant,
                result_error_text(&probe.expression),
                probe.location.line,
                owner,
            ),
            false,
        );
    }
    if let Some(return_fact) = nearest_return(owner_fn, probe.location.line) {
        // #15274: an arm value of a one-line tail `if` (`if c { None } else
        // { None }`) is itself the returned value, as it is when rustfmt puts
        // the arm on a line of its own; the whole `if` on the line is not.
        // A whole function on the line is read here only as a standalone
        // `if`: its paired arm edit already carries the arm's sink
        // (`diff_flow_sinks`), and an unpaired probe spelled like an arm (a
        // guard operand `Some(3)` beside a `{ Some(3) }` arm) must not borrow
        // that arm's sink (#15529).
        if return_fact.line == probe.location.line
            && return_fact.text.trim_start().starts_with("if ")
            && inline_tail_if_has_arm(&return_fact.text, &probe.expression)
        {
            return (
                flow_sink(
                    FlowSinkKind::ReturnValue,
                    return_sink_text(&probe.expression),
                    probe.location.line,
                    owner,
                ),
                false,
            );
        }
        return (
            flow_sink(
                FlowSinkKind::ReturnValue,
                return_sink_text(&return_fact.text),
                return_fact.line,
                owner,
            ),
            false,
        );
    }
    // RIPR-SPEC-0370: a changed `for` range bound reaches the returned
    // accumulator local.
    if let Some(function) = owner_fn
        && let Some(offset) = probe.location.line.checked_sub(function.start_line)
        && let Some(bound) =
            crate::analysis::syntax::loop_accumulator::loop_range_bound_at(&function.body, offset)
    {
        return (
            flow_sink(
                FlowSinkKind::ReturnValue,
                return_sink_text(&bound.local),
                probe.location.line,
                owner,
            ),
            false,
        );
    }
    // RIPR-SPEC-0360: a zero-initialized accumulator the owner returns as its
    // tail carries the update's change to the return.
    if let Some(function) = owner_fn
        && let Some(offset) = probe.location.line.checked_sub(function.start_line)
        && let Some(accumulator) =
            crate::analysis::syntax::loop_accumulator::loop_accumulator_at(&function.body, offset)
    {
        return (
            flow_sink(
                FlowSinkKind::ReturnValue,
                return_sink_text(&accumulator.local),
                probe.location.line,
                owner,
            ),
            false,
        );
    }
    // #21084: `true` or `false` that is the owner's whole body is the returned
    // value, as `None` or `0` there is.
    if owner_fn.is_some_and(|function| {
        super::owner_pin::constant_body::is_the_whole_boolean_body(&probe.expression, function)
    }) {
        return (
            flow_sink(
                FlowSinkKind::ReturnValue,
                return_sink_text(&probe.expression),
                probe.location.line,
                owner,
            ),
            false,
        );
    }
    if !is_obvious_return_expression(&probe.expression) {
        // #15274: a comparison that is the owner's whole tail is the returned
        // value whatever its operands spell (`n >= LIMIT` has no literal,
        // call or arithmetic), as its predicate twin on the same line reads
        // it. An expression that spells a value keeps the sink below.
        if let Some(tail) = predicate_as_owner_tail(probe, owner_fn)
            && is_ordering_comparison(&tail.text)
            && owner_fn
                .is_some_and(|function| compares_one_parameter_to_items(&tail.text, function))
        {
            return (
                flow_sink(FlowSinkKind::ReturnValue, tail.text, tail.line, owner),
                false,
            );
        }
        // #13037: a bare name the owner returns as its tail (`amount` in the
        // `else` of the tail `if`, `out` ending a method) is the returned
        // value itself, so the change reaches the return. Only the sink
        // moves: whether a test pins that branch stays with the readers.
        // #21796: a returned `Enum::Variant` on a line of its own is the same.
        if let Some(tail) = bare_name_returned_tail(probe, owner_fn)
            .or_else(|| returned_path::changed_variant_returned(probe, owner_fn))
        {
            return (
                flow_sink(FlowSinkKind::ReturnValue, tail.text, tail.line, owner),
                true,
            );
        }
        return (
            flow_sink(
                FlowSinkKind::Unknown,
                "unknown sink",
                probe.location.line,
                owner,
            ),
            false,
        );
    }
    (
        flow_sink(
            FlowSinkKind::ReturnValue,
            return_sink_text(&probe.expression),
            probe.location.line,
            owner,
        ),
        false,
    )
}

/// #15274: whether `returned` is one `if`/`else` (no `else if`) whose
/// then-arm or else-arm block holds only `arm` as its value.
pub(in crate::analysis) fn inline_tail_if_has_arm(returned: &str, arm: &str) -> bool {
    use ra_ap_syntax::{AstNode, ast};

    let arm = arm.trim();
    let Some((if_expr, _)) = inline_tail_if(returned) else {
        return false;
    };
    let Some(ast::ElseBranch::Block(else_block)) = if_expr.else_branch() else {
        return false;
    };
    let only_value = |block: ast::BlockExpr| {
        block.stmt_list().and_then(|list| {
            if list.statements().next().is_some() {
                return None;
            }
            list.tail_expr()
                .map(|value| value.syntax().text().to_string())
        })
    };
    [
        if_expr.then_branch().and_then(only_value),
        only_value(else_block),
    ]
    .into_iter()
    .flatten()
    .any(|value| value.trim() == arm)
}

/// Parse one standalone tail `if` or a whole single-line function whose body
/// contains only that tail. The offset accounts for the synthetic wrapper.
fn inline_tail_if(line: &str) -> Option<(ra_ap_syntax::ast::IfExpr, usize)> {
    use crate::analysis::syntax::parse_clean_source_file;
    use ra_ap_syntax::{AstNode, ast};

    let line = line.trim();
    if line.contains('\n') || !line.contains("else") {
        return None;
    }
    let (parse, offset) = if line.starts_with("if ") {
        const WRAPPER: &str = "fn __ripr_tail() { ";
        (
            parse_clean_source_file(&format!("{WRAPPER}{line}\n}}"))?,
            WRAPPER.len(),
        )
    } else if line.contains("fn ") && line.contains("if ") {
        (parse_clean_source_file(line)?, 0)
    } else {
        return None;
    };
    let root = parse.tree();
    let mut items = root.syntax().children();
    let function = items.next().and_then(ast::Fn::cast)?;
    if items.next().is_some() {
        return None;
    }
    let list = function.body()?.stmt_list()?;
    if list.statements().next().is_some() {
        return None;
    }
    let ast::Expr::IfExpr(expr) = list.tail_expr()? else {
        return None;
    };
    Some((expr, offset))
}

/// A synthetic old line can be replaced with the actual old line only when
/// their entire difference is inside the condition. This preserves both
/// old arm values and the surrounding function signature.
pub(super) fn inline_tail_if_condition_context(line: &str) -> Option<(&str, &str)> {
    use ra_ap_syntax::AstNode;
    let line = line.trim();
    let (expr, offset) = inline_tail_if(line)?;
    let range = expr.condition()?.syntax().text_range();
    Some((
        line.get(..usize::from(range.start()).checked_sub(offset)?)?,
        line.get(usize::from(range.end()).checked_sub(offset)?..)?,
    ))
}

/// Whether a comparison tail orders its operands (`<`, `<=`, `>`, `>=`). An
/// ordering has a boundary, and the boundary readers downstream hold a
/// returned ordering to it: a test far from the boundary stays
/// `weakly_exposed`. An equality over names has none, so `a == b` rewritten
/// as `b == a` would be credited by any truth assertion on the owner, such as
/// a reflexivity loop (verdict-corpus case `grid-equality-property`).
fn is_ordering_comparison(expression: &str) -> bool {
    expression.contains(['<', '>'])
        && !["<<", ">>", "->", "=>", "::<"]
            .iter()
            .any(|other| expression.contains(other))
}

/// Whether a comparison tail sets exactly one owner parameter against items
/// (`n >= LIMIT`, `n >= limits::MAX`): the shape whose literal twin
/// (`n >= 1000`) the boundary readers already hold a test to. The parameter
/// must not be rebound in the body. Everything else keeps the unknown sink:
/// - a local (`let end = ..; end >= start`) is computed inside the owner, and
///   no reader here maps a test's arguments to it (RIPR-SPEC-0158);
/// - two parameters (`width <= limit`) put the boundary where the arguments
///   meet, and the returned-value readers do not pair them, so far rows would
///   be credited (verdict-corpus case `macro-table-far-rows`);
/// - a field (`n >= self.max`) is fixed by state no call argument spells.
fn compares_one_parameter_to_items(expression: &str, function: &FunctionSummary) -> bool {
    let parameters = super::activation::signature_parameters(function);
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&function.body);
    let rebinds = |name: &str| {
        masked.lines().skip(1).any(|line| {
            line.split("let ").skip(1).any(|rest| {
                let pattern = rest.split('=').next().unwrap_or(rest);
                identifiers(pattern).any(|(word, _, _)| word == name)
            })
        })
    };
    let mut parameter_uses = 0usize;
    let all_read = identifiers(expression).all(|(word, before, after)| {
        if before == Some('.') {
            return false;
        }
        if before == Some(':') || after.starts_with("::") {
            // A path segment is not a binding of its own.
            return true;
        }
        if parameters.iter().any(|parameter| parameter == word) {
            parameter_uses += 1;
            return !rebinds(word);
        }
        // What is left is an item when it is spelled like one.
        !word.chars().any(|ch| ch.is_ascii_lowercase()) && !rebinds(word)
    });
    all_read && parameter_uses == 1
}

/// Each identifier in `text` with the character before it and the text after
/// it.
fn identifiers(text: &str) -> impl Iterator<Item = (&str, Option<char>, &str)> {
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    let mut at = 0;
    std::iter::from_fn(move || {
        loop {
            let rest = text.get(at..)?;
            let start = at + rest.find(|ch: char| ch.is_alphabetic() || ch == '_')?;
            let before = text[..start].chars().next_back();
            let len = text[start..]
                .find(|ch: char| !is_word(ch))
                .unwrap_or(text.len() - start);
            at = start + len;
            if before.is_some_and(is_word) {
                continue;
            }
            return Some((&text[start..at], before, text[at..].trim_start()));
        }
    })
}

fn match_arm_sink(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    owner: Option<SymbolId>,
) -> FlowSinkFact {
    // The arm arrow is located on the comment/string-masked text, so a `=>`
    // inside a string or comment pattern (`"a=>b" =>`) is not mistaken for
    // it and the probe is read as head-only, as the renderer reads it.
    let masked = crate::analysis::extract::mask_comments_and_strings(&probe.expression);
    let arrow = if masked.len() == probe.expression.len() {
        masked.find("=>")
    } else {
        probe.expression.find("=>")
    };
    let arm_result = arrow
        .map(|at| {
            probe.expression[at + 2..]
                .trim()
                .trim_end_matches(',')
                .to_string()
        })
        .filter(|text| !text.is_empty());
    let head_only = arm_result.is_none();
    let arm_result = arm_result.unwrap_or_else(|| probe.expression.clone());

    if arm_result.contains("Err(") {
        flow_sink(
            FlowSinkKind::ErrorVariant,
            result_error_text(&arm_result),
            probe.location.line,
            owner,
        )
    } else {
        // #14420: the parser's arm shape is the head alone (`Size::Medium =>`),
        // so the result a test must pin was lost. The sink's kind is decided
        // from the probe text as before; only its text reads the arm's
        // same-line result from the owner source when one is short and plain.
        let text = head_only
            .then(|| owner_fn.and_then(|owner| same_line_arm_result(probe, owner)))
            .flatten()
            .unwrap_or(arm_result);
        flow_sink(FlowSinkKind::MatchArm, text, probe.location.line, owner)
    }
}

/// Longest same-line arm result [`same_line_arm_result`] names.
const ARM_RESULT_BUDGET: usize = 60;

/// #14420: the result of a head-only match-arm probe's arm when it sits on
/// the head's own line in the owner source (`Size::Medium => 450,` gives
/// `450`). The line must hold this head and exactly one `=>`, and the
/// result must be short, balanced, comment-free and neither a block nor an
/// `Err(..)` (whose sink kind the probe text decides). Anything else is
/// `None`, and the sink keeps the head.
fn same_line_arm_result(probe: &Probe, owner: &FunctionSummary) -> Option<String> {
    same_line_arm_result_in(
        &probe.expression,
        probe.location.line,
        &owner.body,
        owner.start_line,
    )
}

/// [`same_line_arm_result`] over any source text: `body` is text whose first
/// line is `start_line`, and `head` is the arm head on `line` (#14683: the
/// agent brief reads a seam's arm from its whole file with `start_line` 1).
pub(in crate::analysis) fn same_line_arm_result_in(
    head: &str,
    line_number: usize,
    body: &str,
    start_line: usize,
) -> Option<String> {
    let line = body.lines().nth(line_number.checked_sub(start_line)?)?;
    let masked = crate::analysis::extract::mask_comments_and_strings(line);
    if masked.len() != line.len() || masked.matches("=>").count() != 1 {
        return None;
    }
    let arrow = masked.find("=>")?;
    let compact = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let head = head.trim().strip_suffix("=>")?;
    if compact(&line[..arrow]) != compact(head) {
        return None;
    }
    // A trailing line comment (`Size::Medium => 450, // new tier`) is cut at
    // the first `//` outside every string literal the shared lexical scan
    // reads (raw strings, escapes and char literals included).
    let tail = &line[arrow + 2..];
    let strings = crate::analysis::extract::string_literal_spans(tail);
    let tail = tail
        .match_indices("//")
        .map(|(at, _)| at)
        .find(|&at| {
            !strings
                .iter()
                .any(|&(open, close, _)| open < at && at < close)
        })
        .map_or(tail, |at| &tail[..at]);
    // An unterminated string continues past this line, so the arm does.
    let (_, quotes) = crate::analysis::extract::mask_with_string_delimiter_quotes(tail);
    if quotes % 2 != 0 {
        return None;
    }
    // A comma ends a non-block arm; without one the arm must be the last
    // before the match's closing brace. Otherwise the result continues on
    // the next line (`base` then `+ 1,`) and its first line alone would
    // name a wrong value.
    if !tail.trim_end().ends_with(',') {
        let next = body
            .lines()
            .skip(line_number.checked_sub(start_line)? + 1)
            .map(str::trim)
            .find(|next| !next.is_empty() && !next.starts_with("//"));
        if !next.is_some_and(|next| next.starts_with('}')) {
            return None;
        }
    }
    let end = arrow + 2 + tail.len();
    let result = tail.trim().trim_end_matches(',').trim_end();
    let masked_result = masked[arrow + 2..end]
        .trim()
        .trim_end_matches(',')
        .trim_end();
    let balanced = |open: char, close: char| {
        let mut depth = 0_i32;
        for ch in masked_result.chars() {
            if ch == open {
                depth += 1;
            } else if ch == close {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
        }
        depth == 0
    };
    let plain = !result.is_empty()
        && result.chars().count() <= ARM_RESULT_BUDGET
        && !result.contains("/*")
        && !result.contains("Err(")
        && !spells_result_err(result)
        && !masked_result.contains(['{', '}'])
        && balanced('(', ')')
        && balanced('[', ']');
    plain.then(|| result.to_string())
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct LocalTextFact {
    line: usize,
    text: String,
}

fn first_error_return(
    owner_fn: Option<&FunctionSummary>,
    probe_line: usize,
) -> Option<LocalTextFact> {
    owner_fn.and_then(|function| {
        function
            .returns
            .iter()
            .find(|return_fact| return_fact.line >= probe_line && return_fact.text.contains("Err("))
            .map(|return_fact| LocalTextFact {
                line: return_fact.line,
                text: return_fact.text.clone(),
            })
    })
}

/// Resolve the whole returned comparison in the exact owner, including a body
/// on the signature line. The shared bounded parser owns braces, parentheses
/// and return types; a token match elsewhere cannot establish this sink.
/// Retargeted initializers (SPEC-0158) and ambiguous source lines fail closed.
fn predicate_as_owner_tail(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
) -> Option<LocalTextFact> {
    use crate::analysis::syntax::parse_clean_source_file;
    use ra_ap_syntax::{
        AstNode,
        ast::{self, HasName},
    };

    let owner = owner_fn?;
    // The index stores the owner file relative to the workspace, while a
    // diff probe locates that same file from the absolute analysis root.
    if probe.owner.as_ref() != Some(&owner.id) || !probe.location.file.ends_with(&owner.file) {
        return None;
    }
    let code = |text: &str| {
        crate::analysis::language::mask_rust_comments_and_strings(text)
            .trim()
            .to_string()
    };
    let expression = code(&probe.expression);
    if expression.is_empty()
        || probe.after.as_deref().map(code).as_deref() != Some(expression.as_str())
    {
        return None;
    }
    let parse = parse_clean_source_file(&owner.body)?;
    let tree = parse.tree();
    let mut items = tree.syntax().children().filter_map(ast::Item::cast);
    let Some(ast::Item::Fn(function)) = items.next() else {
        return None;
    };
    if items.next().is_some()
        || function.name()?.text() != owner.name
        || code(&function.ret_type()?.ty()?.syntax().text().to_string()) == "()"
    {
        return None;
    }
    let tail = function.body()?.tail_expr()?;
    let tail_start = usize::from(tail.syntax().text_range().start());
    let line = owner.start_line
        + owner
            .body
            .get(..tail_start)?
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count();
    if line != probe.location.line || tail.syntax().text().to_string().contains('\n') {
        return None;
    }
    // Parentheses do not add a sink. Blocks, closures, continuations and
    // statements do: none may be peeled to borrow a nested comparison.
    let mut comparison = tail;
    while let ast::Expr::ParenExpr(parenthesized) = comparison.clone() {
        comparison = parenthesized.expr()?;
    }
    if !predicate_comparison_matches_probe(probe, &comparison, owner, line, &expression, &code) {
        return None;
    }
    Some(LocalTextFact {
        line,
        text: expression,
    })
}

/// The returned tuple one of whose components is the changed comparison.
pub(in crate::analysis) struct ReturnedTuplePredicate {
    /// The whole tuple, which is the sink a related test observes.
    pub(in crate::analysis) text: String,
    line: usize,
    /// 0-based position of the changed comparison in the tuple.
    pub(in crate::analysis) component_index: usize,
    /// Whether a call may leave the owner without returning this tuple: an
    /// earlier owner-body `return`, on the same line included, or a tuple
    /// `return` that is itself nested in a branch, loop or block.
    pub(in crate::analysis) may_be_bypassed: bool,
}

/// A comparison that is one component of the owner's returned tuple tail, or
/// of a same-line `return (.., ..)` tuple. The sink is the whole tuple, which
/// is what a related `assert_eq!(owner(..), (..))` observes (#16006 item 1).
pub(in crate::analysis) fn returned_tuple_holding_predicate(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
) -> Option<ReturnedTuplePredicate> {
    use crate::analysis::syntax::parse_clean_source_file;
    use ra_ap_syntax::{
        AstNode,
        ast::{self, HasName},
    };

    let owner = owner_fn?;
    if probe.owner.as_ref() != Some(&owner.id) || !probe.location.file.ends_with(&owner.file) {
        return None;
    }
    if deferred_body::comparison_in_nested_enclosure(probe, owner_fn) {
        return None;
    }
    let code = |text: &str| {
        crate::analysis::language::mask_rust_comments_and_strings(text)
            .trim()
            .to_string()
    };
    let expression = code(&probe.expression);
    if expression.is_empty()
        || probe.after.as_deref().map(code).as_deref() != Some(expression.as_str())
    {
        return None;
    }
    let parse = parse_clean_source_file(&owner.body)?;
    let tree = parse.tree();
    let mut items = tree.syntax().children().filter_map(ast::Item::cast);
    let Some(ast::Item::Fn(function)) = items.next() else {
        return None;
    };
    let ret_type = function.ret_type()?.ty()?;
    if items.next().is_some()
        || function.name()?.text() != owner.name
        || code(&ret_type.syntax().text().to_string()) == "()"
    {
        return None;
    }
    let ast::Type::TupleType(declared) = ret_type else {
        return None;
    };
    let declared_fields: Vec<ast::Type> = declared.fields().collect();
    let (tuple, line, component_index) =
        returned_tuple_component_on_probe_line(&function, owner, probe, &expression, &code)?;
    if tuple.fields().count() < 2 || tuple.fields().count() != declared_fields.len() {
        return None;
    }
    let tuple_text = tuple.syntax().text().to_string();
    if tuple_text.contains('\n') {
        return None;
    }
    let body = function.body()?;
    let tuple_start = tuple.syntax().text_range().start();
    let follows_return = body
        .syntax()
        .descendants()
        .filter_map(ast::ReturnExpr::cast)
        .any(|return_expr| {
            return_expr.syntax().text_range().end() <= tuple_start
                && return_expr_reaches_owner_body(&return_expr, &body)
        });
    // The body's own tail and a `return` statement directly in the body are
    // evaluated by every call that gets there; anything deeper is conditional.
    let in_nested_block = tuple
        .syntax()
        .ancestors()
        .skip(1)
        .take_while(|node| node != body.syntax())
        .any(|node| ast::BlockExpr::can_cast(node.kind()) || ast::MatchArm::can_cast(node.kind()));
    Some(ReturnedTuplePredicate {
        text: tuple_text,
        line,
        component_index,
        may_be_bypassed: follows_return || in_nested_block,
    })
}

fn predicate_in_returned_tuple_tail(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
) -> Option<LocalTextFact> {
    returned_tuple_holding_predicate(probe, owner_fn).map(|returned| LocalTextFact {
        line: returned.line,
        text: returned.text,
    })
}

fn returned_tuple_component_on_probe_line(
    function: &ra_ap_syntax::ast::Fn,
    owner: &FunctionSummary,
    probe: &Probe,
    expression: &str,
    code: &dyn Fn(&str) -> String,
) -> Option<(ra_ap_syntax::ast::TupleExpr, usize, usize)> {
    returned_tuples_on_probe_line(function, owner, probe.location.line).find_map(|(tuple, line)| {
        let matched = tuple.fields().enumerate().find_map(|(index, field)| {
            predicate_comparison_matches_probe(probe, &field, owner, line, expression, code)
                .then_some(index)
        })?;
        Some((tuple, line, matched))
    })
}

/// Whether evaluating `expr` for its value is statically effect-free: no call,
/// assignment, index assignment, `await`, or control-flow expression.
fn comparison_expression_effect_free(expr: &ra_ap_syntax::ast::Expr) -> bool {
    use ra_ap_syntax::ast;

    let mut expr = expr.clone();
    while let ast::Expr::ParenExpr(parenthesized) = expr.clone() {
        expr = match parenthesized.expr() {
            Some(inner) => inner,
            None => return false,
        };
    }
    match expr {
        ast::Expr::PathExpr(_) | ast::Expr::Literal(_) => true,
        ast::Expr::FieldExpr(field) => field
            .expr()
            .is_some_and(|base| comparison_expression_effect_free(&base)),
        ast::Expr::BinExpr(binary) if matches!(binary.op_kind(), Some(ast::BinaryOp::CmpOp(_))) => {
            binary
                .lhs()
                .is_some_and(|lhs| comparison_expression_effect_free(&lhs))
                && binary
                    .rhs()
                    .is_some_and(|rhs| comparison_expression_effect_free(&rhs))
        }
        _ => false,
    }
}

fn returned_tuple_line(owner: &FunctionSummary, node: &ra_ap_syntax::SyntaxNode) -> Option<usize> {
    let start = usize::from(node.text_range().start());
    Some(
        owner.start_line
            + owner
                .body
                .get(..start)?
                .bytes()
                .filter(|byte| *byte == b'\n')
                .count(),
    )
}

fn peel_expr_to_tuple(expr: ra_ap_syntax::ast::Expr) -> Option<ra_ap_syntax::ast::TupleExpr> {
    use ra_ap_syntax::ast;

    let mut current = expr;
    while let ast::Expr::ParenExpr(parenthesized) = current.clone() {
        current = parenthesized.expr()?;
    }
    match current {
        ast::Expr::TupleExpr(tuple) => Some(tuple),
        _ => None,
    }
}

/// Every returned tuple on `probe_line`: the body's tail expression first,
/// then each owner-body `return` on that line. Callers pick the tuple whose
/// component matches the probe (#16006: do not stop at `(0, true)` when the
/// comparison lives in a same-line conditional `return (a, a >= 0)`).
fn returned_tuples_on_probe_line(
    function: &ra_ap_syntax::ast::Fn,
    owner: &FunctionSummary,
    probe_line: usize,
) -> impl Iterator<Item = (ra_ap_syntax::ast::TupleExpr, usize)> {
    use ra_ap_syntax::{AstNode, ast};

    let mut candidates = Vec::new();
    let Some(body) = function.body() else {
        return candidates.into_iter();
    };
    if let Some(tail) = body.tail_expr()
        && let Some(line) = returned_tuple_line(owner, tail.syntax())
        && line == probe_line
        && let Some(tuple) = peel_expr_to_tuple(tail)
    {
        candidates.push((tuple, line));
    }
    for return_expr in body
        .syntax()
        .descendants()
        .filter_map(ast::ReturnExpr::cast)
    {
        if !return_expr_reaches_owner_body(&return_expr, &body) {
            continue;
        }
        let Some(line) = returned_tuple_line(owner, return_expr.syntax()) else {
            continue;
        };
        if line != probe_line {
            continue;
        }
        let Some(value) = return_expr.expr() else {
            continue;
        };
        let Some(tuple) = peel_expr_to_tuple(value) else {
            continue;
        };
        candidates.push((tuple, line));
    }
    candidates.into_iter()
}

/// The `return` leaves the owner's body itself, not a nested closure, `async`
/// block or inner `fn` item (#16006 review).
fn return_expr_reaches_owner_body(
    return_expr: &ra_ap_syntax::ast::ReturnExpr,
    body: &ra_ap_syntax::ast::BlockExpr,
) -> bool {
    use ra_ap_syntax::{AstNode, ast};

    let body_node = body.syntax();
    let Some(mut node) = return_expr.syntax().parent() else {
        return false;
    };
    while node != *body_node {
        if ast::ClosureExpr::can_cast(node.kind()) || ast::Fn::can_cast(node.kind()) {
            return false;
        }
        if let Some(block) = ast::BlockExpr::cast(node.clone())
            && block.async_token().is_some()
        {
            return false;
        }
        let Some(parent) = node.parent() else {
            return false;
        };
        node = parent;
    }
    true
}

/// Whether `comparison` is the probe's changed comparison on `line`.
fn predicate_comparison_matches_probe(
    probe: &Probe,
    comparison: &ra_ap_syntax::ast::Expr,
    owner: &FunctionSummary,
    line: usize,
    expression: &str,
    code: &dyn Fn(&str) -> String,
) -> bool {
    use ra_ap_syntax::{
        AstNode,
        ast::{self, BinaryOp, LogicOp},
    };

    let mut comparison = comparison.clone();
    while let ast::Expr::ParenExpr(parenthesized) = comparison.clone() {
        let Some(inner) = parenthesized.expr() else {
            return false;
        };
        comparison = inner;
    }
    let ast::Expr::BinExpr(binary) = &comparison else {
        return false;
    };
    let op = binary.op_kind();
    let appended_arm = matches!(op, Some(BinaryOp::LogicOp(LogicOp::Or)))
        && super::infection::appended_equality_arm(probe, owner).is_some();
    if !matches!(op, Some(BinaryOp::CmpOp(_))) && !appended_arm {
        return false;
    }
    let actual = binary.syntax().text().to_string();
    let matches_actual = |text: &str| {
        text.trim()
            .strip_prefix(actual.trim())
            .is_some_and(|rest| code(rest).is_empty())
    };
    let Some(after) = probe.after.as_deref() else {
        return false;
    };
    if !matches_actual(&probe.expression) || !matches_actual(after) {
        return false;
    }
    let offset = match line.checked_sub(owner.start_line) {
        Some(offset) => offset,
        None => return false,
    };
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&owner.body);
    masked
        .lines()
        .nth(offset)
        .is_some_and(|owner_line| owner_line.matches(expression).count() == 1)
}

/// #13037: the probe as a bare name in a position whose value the owner
/// returns: the body's tail, or, recursively, the tail of a plain block or of
/// either branch of an `if` in such a position. Fails closed unless the owner
/// declares a non-unit return type, the probe (before and after the edit) is
/// one snake_case identifier with syntactic binding evidence at its own
/// position (a parameter, or a preceding `let` in an enclosing block; see
/// [`owner_binding_visible_at`]), and its line holds that identifier once, at
/// a returned position. This withholds the item-like spellings and ambiguous
/// patterns it can see; it is not name resolution. `self`, paths, generics,
/// labelled or `async`/`unsafe` blocks, `match` arms, loops and closures add
/// no sink here.
fn bare_name_returned_tail(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
) -> Option<LocalTextFact> {
    use crate::analysis::syntax::parse_clean_source_file;
    use ra_ap_syntax::{
        AstNode,
        ast::{self, HasName},
    };

    fn returned_names(expr: ast::Expr, out: &mut Vec<ast::PathExpr>) {
        match expr {
            ast::Expr::PathExpr(path) => out.push(path),
            ast::Expr::ParenExpr(paren) => {
                if let Some(inner) = paren.expr() {
                    returned_names(inner, out);
                }
            }
            ast::Expr::BlockExpr(block) => {
                if block.modifier().is_none()
                    && let Some(tail) = block.tail_expr()
                {
                    returned_names(tail, out);
                }
            }
            ast::Expr::IfExpr(if_expr) => {
                if let Some(tail) = if_expr.then_branch().and_then(|block| block.tail_expr()) {
                    returned_names(tail, out);
                }
                match if_expr.else_branch() {
                    Some(ast::ElseBranch::Block(block)) => {
                        returned_names(ast::Expr::BlockExpr(block), out);
                    }
                    Some(ast::ElseBranch::IfExpr(nested)) => {
                        returned_names(ast::Expr::IfExpr(nested), out);
                    }
                    None => {}
                }
            }
            _ => {}
        }
    }

    let owner = owner_fn?;
    if probe.owner.as_ref() != Some(&owner.id) || !probe.location.file.ends_with(&owner.file) {
        return None;
    }
    let code = |text: &str| {
        crate::analysis::language::mask_rust_comments_and_strings(text)
            .trim()
            .trim_end_matches(',')
            .trim()
            .to_string()
    };
    let name = code(&probe.expression);
    // Syntax alone cannot tell a binding from a path pattern: `let Fallback
    // = x;` is a unit-struct pattern when `struct Fallback;` is in scope, and
    // `let LIMIT = x else { .. };` a constant pattern. So the name must be
    // spelled as a binding (snake_case), the casing Rust's lints expect of a
    // local and not of a constant, static, unit struct or variant. This is a
    // spelling heuristic, not name resolution; it only admits the return
    // sink, and credit still needs the reached-tail pin (#16162 review).
    let is_identifier = name
        .chars()
        .next()
        .is_some_and(|ch| ch == '_' || crate::analysis::starts_value_name(ch))
        && name.chars().all(|ch| {
            ch == '_'
                || crate::analysis::name_letter::is_settled_name_letter(ch) && !ch.is_uppercase()
        })
        && !matches!(name.as_str(), "_" | "self" | "true" | "false");
    if !is_identifier || probe.after.as_deref().map(code).as_deref() != Some(name.as_str()) {
        return None;
    }
    // A prefix `-`/`!` deleted from the same name (`-x` to `x`) is the
    // #14815 unary-tail reading's shape: it admits the sink only after it
    // establishes the base-side owner from the diff, refusing a `cfg`-gated
    // base (#14952). Leave that shape to it rather than admit the sink here
    // without that check (#16162 hosted base_owner_cfg_gates).
    if probe.before.as_deref().map(code).is_some_and(|before| {
        before
            .strip_prefix(['-', '!'])
            .is_some_and(|operand| operand.trim() == name)
    }) {
        return None;
    }
    let parse = parse_clean_source_file(&owner.body)?;
    let tree = parse.tree();
    let mut items = tree.syntax().children().filter_map(ast::Item::cast);
    let Some(ast::Item::Fn(function)) = items.next() else {
        return None;
    };
    if items.next().is_some()
        || function.name()?.text() != owner.name
        || code(&function.ret_type()?.ty()?.syntax().text().to_string()) == "()"
    {
        return None;
    }
    let body = function.body()?;
    let line_of = |node: &ra_ap_syntax::SyntaxNode| {
        let start = usize::from(node.text_range().start());
        owner
            .body
            .get(..start)
            .map(|before| owner.start_line + before.bytes().filter(|byte| *byte == b'\n').count())
    };
    let mut returned = Vec::new();
    returned_names(body.tail_expr()?, &mut returned);
    let at_probe = returned.iter().filter(|path| {
        line_of(path.syntax()) == Some(probe.location.line)
            && path.path().is_some_and(|path| {
                path.qualifier().is_none()
                    // The segment's whole text is the name: no generics.
                    && path
                        .segment()
                        .is_some_and(|segment| segment.syntax().text() == name.as_str())
            })
    });
    let candidates: Vec<_> = at_probe.collect();
    let offset = probe.location.line.checked_sub(owner.start_line)?;
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&owner.body);
    let line = masked.lines().nth(offset)?;
    // #17463: on a one-line tail `if` the new arm's name can repeat in the
    // condition and the other arm (`if v > top { v } else { v }` after `{ top
    // }` became `{ v }`). The producer then places the changed arm by its
    // column (#15274), and only the returned name at that column is read.
    let column_of = |node: &ra_ap_syntax::SyntaxNode| {
        let start = usize::from(node.text_range().start());
        let before = owner.body.get(..start)?;
        let line_start = before.rfind('\n').map_or(0, |at| at + 1);
        Some(before.get(line_start..)?.chars().count() + 1)
    };
    let placed_arm = offset > 0
        && probe.location.column > 1
        && probe
            .before
            .as_deref()
            .map(code)
            .is_some_and(|before| before != name)
        && inline_tail_if_has_arm(line, &name);
    let found = if placed_arm {
        let mut at_column = candidates
            .iter()
            .filter(|path| column_of(path.syntax()) == Some(probe.location.column));
        let found = at_column.next()?;
        if at_column.next().is_some() {
            return None;
        }
        found
    } else {
        let [found] = candidates.as_slice() else {
            return None;
        };
        if identifiers(line)
            .filter(|(word, _, _)| *word == name)
            .count()
            != 1
        {
            return None;
        }
        found
    };
    if !owner_binding_visible_at(&function, &body, found.syntax(), &name)? {
        return None;
    }
    Some(LocalTextFact {
        line: line_of(found.syntax())?,
        text: name,
    })
}

/// Whether `name` at `at` resolves to a binding the owner introduces: a
/// `let` in a block enclosing `at` that precedes it, or else a parameter.
/// `None` when an item declared in an enclosing block mentions the name (a
/// `use`, `const` or `static` there may be what the name resolves to), or
/// when a preceding `let .. else` names it (a refutable pattern, where a
/// bare name may be a constant pattern), so the reader declines rather than
/// guess (#16162 review). An initializer-less `let name;` declines too. A
/// `let` in a
/// disjoint scope, such as the other branch of an `if`, does not count.
fn owner_binding_visible_at(
    function: &ra_ap_syntax::ast::Fn,
    body: &ra_ap_syntax::ast::BlockExpr,
    at: &ra_ap_syntax::SyntaxNode,
    name: &str,
) -> Option<bool> {
    use ra_ap_syntax::{
        AstNode,
        ast::{self, HasName},
    };

    let binds_name = |pat: Option<ast::Pat>| {
        pat.is_some_and(|pat| {
            std::iter::once(pat.syntax().clone())
                .chain(pat.syntax().descendants())
                .filter_map(ast::IdentPat::cast)
                .any(|ident| ident.name().is_some_and(|bound| bound.text() == name))
        })
    };
    let at_start = at.text_range().start();
    let mut local = false;
    for ancestor in at.ancestors() {
        if let Some(statements) = ast::StmtList::cast(ancestor.clone()) {
            for statement in statements.statements() {
                match statement {
                    ast::Stmt::Item(item) => {
                        if identifiers(&item.syntax().text().to_string())
                            .any(|(word, _, _)| word == name)
                        {
                            return None;
                        }
                    }
                    ast::Stmt::LetStmt(binding) => {
                        if binding.syntax().text_range().end() > at_start
                            || !binds_name(binding.pat())
                        {
                            continue;
                        }
                        // A `let .. else` pattern is refutable, so a bare name
                        // in it may be a constant pattern rather than a new
                        // binding; syntax alone cannot tell, so decline.
                        if binding.let_else().is_some() {
                            return None;
                        }
                        // A deferred `let name;` is assigned later, and the
                        // reveal-side owner-binding facts skip it, so the
                        // same-named test-local refusal could not hold for it;
                        // decline rather than credit it (#16162 review).
                        binding.initializer()?;
                        local = true;
                    }
                    ast::Stmt::ExprStmt(_) => {}
                }
            }
        }
        if &ancestor == body.syntax() {
            break;
        }
    }
    Some(
        local
            || function
                .param_list()?
                .params()
                .any(|param| binds_name(param.pat())),
    )
}

/// The branch value of a tail `if` whose branches are written inline on the
/// changed line (`if quantity >= 7 { 20 } else { 0 }` as the owner's last
/// expression): the predicate's outcome is the returned value, so the first
/// branch flows to the return. Fails closed unless the owner returns a
/// non-unit value, the changed line holds the whole `if`/`else`, only the
/// function's closing brace follows it, and each branch is one plain value
/// (identifier, literal, or obvious return expression) without nesting (#6781).
fn tail_if_branch_value(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
) -> Option<LocalTextFact> {
    let function = owner_fn?;
    let code = |text: &str| {
        crate::analysis::language::mask_rust_comments_and_strings(text)
            .trim()
            .to_string()
    };
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&function.body);
    let first_line = masked.lines().next()?;
    let offset = probe.location.line.checked_sub(function.start_line)?;
    // #10711: a body written on the signature line
    // (`fn f(x: u32) -> u32 { if x > 1 { 1 } else { 0 } }`) is the same tail
    // expression as the rustfmt layout, so the layout does not change the
    // sink. The inline body is the text between the signature's body brace
    // and the line's closing brace; nothing else may follow.
    let inline_body = if offset == 0 {
        // The body brace is the one matching the line's final `}`, found by
        // walking back with brace depth: a `{` earlier in the signature
        // (`-> [u32; { N + 1 }]`) is not the body's.
        let close = first_line.trim_end().strip_suffix('}')?.len();
        let mut depth = 0usize;
        let open = first_line[..close]
            .char_indices()
            .rev()
            .find_map(|(at, ch)| match ch {
                '}' => {
                    depth += 1;
                    None
                }
                '{' if depth == 0 => Some(at),
                '{' => {
                    depth -= 1;
                    None
                }
                _ => None,
            })?;
        if masked.lines().nth(1).is_some() {
            return None;
        }
        Some(open + 1..close)
    } else {
        None
    };
    let signature = inline_body
        .as_ref()
        .map_or(first_line, |range| &first_line[..range.start]);
    if !signature_returns_value(signature) {
        return None;
    }
    let changed_line = match &inline_body {
        Some(range) => first_line.get(range.clone())?,
        None => masked.lines().nth(offset)?,
    };
    let changed = changed_line.trim();
    // The probe must be the `if` condition itself, not text that merely
    // appears inside a branch value on the same line.
    let condition = changed
        .strip_prefix("if ")
        .and_then(|rest| rest.split_once('{'))
        .map(|(condition, _)| condition.trim())?;
    if condition != code(&probe.expression) {
        return None;
    }
    let rest = masked
        .lines()
        .skip(offset + 1)
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    if inline_body.is_none() && rest != ["}"] {
        return None;
    }
    // The `if` must open its own statement. A line that ends in an operator
    // (`force ||`) makes it one operand of a wider tail, and that tail can
    // return without evaluating either arm.
    if inline_body.is_none() {
        let before = masked
            .lines()
            .take(offset)
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .last()?;
        if !before.ends_with(['{', ';', '}']) {
            return None;
        }
    }
    // Branch spans come from the masked line (strings/comments cannot hide a
    // brace there); branch text comes from the raw line at the same offsets,
    // because masking blanks string and char literals that are valid values.
    let raw_full = function.body.lines().nth(offset);
    let raw_line = match &inline_body {
        Some(range) => raw_full
            .and_then(|line| line.get(range.clone()))
            .unwrap_or(changed_line),
        None => raw_full.unwrap_or(changed_line),
    };
    let (then_range, after_then) = braced_block_range(changed_line)?;
    // A one-line `else if` ladder is the same tail expression with more arms:
    // each continuation is `else if <cond> { .. }` until the final
    // `else { .. }` closes the line. The probe is the first condition, so the
    // first arm's value is the sink the condition decides.
    let mut arms = vec![then_range];
    let mut cursor = after_then;
    loop {
        let rest_after = &changed_line[cursor..];
        let trimmed = rest_after.trim_start();
        if !trimmed.starts_with("else") {
            return None;
        }
        let after_else = cursor + (rest_after.len() - trimmed.len()) + 4;
        let following = changed_line[after_else..].trim_start();
        let following_start = after_else + (changed_line[after_else..].len() - following.len());
        if following.starts_with("if ") {
            let (arm_rel, arm_end) = braced_block_range(&changed_line[following_start..])?;
            arms.push(following_start + arm_rel.start..following_start + arm_rel.end);
            cursor = following_start + arm_end;
        } else {
            let (arm_rel, arm_end) = braced_block_range(&changed_line[after_else..])?;
            arms.push(after_else + arm_rel.start..after_else + arm_rel.end);
            if !changed_line[after_else + arm_end..].trim().is_empty() {
                return None;
            }
            break;
        }
    }
    let branch_text = |range: std::ops::Range<usize>| {
        raw_line
            .get(range.clone())
            .unwrap_or(&changed_line[range])
            .trim()
            .to_string()
    };
    let texts = arms
        .iter()
        .map(|range| branch_text(range.clone()))
        .collect::<Vec<_>>();
    for (range, raw_branch) in arms.iter().zip(&texts) {
        let masked_branch = &changed_line[range.clone()];
        if masked_branch.contains(';') || masked_branch.contains('{') || masked_branch.contains('}')
        {
            return None;
        }
        if branch_is_diverging(raw_branch) {
            continue;
        }
        if raw_branch.is_empty()
            || !(looks_like_branch_tail_expression(raw_branch)
                || is_plain_path(raw_branch)
                || is_quoted_literal(raw_branch))
        {
            return None;
        }
    }
    // An arm that returns what the first arm returns makes the choice between
    // them unobservable for some inputs, so the first condition cannot be
    // read as deciding the returned value (#9843).
    if texts
        .iter()
        .skip(1)
        .any(|text| *text == texts[0] && !branch_is_diverging(text))
    {
        return None;
    }
    // Two paths that end in the same segment may spell one item
    // (`Level::High` and `crate::Level::High`); nothing here resolves them, so
    // the arms are not read as different values.
    let last_segment = |text: &str| {
        text.contains("::")
            .then(|| text.rsplit("::").next())
            .flatten()
            .filter(|_| is_plain_path(text))
            .map(str::to_string)
    };
    if let Some(first) = last_segment(&texts[0])
        && texts
            .iter()
            .skip(1)
            .any(|text| last_segment(text).as_ref() == Some(&first))
    {
        return None;
    }
    // A diverging branch never produces the returned value; the other branch
    // is the sink when exactly one diverges, and neither is when both do. A
    // ladder keeps only a non-diverging first arm: what a diverging first arm
    // leaves to the later arms is not read here.
    let sink_text = match texts.as_slice() {
        [then_text, else_text] => {
            match (
                branch_is_diverging(then_text),
                branch_is_diverging(else_text),
            ) {
                (true, true) => return None,
                (true, false) => else_text.clone(),
                _ => then_text.clone(),
            }
        }
        [then_text, ..] if !branch_is_diverging(then_text) => then_text.clone(),
        _ => return None,
    };
    Some(LocalTextFact {
        line: probe.location.line,
        text: sink_text,
    })
}

/// #6694: the rustfmt tail `if <cond> {` / `a` / `} else {` / `b` / `}` whose
/// two branch values are different parameters of the owner (`if value > cap {
/// cap } else { value }`, the body of a generic `min`/`max`/clamp helper). The
/// condition decides which parameter the function returns, so the first branch
/// is the value sink. Fails closed: the function body is exactly that `if`
/// (no earlier statement can rebind a parameter), the owner returns a value,
/// the probe is the `if` condition, and each branch is one bare parameter name
/// (distinct, so the choice is observable). A literal, call or other
/// expression branch keeps the adjacency reading of [`next_branch_value`].
fn tail_if_parameter_branches(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
) -> Option<LocalTextFact> {
    let function = owner_fn?;
    if probe.owner.as_ref() != Some(&function.id) || probe.location.line != function.start_line + 1
    {
        return None;
    }
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&function.body);
    let lines: Vec<&str> = masked.lines().map(str::trim).collect();
    let [
        signature,
        head,
        then_value,
        else_head,
        else_value,
        inner_close,
        outer_close,
    ] = lines.as_slice()
    else {
        return None;
    };
    if !signature_returns_value(signature)
        || !signature.ends_with('{')
        || *else_head != "} else {"
        || *inner_close != "}"
        || *outer_close != "}"
    {
        return None;
    }
    let condition = head.strip_prefix("if ")?.strip_suffix('{')?.trim();
    let code = |text: &str| {
        crate::analysis::language::mask_rust_comments_and_strings(text)
            .trim()
            .to_string()
    };
    if condition.is_empty() || condition != code(&probe.expression) {
        return None;
    }
    let parameters = super::call_parameter_names(function);
    let is_parameter =
        |name: &str| is_plain_identifier(name) && parameters.iter().any(|known| known == name);
    if !is_parameter(then_value) || !is_parameter(else_value) || then_value == else_value {
        return None;
    }
    Some(LocalTextFact {
        line: probe.location.line + 1,
        text: (*then_value).to_string(),
    })
}

/// Whether the signature's top-level return type (the arrow after the
/// parameter list) names a non-unit value. Arrows inside parameter types
/// (`fn() -> i32`) do not count.
fn signature_returns_value(signature: &str) -> bool {
    let Some(open) = signature.find('(') else {
        return false;
    };
    let mut depth = 0usize;
    let mut close = None;
    for (relative, ch) in signature[open..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(open + relative);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(close) = close else {
        return false;
    };
    let after = &signature[close + 1..];
    let Some(arrow) = after.find("->") else {
        return false;
    };
    let returned = after[arrow + 2..].trim().trim_end_matches('{').trim();
    !returned.is_empty() && returned != "()"
}

fn branch_is_diverging(branch: &str) -> bool {
    ["panic!", "todo!", "unreachable!", "unimplemented!"]
        .iter()
        .any(|macro_name| branch.starts_with(macro_name))
}

fn is_quoted_literal(branch: &str) -> bool {
    (branch.starts_with('"') && branch.ends_with('"') && branch.len() >= 2)
        || (branch.starts_with('\'') && branch.ends_with('\'') && branch.len() >= 3)
}

/// The byte range inside the first balanced `{ ... }` block in `text` and
/// the index just after its closing brace; `None` when there is no balanced
/// block.
fn braced_block_range(text: &str) -> Option<(std::ops::Range<usize>, usize)> {
    let open = text.find('{')?;
    let mut depth = 0usize;
    for (relative, ch) in text[open + 1..].char_indices() {
        let index = open + 1 + relative;
        match ch {
            '{' => depth += 1,
            '}' if depth == 0 => {
                return Some((open + 1..index, index + 1));
            }
            '}' => depth -= 1,
            _ => {}
        }
    }
    None
}

fn is_plain_identifier(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|ch| crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_')
        && text
            .chars()
            .next()
            .is_some_and(|ch| ch == '_' || ch.is_alphabetic())
}

/// A plain identifier or a `::` path of plain identifiers (`Level::High`,
/// `Self::MAX`, `limits::DEFAULT`): a unit variant, constant or binding
/// named as the branch's whole value (#15274). Generic arguments, a leading
/// `::` and a qualified `<T as Trait>::X` path are not read.
fn is_plain_path(text: &str) -> bool {
    text.split("::").all(is_plain_identifier)
}

/// #7100: whether the probe is the payload line of a multi-line `return`
/// statement constructing `Err(..)` or `Err::<T, E>(..)` (rustfmt splits the
/// payload onto its own line). The innermost `return` that covers the start
/// of the probe line and began on an earlier line decides, and only a call
/// whose error variant reads exactly ([`exact_error_variant`]) and is the
/// variant the probe line itself begins with counts. The returned call's own
/// callee must be `Err`, its single argument must be the bare variant
/// construction (a path, tuple-variant call or struct literal), and the
/// `return` must belong to the owner itself rather than a nested closure,
/// `async` block or item. A payload computed by a `match`, block or
/// conversion (`.into()`), or a later line inside a struct-like payload,
/// keeps the existing return reading (fail-closed).
///
/// Cost stays linear in the owner body per probe: the probe line's byte
/// offset is found once, a line that opens its own `return` is rejected
/// before parsing, and the covering `return` is found by walking the
/// ancestors of the token at that offset rather than every `return` in the
/// body.
fn is_multi_line_err_payload(probe: &Probe, owner_fn: Option<&FunctionSummary>) -> bool {
    use crate::analysis::syntax::parse_clean_source_file;
    use ra_ap_syntax::ast::HasArgList;
    use ra_ap_syntax::{AstNode, TextSize, ast};

    let Some(owner) = owner_fn else {
        return false;
    };
    // A probe line that opens a statement of its own (an ordinary one-line
    // `return Ok(..)` among many) cannot be a split payload line.
    if probe
        .expression
        .trim_start()
        .strip_prefix("return")
        .is_some_and(|rest| {
            !rest.starts_with(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_')
        })
    {
        return false;
    }
    let Some(offset) = probe.location.line.checked_sub(owner.start_line) else {
        return false;
    };
    // Byte offset of the first character of the probe line in the body.
    let Some(line_start) = offset
        .checked_sub(1)
        .and_then(|newline| owner.body.match_indices('\n').nth(newline))
        .map(|(position, _)| position + 1)
    else {
        return false;
    };
    let Ok(line_start) = u32::try_from(line_start).map(TextSize::from) else {
        return false;
    };
    let Some(parse) = parse_clean_source_file(&owner.body) else {
        return false;
    };
    let Some(statement) = parse
        .tree()
        .syntax()
        .token_at_offset(line_start)
        .right_biased()
        .into_iter()
        .flat_map(|token| token.parent_ancestors())
        .filter_map(ast::ReturnExpr::cast)
        .find(|statement| statement.syntax().text_range().start() < line_start)
    else {
        return false;
    };
    // The `return` must leave the owner itself: the nearest function-like
    // scope is the owner's `fn`, not a closure, `async` block or nested item.
    let scope = statement.syntax().ancestors().skip(1).find(|node| {
        ast::Fn::can_cast(node.kind())
            || ast::ClosureExpr::can_cast(node.kind())
            || ast::BlockExpr::cast(node.clone()).is_some_and(|block| block.async_token().is_some())
    });
    let Some(scope) = scope.filter(|scope| ast::Fn::can_cast(scope.kind())) else {
        return false;
    };
    if scope
        .ancestors()
        .skip(1)
        .any(|node| ast::Fn::can_cast(node.kind()))
    {
        return false;
    }
    let Some(ast::Expr::CallExpr(call)) = statement.expr() else {
        return false;
    };
    // The returned call itself is `Err(..)` / `Err::<T, E>(..)`, not a call
    // that merely wraps one (`Ok(Err(..))`).
    let callee_is_err = match call.expr() {
        Some(ast::Expr::PathExpr(callee)) => callee
            .path()
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
            .is_some_and(|name| name.text() == "Err"),
        _ => false,
    };
    if !callee_is_err {
        return false;
    }
    // Its single argument is the variant construction itself; a conversion
    // or other trailing operation may map variants together.
    let mut arguments = call.arg_list().into_iter().flat_map(|list| list.args());
    let (Some(argument), None) = (arguments.next(), arguments.next()) else {
        return false;
    };
    let constructor = match &argument {
        ast::Expr::PathExpr(path) => Some(path.syntax().text().to_string()),
        ast::Expr::CallExpr(inner) => match inner.expr() {
            Some(ast::Expr::PathExpr(path)) => Some(path.syntax().text().to_string()),
            _ => None,
        },
        ast::Expr::RecordExpr(record) => record.path().map(|path| path.syntax().text().to_string()),
        _ => None,
    };
    let Some(constructor) = constructor else {
        return false;
    };
    let text = call.syntax().text().to_string();
    spells_result_err(&text)
        && exact_error_variant(&text).is_some_and(|variant| {
            variant == constructor.split_whitespace().collect::<String>()
                && probe
                    .expression
                    .trim()
                    .strip_prefix(variant.as_str())
                    .is_some_and(|rest| {
                        !rest.starts_with(|ch: char| {
                            crate::analysis::is_name_letter(ch) || ch == '_'
                        })
                    })
        })
}

fn nearest_return(owner_fn: Option<&FunctionSummary>, probe_line: usize) -> Option<LocalTextFact> {
    owner_fn.and_then(|function| {
        function
            .returns
            .iter()
            .filter(|return_fact| return_fact.line >= probe_line)
            .min_by_key(|return_fact| return_fact.line - probe_line)
            .map(|return_fact| LocalTextFact {
                line: return_fact.line,
                text: return_fact.text.clone(),
            })
    })
}

/// The changed predicate's two branch values, read from the owner body
/// with the same parser the tail-if sink models use: entry 0 is the arm a
/// HOLDING equality boundary executes and entry 1 the arm a failing
/// boundary executes, each `return_sink_text`-normalized. An arm the model
/// cannot read as the block's plain tail value stays `None` — the caller
/// refuses that branch instead of guessing, because a guessed value would
/// draft a wrong expected value. Registered return facts (explicit
/// `return` statements) are not read here; see
/// [`returned_value_texts_at`].
pub(in crate::analysis) fn predicate_branch_values(
    owner_fn: &FunctionSummary,
    predicate_line: usize,
) -> Option<[Option<String>; 2]> {
    use crate::analysis::syntax::parse_clean_source_file;
    use ra_ap_syntax::{AstNode, ast};

    let parse = parse_clean_source_file(&owner_fn.body)?;
    let tree = parse.tree();
    let mut items = tree.syntax().children().filter_map(ast::Item::cast);
    let Some(ast::Item::Fn(function)) = items.next() else {
        return None;
    };
    let body = function.body()?;
    // The predicate owns the `if` that starts on its line.
    let mut predicate_if = None;
    for candidate in body.syntax().descendants().filter_map(ast::IfExpr::cast) {
        let start = usize::from(candidate.syntax().text_range().start());
        let line = owner_fn.start_line
            + owner_fn
                .body
                .get(..start)?
                .bytes()
                .filter(|byte| *byte == b'\n')
                .count();
        if line == predicate_line {
            predicate_if = Some(candidate);
            break;
        }
    }
    let predicate_if = predicate_if?;
    let then_tail = predicate_if
        .then_branch()?
        .tail_expr()
        .map(|expression| return_sink_text(&expression.syntax().text().to_string()));
    let else_tail = predicate_if.else_branch().and_then(|branch| match branch {
        ast::ElseBranch::Block(block) => block
            .tail_expr()
            .map(|expression| return_sink_text(&expression.syntax().text().to_string())),
        // An `else if` chain makes the failing boundary's arm a nested
        // condition, not one plain value; the model refuses it.
        ast::ElseBranch::IfExpr(_) => None,
    });
    Some([then_tail, else_tail])
}

/// The owner's returned value expressions at or after `line`, in source
/// order, as the flow model reads them (`return_sink_text`-normalized, for
/// example `amount - 10`). Consumers that must pick the branch a pinned
/// input actually takes read the first entry (the arm at or after the
/// predicate) or the second (the following arm), and refuse when the model
/// does not expose the branch they need — a guessed branch would draft a
/// wrong expected value.
pub(in crate::analysis) fn returned_value_texts_at(
    owner_fn: Option<&FunctionSummary>,
    line: usize,
) -> Vec<String> {
    let Some(function) = owner_fn else {
        return Vec::new();
    };
    let mut texts: Vec<(usize, String)> = function
        .returns
        .iter()
        .filter(|return_fact| return_fact.line >= line)
        .map(|return_fact| (return_fact.line, return_sink_text(&return_fact.text)))
        .collect();
    texts.sort_by_key(|(return_line, _)| *return_line);
    texts.into_iter().map(|(_, text)| text).collect()
}

/// Whether the value on `value_offset` is repeated by a later arm of the
/// `} else if .. {` / `} else {` chain that follows it, line by line. An arm
/// that returns what the first arm returns makes the choice between them
/// unobservable for some inputs, so the first condition has no returned-value
/// sink (#10134, the rustfmt layout of #9843). Any other line shape ends the
/// walk without a repeat.
fn chain_repeats_adjacent_value(body: &str, value_offset: usize) -> bool {
    let lines = body.lines().collect::<Vec<_>>();
    let Some(first) = lines.get(value_offset) else {
        return false;
    };
    let first = first.trim().trim_end_matches(',');
    if branch_is_diverging(first) || !looks_like_branch_tail_expression(first) {
        return false;
    }
    let mut header = value_offset + 1;
    while let Some(line) = lines.get(header) {
        let line = line.trim();
        if !(line.starts_with("} else") && line.ends_with('{')) {
            return false;
        }
        let Some(value) = lines.get(header + 1) else {
            return false;
        };
        if value.trim().trim_end_matches(',') == first {
            return true;
        }
        header += 2;
    }
    false
}

/// Whether every `{ .. }` arm on one line holds the same statement, so the
/// predicate decides nothing the next line can observe.
///
/// Braces are located on the comment-and-string-masked copy (same length, so
/// the offsets line up), but the arms are compared as written: masking blanks
/// string literals, which would make `r = "yes";` and `r = "low";` look equal.
/// A nested block inside an arm (`if a { if b { .. } else { .. } } else { .. }`)
/// is not judged: the outer arms say nothing about the inner predicate, so the
/// reading declines and the caller keeps its established behavior.
///
/// Every seam on one line asks this about the same line, so a long line's
/// answer is kept per thread (#15189).
fn inline_arms_all_agree(line: &str) -> bool {
    thread_local! {
        static LAST_LINE: LastTextAnswer = const { std::cell::Cell::new(None) };
    }
    remembered_answer(&LAST_LINE, line, scan_inline_arms_all_agree)
}

/// One thread's last long text and a pure reading's answer for it.
type LastTextAnswer = std::cell::Cell<Option<(String, bool)>>;

/// `scan(text)`, kept in `last` for a long text: every seam of an owner
/// asks the same reading of the same body or line, which a 1,900-arm
/// `else if` chain otherwise re-read once per arm (#15189). A text shorter
/// than the floor is cheaper to scan than to copy. `Cell::take` keeps this
/// free of borrow panics.
fn remembered_answer(
    last: &'static std::thread::LocalKey<LastTextAnswer>,
    text: &str,
    scan: fn(&str) -> bool,
) -> bool {
    const MEMO_MIN_BYTES: usize = 1024;
    if text.len() < MEMO_MIN_BYTES {
        return scan(text);
    }
    let (kept, answer) = last
        .with(std::cell::Cell::take)
        .filter(|(kept, _)| kept == text)
        .unwrap_or_else(|| (text.to_string(), scan(text)));
    last.with(|cell| cell.set(Some((kept, answer))));
    answer
}

#[cfg(test)]
thread_local! {
    /// Test-only counts of the full readings behind the per-thread memos on
    /// this thread, so a test can assert repeated seams do not re-read
    /// (#15189): `(inline arm scans, body mutation scans)`.
    static FLOW_SCANS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

/// The uncached reading behind [`inline_arms_all_agree`].
fn scan_inline_arms_all_agree(line: &str) -> bool {
    #[cfg(test)]
    FLOW_SCANS.with(|cell| {
        let (arms, bodies) = cell.get();
        cell.set((arms + 1, bodies));
    });
    let masked = crate::analysis::language::mask_rust_comments_and_strings(line);
    if masked.len() != line.len() {
        return false;
    }
    let mut arms = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (index, ch) in masked.char_indices() {
        match ch {
            '{' => {
                if depth == 0 {
                    start = index + 1;
                } else {
                    return false;
                }
                depth += 1;
            }
            '}' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    let Some(arm) = line.get(start..index) else {
                        return false;
                    };
                    arms.push(arm.trim().trim_end_matches(';').trim());
                }
            }
            _ => {}
        }
    }
    arms.split_first().is_some_and(|(first, rest)| {
        !first.is_empty() && !rest.is_empty() && rest.iter().all(|arm| arm == first)
    })
}

/// Whether the predicate line of `owner_fn` at `probe_line` is a one-line `if`
/// whose arms all hold the same statement, so the condition decides nothing a
/// test can observe. The shared owner of that reading for diff and repo seams
/// (#10880, #12053).
pub(in crate::analysis) fn predicate_line_arms_all_agree(
    owner_fn: Option<&FunctionSummary>,
    probe_line: usize,
) -> bool {
    owner_fn.is_some_and(|function| {
        function
            .body
            .lines()
            .nth(probe_line.saturating_sub(function.start_line))
            .is_some_and(inline_arms_all_agree)
    })
}

/// Whether the `if` at `probe_line` only runs unit-returning calls in its arms,
/// so flipping the predicate cannot change a return, error, or field value — only
/// which side effect runs (#5384).
pub(in crate::analysis) fn predicate_branch_side_effect_only(
    owner_fn: Option<&FunctionSummary>,
    probe_line: usize,
) -> bool {
    owner_fn.is_some_and(|function| {
        !body_may_mutate_locals(&function.body)
            && if_statement_arms(function, probe_line)
                .is_some_and(|arms| arms.iter().all(|arm| arm_is_side_effect_only(arm)))
    })
}

/// Whether the owner body can mutate a local through a `&mut` borrow or a
/// `let mut` binding. A unit-returning call such as `bump(&mut x);`, or one
/// through a mutable alias, can change a value the owner later returns, so
/// independence from the return cannot be established. Fail closed (#5384): keep the
/// established return-value sink for such owners.
///
/// Every predicate probe of an owner asks this about the same body, so a
/// long body's answer is kept per thread (#15189).
fn body_may_mutate_locals(body: &str) -> bool {
    thread_local! {
        static LAST_BODY: LastTextAnswer = const { std::cell::Cell::new(None) };
    }
    remembered_answer(&LAST_BODY, body, scan_body_may_mutate_locals)
}

/// The uncached reading behind [`body_may_mutate_locals`].
fn scan_body_may_mutate_locals(body: &str) -> bool {
    #[cfg(test)]
    FLOW_SCANS.with(|cell| {
        let (arms, bodies) = cell.get();
        cell.set((arms, bodies + 1));
    });
    let masked = crate::analysis::extract::mask_comments_and_strings(body);
    masked.contains("&mut") || masked.contains("let mut ") || masked.contains("ref mut ")
}

pub(in crate::analysis) fn predicate_branch_side_effect_only_in_body(
    body: &str,
    start_line: usize,
    probe_line: usize,
) -> bool {
    !body_may_mutate_locals(body)
        && if_statement_arms_in_body(body, start_line, probe_line)
            .is_some_and(|arms| arms.iter().all(|arm| arm_is_side_effect_only(arm)))
}

fn if_statement_arms(function: &FunctionSummary, probe_line: usize) -> Option<Vec<String>> {
    if_statement_arms_in_body(&function.body, function.start_line, probe_line)
}

fn if_statement_arms_in_body(
    body: &str,
    start_line: usize,
    probe_line: usize,
) -> Option<Vec<String>> {
    let masked = crate::analysis::extract::mask_comments_and_strings(body);
    if masked.len() != body.len() {
        return None;
    }
    let line_start: usize = masked
        .split_inclusive('\n')
        .take(probe_line.saturating_sub(start_line))
        .map(str::len)
        .sum();
    let from_line = &masked[line_start..];
    let line = from_line.lines().next().unwrap_or("");
    if !line.trim_start().starts_with("if ") {
        return None;
    }
    let mut cursor = line_start + from_line.find("if ").unwrap_or(0);
    let mut arms: Vec<String> = Vec::new();
    loop {
        let Some(open) = masked[cursor..].find('{').map(|at| cursor + at) else {
            return if arms.is_empty() { None } else { Some(arms) };
        };
        let (body_range, end) = braced_block_range(&masked[open..])?;
        let text: String = body[open + body_range.start..open + body_range.end]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        arms.push(text);
        cursor = open + end;
        let rest = masked[cursor..].trim_start();
        let Some(after_else) = rest.strip_prefix("else") else {
            break;
        };
        cursor = masked.len() - after_else.len();
        let after_else = after_else.trim_start();
        if !after_else.starts_with('{') {
            return None;
        }
    }
    (!arms.is_empty()).then_some(arms)
}

fn arm_is_side_effect_only(arm: &str) -> bool {
    let arm = arm.trim();
    if arm.is_empty() {
        return true;
    }
    // A trailing expression without `;` (`one()` or `log(); compute()`) is the
    // arm's value, not a discarded call, so only arms ending in `;` qualify.
    if !arm.ends_with(';') {
        return false;
    }
    arm.split(';').all(|stmt| {
        let stmt = stmt.trim();
        stmt.is_empty() || statement_is_unit_side_effect(stmt)
    })
}

fn statement_is_unit_side_effect(stmt: &str) -> bool {
    let lower = stmt.to_ascii_lowercase();
    if lower.starts_with("return ")
        || lower.starts_with("break")
        || lower.starts_with("continue")
        || lower.starts_with("if ")
        || lower.starts_with("match ")
        || lower.starts_with("for ")
        || lower.starts_with("while ")
        || lower.starts_with("loop ")
    {
        return false;
    }
    // Early-exit macros expand to a return or a diverging call, so they are not
    // discarded unit side effects.
    let head = lower.split('(').next().unwrap_or("").trim();
    if let Some(name) = head.strip_suffix('!') {
        let name = name.trim();
        let name = name.rsplit("::").next().unwrap_or(name).trim();
        if matches!(
            name,
            "bail" | "ensure" | "return_err" | "panic" | "unreachable" | "todo" | "unimplemented"
        ) {
            return false;
        }
    }
    for method in [
        ".push(",
        ".push_str(",
        ".push_back(",
        ".push_front(",
        ".insert(",
        ".extend(",
        ".extend_from_slice(",
        ".append(",
        ".remove(",
        ".swap_remove(",
        ".pop(",
        ".pop_back(",
        ".pop_front(",
        ".clear(",
        ".truncate(",
        ".retain(",
        ".retain_mut(",
        ".drain(",
        ".dedup(",
        ".dedup_by(",
        ".dedup_by_key(",
        ".sort(",
        ".sort_by(",
        ".sort_by_key(",
        ".sort_unstable(",
        ".sort_unstable_by(",
        ".sort_unstable_by_key(",
        ".reverse(",
        ".resize(",
        ".resize_with(",
        ".split_off(",
        ".swap(",
        ".fill(",
        ".entry(",
        ".get_mut(",
        ".iter_mut(",
        ".take(",
        ".replace(",
    ] {
        if lower.contains(method) {
            return false;
        }
    }
    if stmt.contains('=') {
        let collapsed = stmt
            .replace("==", "")
            .replace("!=", "")
            .replace("<=", "")
            .replace(">=", "");
        if collapsed.contains('=') {
            return false;
        }
    }
    if stmt.ends_with('?') {
        return false;
    }
    // A `&mut` argument can write a local the owner later returns (#5384).
    if stmt.contains("&mut") {
        return false;
    }
    stmt.contains('(')
}

fn next_branch_value(
    owner_fn: Option<&FunctionSummary>,
    probe_line: usize,
    predicate_operands: &[String],
) -> Option<LocalTextFact> {
    let function = owner_fn?;
    let start_index = probe_line.saturating_sub(function.start_line);
    let adjacent_offset = start_index + 1;
    if chain_repeats_adjacent_value(&function.body, adjacent_offset) {
        return None;
    }
    // A one-line `if` whose arms hold the same statement (`if c { r = 1; }
    // else { r = 1; }`) decides nothing the next line can observe, so that
    // line is not the predicate's produced value (#10880; #9843 for the tail
    // form). Arms that differ keep the adjacency rule: `let r = if c { 1 }
    // else { 0 };` really does feed `r` to the next line.
    if predicate_line_arms_all_agree(owner_fn, probe_line) {
        return None;
    }
    function
        .body
        .lines()
        .enumerate()
        .skip(adjacent_offset)
        .find_map(|(offset, line)| {
            let text = line.trim().trim_end_matches(',').to_string();
            if !looks_like_branch_tail_expression(&text) {
                return None;
            }
            // The line immediately after the predicate is trusted without
            // token correlation: for `if cond { value }`, `value` is the
            // branch's produced result by control-flow adjacency alone, even
            // when it shares no identifier with `cond` (e.g. a fixed literal
            // like `"ok".to_string()`). Any later candidate must correlate —
            // otherwise a forward scan can walk past the real branch body
            // into unrelated code and credit an unconnected value.
            if offset != adjacent_offset
                && !predicate_operands
                    .iter()
                    .any(|operand| contains_operand_token(&text, operand))
            {
                return None;
            }
            Some(LocalTextFact {
                line: function.start_line + offset,
                text,
            })
        })
}

fn first_field_construction(
    owner_fn: Option<&FunctionSummary>,
    probe_line: usize,
    predicate_operands: &[String],
) -> Option<LocalTextFact> {
    owner_fn.and_then(|function| {
        function
            .body
            .lines()
            .enumerate()
            .skip(probe_line.saturating_sub(function.start_line))
            .find_map(|(offset, line)| {
                let text = line.trim().trim_end_matches(',').to_string();
                let is_relevant_field = looks_like_field_assignment(&text)
                    && predicate_operands
                        .iter()
                        .any(|operand| contains_operand_token(&text, operand));
                if is_relevant_field {
                    Some(LocalTextFact {
                        line: function.start_line + offset,
                        text,
                    })
                } else {
                    None
                }
            })
    })
}

pub(super) fn flow_sink(
    kind: FlowSinkKind,
    text: impl Into<String>,
    line: usize,
    owner: Option<SymbolId>,
) -> FlowSinkFact {
    FlowSinkFact {
        kind,
        text: text.into(),
        line,
        owner,
    }
}

/// Returns true when the effect cannot escape the function's observable boundary.
///
/// Three categories (conservative — only provably-local cases flagged):
/// 1. `println!` / `eprintln!` — stdout macros that produce no capturable
///    artifact from a static-analysis perspective.  `log::` / `tracing::` are
///    KEPT as LogMessage (they go to a capturable sink).
/// 2. `.push(..)` / `.insert(..)` / `.write(..)` on a provably function-local
///    receiver — scanned from `owner_fn.body` for a `let [mut] <recv> = …`
///    binding with no subsequent `return <recv>` or field-store of `<recv>`.
/// 3. Trait-object receiver (`&dyn` / `Box<dyn`) — we cannot statically prove
///    where dispatch resolves.
fn is_non_escaping_effect(text: &str, owner_fn: Option<&FunctionSummary>) -> bool {
    let trimmed = text.trim();
    // Category 1: stdout macros (but NOT log:: / tracing:: which are capturable)
    if is_stdout_macro(trimmed) {
        return true;
    }
    // Category 3: trait-object receiver  (&dyn Trait::m or Box<dyn Trait>::m)
    if has_trait_object_receiver(trimmed) {
        return true;
    }
    // Category 2: local-dropped collection receiver
    if let Some(receiver) = collection_receiver(trimmed)
        && is_function_local_dropped_receiver(&receiver, owner_fn)
    {
        return true;
    }
    false
}

/// True for `println!(…)` / `eprintln!(…)` but NOT `log::`, `tracing::`,
/// `info!(`, `warn!(`, etc.  Those go to a capturable sink and stay as
/// `LogMessage`.
fn is_stdout_macro(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    // Must start with the macro name to avoid matching a call like
    // `do_println(x)`.
    lower.trim_start().starts_with("println!(") || lower.trim_start().starts_with("eprintln!(")
}

/// True when the receiver is an opaque trait object.
/// We look for `(&dyn` / `(Box<dyn` in the call chain.
fn has_trait_object_receiver(text: &str) -> bool {
    text.contains("&dyn ") || text.contains("Box<dyn ")
}

/// Extract the receiver name from `.push(` / `.insert(` / `.write(` calls,
/// e.g. `vec.push(x)` → `Some("vec")`, `self.push(x)` → `None` (self escapes).
fn collection_receiver(text: &str) -> Option<String> {
    for method in &[".push(", ".insert(", ".write("] {
        if let Some(dot_pos) = text.find(method) {
            // Walk backwards to find the receiver name
            let before = &text[..dot_pos];
            let receiver = before
                .split(|ch: char| !crate::analysis::is_name_letter(ch) && ch != '_')
                .next_back()
                .unwrap_or("")
                .to_string();
            if !receiver.is_empty() && receiver != "self" {
                return Some(receiver);
            }
            // receiver is `self` or empty — cannot determine, leave as Yes
        }
    }
    None
}

/// Returns true when `receiver` is provably declared and dropped inside
/// `owner_fn` — i.e. there is a `let [mut] <receiver> = …` in the body and
/// no `return <receiver>` / `self.<field> = <receiver>` after it.
fn is_function_local_dropped_receiver(receiver: &str, owner_fn: Option<&FunctionSummary>) -> bool {
    let Some(function) = owner_fn else {
        return false;
    };
    let body = &function.body;
    // Check for a let binding of this receiver
    let let_pat_plain = format!("let {receiver} =");
    let let_pat_mut = format!("let mut {receiver} =");
    let has_local_binding = body.contains(&let_pat_plain) || body.contains(&let_pat_mut);
    if !has_local_binding {
        return false;
    }
    // Check it does NOT escape via return or field-store
    let escapes = body.contains(&format!("return {receiver}"))
        || body.contains(&format!("return {receiver};"))
        || body.contains(&format!("self. = {receiver}")) // self.<any_field> = recv
        || body
            .lines()
            .any(|line| looks_like_field_store_of(line, receiver));
    !escapes
}

/// Heuristic: `self.<field> = <receiver>` lines escape the receiver.
fn looks_like_field_store_of(line: &str, receiver: &str) -> bool {
    let trimmed = line.trim();
    // Pattern: `self.<ident> = <receiver>` or `self.<ident> = <receiver>;`
    if !trimmed.starts_with("self.") {
        return false;
    }
    let suffix = &trimmed["self.".len()..];
    // There should be ` = <receiver>` somewhere after the field name
    suffix.contains(&format!("= {receiver}")) || suffix.contains(&format!("= {receiver};"))
}

/// Returns true when the call-chain tail provably discards the returned value,
/// meaning the changed call cannot propagate through a return/error/field path.
///
/// Conservative: only matches exact tail patterns so `x.ok().map(f)` is NOT
/// flagged (the value continues to flow).
fn value_is_swallowed(text: &str) -> bool {
    let trimmed = text.trim();
    // Pattern 1: wildcard-discard binding — `let _ = expr;` and
    // `let _: <ty> = expr;` across any legal whitespace (#2401, #3233).
    // Same shared predicate as the infection stage's `is_wildcard_discard`,
    // so the flow and infection contracts cannot drift apart again.
    if super::text::is_wildcard_discard_binding(trimmed) {
        return true;
    }
    // Pattern 2: trailing `.ok();`  — result converted to Option and dropped
    // We strip the trailing `;` first, then check if the trimmed tail is ".ok()"
    let without_semi = trimmed.trim_end_matches(';').trim_end();
    if without_semi.ends_with(".ok()") {
        return true;
    }
    // Pattern 3: `drop(<expr>)` wrapper — explicit discard
    if trimmed.starts_with("drop(") {
        return true;
    }
    // Pattern 4: `= ();` — assignment of unit value (explicit unit discard)
    if trimmed.ends_with("= ();") || trimmed == "= ()" {
        return true;
    }
    false
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FlowEffectKind {
    Event,
    StateWrite,
    Persistence,
    Log,
    Config,
}

impl FlowEffectKind {
    /// First matching group wins when an expression names several effects.
    const RULES: &[(Self, &[&str])] = &[
        (
            Self::Log,
            &[
                "log::",
                "tracing::",
                "println!(",
                "eprintln!(",
                "trace!(",
                "debug!(",
                "info!(",
                "warn!(",
                "error!(",
            ],
        ),
        (
            Self::Config,
            &[
                "config.",
                "settings.",
                ".set_config(",
                ".configure(",
                ".set_option(",
                ".set_default(",
                ".set_var(",
            ],
        ),
        (
            Self::Persistence,
            &[".save(", ".persist(", ".store(", ".commit(", ".upsert("],
        ),
        (
            Self::Event,
            &[
                ".publish(",
                ".emit(",
                ".send(",
                ".dispatch(",
                ".notify(",
                ".enqueue(",
            ],
        ),
        (
            Self::StateWrite,
            &[
                ".write(",
                ".insert(",
                ".push(",
                ".remove(",
                ".delete(",
                ".increment(",
                ".replace(",
                ".clear(",
                ".extend(",
            ],
        ),
    ];

    /// `text` is the expression as written; matching ignores ASCII case.
    ///
    /// A needle that starts with a name (`config.`, `log::`, `info!(`)
    /// must start a name segment (#20534): `config.`, `app_config.` and
    /// `appConfig.` count, `reconfig.` does not. A needle that starts with
    /// `.` is an exact method spelling. Whether `.store(` is called on a
    /// repository or on an unrelated type cannot be read from the text, so
    /// it still selects the sink kind; the kind labels the effect and does
    /// not by itself credit a test.
    fn from_text(text: &str) -> Option<Self> {
        let lowered = text.to_ascii_lowercase();
        Self::RULES
            .iter()
            .find(|(_, needles)| {
                needles
                    .iter()
                    .any(|needle| needle_starts_a_name_segment(text, &lowered, needle))
            })
            .map(|(kind, _)| *kind)
    }

    fn sink_kind(self) -> FlowSinkKind {
        match self {
            Self::Event => FlowSinkKind::EventCall,
            Self::StateWrite => FlowSinkKind::StateWrite,
            Self::Persistence => FlowSinkKind::Persistence,
            Self::Log => FlowSinkKind::LogMessage,
            Self::Config => FlowSinkKind::ConfigChange,
        }
    }
}

/// Whether lower-case `needle` occurs in `text` (whose ASCII-lowered form is
/// `lowered`) at a place where its leading name begins a name segment: at
/// the start, after a non-alphanumeric character, or at a lower-to-upper
/// case step. A needle that does not begin with a name matches anywhere.
fn needle_starts_a_name_segment(text: &str, lowered: &str, needle: &str) -> bool {
    if !needle.starts_with(|ch: char| ch.is_ascii_alphanumeric()) {
        return lowered.contains(needle);
    }
    lowered.match_indices(needle).any(|(at, _)| {
        let Some(previous) = text.get(..at).and_then(|head| head.chars().next_back()) else {
            return true;
        };
        if !previous.is_alphanumeric() {
            return true;
        }
        let first = text.get(at..).and_then(|tail| tail.chars().next());
        !previous.is_uppercase() && first.is_some_and(char::is_uppercase)
    })
}

fn effect_sink_kind(text: &str) -> FlowSinkKind {
    FlowEffectKind::from_text(text)
        .map(FlowEffectKind::sink_kind)
        .unwrap_or(FlowSinkKind::CallEffect)
}

/// The error-variant sink of an ErrorPath probe. A statement-level
/// `<expr>.ok_or(Type::Variant)?` / `.ok_or_else(|| Type::Variant)?`
/// (#6695) returns `Err(Type::Variant)` from the owner, so its sink is that
/// error — but only when the line sits directly in the owner's body, where
/// the `?` returns from the owner itself. Every other shape keeps the
/// existing text.
fn error_path_sink_text(probe: &Probe, owner_fn: Option<&FunctionSummary>) -> String {
    if exact_error_variant(&probe.expression).is_none()
        && let Some(variant) = question_mark_error_variant(&probe.expression)
        && question_mark_returns_from_owner(probe, owner_fn)
        && owner_error_type_names_variant_enum(owner_fn, &variant)
    {
        return format!("Result::Err({variant})");
    }
    result_error_text(&probe.expression)
}

/// The error variant a changed line makes its owner return, for repo-mode
/// seams (#6915): [`changed_error_variant`] gated the way diff mode gates its
/// error-path sink. A `<expr>.ok_or(Type::Variant)?` line (no `Err(..)`
/// construction) returns `Type::Variant` only when the owner's declared
/// `Result<_, E>` names that variant's enum; otherwise `?` converts the error
/// through `From` and the owner returns another value, so the identity is
/// opaque (`None`, fail-closed). An `Err(Type::Variant)` construction keeps
/// its identity unchanged.
pub(in crate::analysis) fn owner_returned_error_variant(
    expression: &str,
    owner: &FunctionSummary,
) -> Option<String> {
    let variant = changed_error_variant(expression)?;
    if exact_error_variant(expression).is_none()
        && question_mark_error_variant(expression).is_some()
        && !owner_error_type_names_variant_enum(Some(owner), &variant)
    {
        return None;
    }
    Some(variant)
}

/// Whether the owner's declared return type is `Result<_, E>` with `E` the
/// enum the `ok_or` variant belongs to (PR #6786 review, Devin). `?`
/// converts the error through `From` when the owner returns another error
/// type (`Inner::Bad` becomes `Outer::Wrapped`), so the variant is the
/// owner's returned error only when the types agree. The variant's enum path
/// and the error type must be textually equal after dropping one leading
/// `crate::` or `self::` (a final-segment match let `other::E::Bad` pass for
/// an owner returning a different `E`; PR #6786 review, CodeRabbit). A type
/// alias (`Result<T>`, `io::Result<T>`, `Result<T, Error>` naming an alias),
/// an imported-path spelling difference, `Self`, a `fn`-level generic
/// parameter of that name, or an unparsed signature answers `false`
/// (fail-closed).
fn owner_error_type_names_variant_enum(owner_fn: Option<&FunctionSummary>, variant: &str) -> bool {
    fn local_path(path: &str) -> &str {
        let path = path.trim();
        path.strip_prefix("crate::")
            .or_else(|| path.strip_prefix("self::"))
            .unwrap_or(path)
    }
    let Some(function) = owner_fn else {
        return false;
    };
    let Some((enum_path, _)) = variant.rsplit_once("::") else {
        return false;
    };
    let enum_path = local_path(enum_path);
    let Some(returned) = super::owner_pin::declared_return_type(&function.body) else {
        return false;
    };
    let returned = returned.trim();
    let Some(arguments) = ["Result<", "std::result::Result<", "core::result::Result<"]
        .iter()
        .find_map(|prefix| returned.strip_prefix(prefix))
        .and_then(|rest| rest.strip_suffix('>'))
    else {
        return false;
    };
    // Split the generic arguments at depth-zero commas.
    let mut depth = 0i32;
    let mut parts = Vec::new();
    let mut start = 0;
    for (offset, character) in arguments.char_indices() {
        match character {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&arguments[start..offset]);
                start = offset + 1;
            }
            _ => {}
        }
    }
    parts.push(&arguments[start..]);
    let [_, error_type] = parts.as_slice() else {
        return false;
    };
    let error_type = local_path(error_type);
    !error_type.is_empty()
        && error_type.chars().all(|character| {
            crate::analysis::name_letter::is_settled_name_letter(character)
                || character == '_'
                || character == ':'
        })
        && error_type == enum_path
        && fn_generic_parameters(&function.body).is_some_and(|names| !names.contains(&error_type))
}

/// The names a `fn` header's own generic parameter list declares
/// (`fn parse<'a, E: From<X>, const N: usize>` -> `["E", "N"]`); lifetimes
/// are skipped. `Some(vec![])` when the name is followed directly by `(`;
/// `None` when the header cannot be read (fail-closed for the caller).
fn fn_generic_parameters(definition: &str) -> Option<Vec<&str>> {
    let masked_fn = definition.find("fn ")?;
    let after_fn = definition[masked_fn + "fn ".len()..].trim_start();
    let name_len = after_fn
        .find(|character: char| !(crate::analysis::is_name_letter(character) || character == '_'))
        .unwrap_or(after_fn.len());
    let rest = after_fn[name_len..].trim_start();
    if rest.starts_with('(') {
        return Some(Vec::new());
    }
    let generics = rest.strip_prefix('<')?;
    let mut names = Vec::new();
    let mut depth = 0i32;
    let mut item_start = 0;
    let mut previous = ' ';
    for (offset, character) in generics.char_indices() {
        let arrow = previous == '-';
        previous = character;
        match character {
            // The `>` of a `Fn(..) -> T` bound's arrow closes nothing.
            '>' if arrow => {}
            '<' | '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            '>' if depth == 0 => {
                names.extend(generic_item_name(&generics[item_start..offset]));
                return Some(names);
            }
            '>' => depth -= 1,
            ',' if depth == 0 => {
                names.extend(generic_item_name(&generics[item_start..offset]));
                item_start = offset + 1;
            }
            _ => {}
        }
    }
    None
}

/// Whether a `?` on the probe's line returns from the owner function: the
/// owner body's line at the probe matches the changed expression, and no
/// enclosing delimiter between the owner's body brace and that line opens a
/// closure, an `async`/`try` block, a nested item, a macro body, or a call
/// argument list (where `?` would return from something else, or the line
/// could be a closure body without braces). Lexical and bounded over the
/// masked body; an unclear shape answers `false` (fail-closed).
fn question_mark_returns_from_owner(probe: &Probe, owner_fn: Option<&FunctionSummary>) -> bool {
    let Some(function) = owner_fn else {
        return false;
    };
    let Some(offset) = probe.location.line.checked_sub(function.start_line) else {
        return false;
    };
    if offset == 0 {
        return false;
    }
    // The extract mask also blanks character literals (keeping lifetimes and
    // loop labels as code): a `'}'` or `')'` inside a closure would
    // otherwise pop the closure's delimiter and let a closure-local `?`
    // read as returning from the owner.
    let masked = crate::analysis::extract::mask_comments_and_strings(&function.body);
    let lines: Vec<&str> = masked.lines().collect();
    let expression = crate::analysis::extract::mask_comments_and_strings(&probe.expression);
    if lines.get(offset).map(|line| line.trim()) != Some(expression.trim()) {
        return false;
    }
    let mut owner_body_opened = false;
    // One entry per open delimiter: `true` for a brace whose head is a
    // plain block (`if`/`for`/`loop`/`match` arm/`else`/`unsafe`/bare).
    let mut open: Vec<bool> = Vec::new();
    let mut head = String::new();
    for line in &lines[..offset] {
        for character in line.chars().chain(std::iter::once('\n')) {
            match character {
                '{' => {
                    if owner_body_opened {
                        open.push(plain_block_head(&head));
                    } else if open.is_empty() {
                        owner_body_opened = true;
                    } else {
                        open.push(false);
                    }
                    head.clear();
                }
                '(' | '[' => {
                    open.push(false);
                    head.push(character);
                }
                '}' | ')' | ']' => {
                    if character == '}' && open.is_empty() {
                        // The owner body closed before the probe line.
                        return false;
                    }
                    if open.pop().is_none() {
                        return false;
                    }
                    if character == '}' {
                        head.clear();
                    } else {
                        head.push(character);
                    }
                }
                ';' => head.clear(),
                _ => head.push(character),
            }
        }
    }
    // The text since the last `{`, `}` or `;` is the head of the probe line's
    // own statement. A closure head there (`let f = |c|` with its body on
    // the next line, no brace) makes the `?` return from the closure, so
    // the head must read as a plain statement start (PR #6786 review).
    owner_body_opened && open.iter().all(|plain| *plain) && plain_block_head(&head)
}

/// Whether the text before a `{` opens a block a `?` passes straight
/// through: no closure pipe, no macro bang, and none of the item or
/// coroutine keywords that start a new return target.
fn plain_block_head(head: &str) -> bool {
    !head.contains('|')
        && !head.contains('!')
        && !head
            .split(|character: char| {
                !crate::analysis::is_name_letter(character) && character != '_'
            })
            .any(|word| {
                matches!(
                    word,
                    "async"
                        | "try"
                        | "move"
                        | "fn"
                        | "impl"
                        | "trait"
                        | "struct"
                        | "enum"
                        | "union"
                        | "mod"
                        | "const"
                        | "static"
                        | "gen"
                )
            })
}

/// `Err(..)`, or a qualified or turbofish constructor such as
/// `Err::<T, E>(E::X)` whose variant reads exactly.
fn constructs_result_error(text: &str) -> bool {
    spells_result_err(text)
}

fn result_error_text(text: &str) -> String {
    if let Some(variant) = exact_error_variant(text) {
        return format!("Result::Err({variant})");
    }
    if let Some(start) = text.find("Err(") {
        let error = text[start..]
            .trim()
            .trim_start_matches("return ")
            .trim_end_matches(';')
            .trim_end_matches(',')
            .to_string();
        return format!("Result::{error}");
    }
    return_sink_text(text)
}

/// Every line's trailing `//` or `/* */` comment removed; string contents are
/// kept intact (#21935).
pub(in crate::analysis) fn strip_trailing_line_comments(text: &str) -> String {
    text.lines()
        .map(without_trailing_comment)
        .collect::<Vec<_>>()
        .join("\n")
}

pub(in crate::analysis) fn return_sink_text(text: &str) -> String {
    strip_trailing_line_comments(text)
        .trim()
        .trim_start_matches("return ")
        .trim_end_matches(';')
        .trim_end_matches(',')
        .trim()
        .to_string()
}

/// `text` without a comment that ends it (`Some(0) // note`,
/// `Some(0) /* note */`). Return facts keep the whole source line, so a
/// trailing comment would otherwise become part of the sink's identity and
/// no witness of the returned expression could match it. Comment markers
/// inside a string or char literal are not comments: the cut is made only
/// where the masked text ends and a real comment starts.
fn without_trailing_comment(text: &str) -> &str {
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let code_end = masked.trim_end().len();
    match text.get(code_end..) {
        Some(rest)
            if rest.trim_start().starts_with("//") || rest.trim_start().starts_with("/*") =>
        {
            &text[..code_end]
        }
        _ => text,
    }
}

fn call_effect_text(text: &str) -> String {
    return_sink_text(text)
}

fn field_sink_text(text: &str) -> String {
    return_sink_text(text)
}

fn looks_like_field_assignment(text: &str) -> bool {
    let Some((field, _)) = text.split_once(':') else {
        return false;
    };
    if text.contains("::") {
        return false;
    }
    let field = field.trim();
    !field.is_empty()
        && field
            .chars()
            .all(|ch| crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_')
        && field
            .chars()
            .next()
            .is_some_and(|ch| ch == '_' || ch.is_alphabetic())
}

fn looks_like_branch_tail_expression(text: &str) -> bool {
    if text.is_empty()
        || text == "{"
        || text == "}"
        || text.starts_with("else")
        || text.starts_with("//")
        || text.starts_with("let ")
        || text.ends_with(';')
    {
        return false;
    }
    if text.contains(" = ")
        || text.contains(" += ")
        || text.contains(" -= ")
        || text.contains(" *= ")
        || text.contains(" /= ")
    {
        return false;
    }
    is_obvious_return_expression(text)
}

fn is_obvious_return_expression(text: &str) -> bool {
    let trimmed = text.trim();
    trimmed.starts_with("return ")
        || trimmed.starts_with("Ok(")
        || trimmed.starts_with("Some(")
        || trimmed.contains("Err(")
        || trimmed.contains('(')
        || trimmed.contains('"')
        || trimmed.chars().any(|ch| ch.is_ascii_digit())
        // #15029: a char literal is a value as plainly as a digit or a
        // string literal is (`c == ',' || c == ';'`).
        || contains_char_literal(trimmed)
        || [" + ", " - ", " * ", " / ", " % "]
            .iter()
            .any(|operator| trimmed.contains(operator))
}

/// Whether `text` holds a char literal: `'x'` or an escape such as `'\\n'`.
/// A lifetime (`'a`) has no closing quote right after its first char, so it
/// is not one.
fn contains_char_literal(text: &str) -> bool {
    text.match_indices('\'').any(|(at, _)| {
        let mut chars = text[at + 1..].chars();
        match chars.next() {
            // An escape: the escaped char, then a closing quote within the
            // longest escape (`\\u{10FFFF}`).
            Some('\\') => chars.next().is_some() && chars.take(9).any(|ch| ch == '\''),
            Some('\'') | None => false,
            Some(_) => chars.next() == Some('\''),
        }
    })
}

#[cfg(test)]
mod tests;

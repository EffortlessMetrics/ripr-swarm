use super::super::rust_index::FunctionSummary;
use super::propagation_witness::{
    PropagationWitnessV1, complete_direct_witness, is_direct_collection_state_write,
    normalize_semantic_text, valid_owner_bound_partial_witness,
};
use super::text::{exact_error_variant, question_mark_error_variant, spells_result_err};
use crate::domain::*;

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
                && normalize_semantic_text(&sink.text)
                    == normalize_semantic_text(&witness.sink.identity)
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
                    && normalize_semantic_text(&witness.sink.identity)
                        == normalize_semantic_text(&sink.text)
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
    if let Some(branch) = tail_if_branch_value(probe, owner_fn) {
        return vec![flow_sink(
            FlowSinkKind::ReturnValue,
            branch.text,
            branch.line,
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
    if predicate_branch_side_effect_only(owner_fn, probe.location.line) {
        return Vec::new();
    }
    if let Some(return_fact) = nearest_return(owner_fn, probe.location.line) {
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
    if let Some(branch) = next_branch_value(owner_fn, probe.location.line, &operands) {
        return vec![flow_sink(
            FlowSinkKind::ReturnValue,
            branch.text,
            branch.line,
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
        .find(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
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
        .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
        .filter(|token| !token.is_empty())
        .filter(|token| {
            token
                .chars()
                .next()
                .is_some_and(|ch| ch == '_' || ch.is_ascii_alphabetic())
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
    byte.is_ascii_alphanumeric() || byte == b'_'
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
    if let Some(return_fact) = nearest_return(owner_fn, probe.location.line) {
        // #15274: an arm value of a one-line tail `if` (`if c { None } else
        // { None }`) is itself the returned value, as it is when rustfmt puts
        // the arm on a line of its own; the whole `if` on the line is not.
        if return_fact.line == probe.location.line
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
        if let Some(tail) = bare_name_returned_tail(probe, owner_fn) {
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
    use crate::analysis::syntax::parse_clean_source_file;
    use ra_ap_syntax::{AstNode, ast};

    let returned = returned.trim();
    let arm = arm.trim();
    if !returned.starts_with("if ") || returned.contains('\n') || arm.is_empty() {
        return false;
    }
    let Some(parse) = parse_clean_source_file(&format!("fn __ripr_tail() {{ {returned}\n}}"))
    else {
        return false;
    };
    let Some(ast::Expr::IfExpr(if_expr)) = parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .next()
        .and_then(|function| function.body()?.tail_expr())
    else {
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
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let mut at = 0;
    std::iter::from_fn(move || {
        loop {
            let rest = text.get(at..)?;
            let start = at + rest.find(|ch: char| ch.is_ascii_alphabetic() || ch == '_')?;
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
    let ast::Expr::BinExpr(binary) = &comparison else {
        return None;
    };
    // #15027: an `||` chain carries the predicate's value to the return only
    // when the edit appends one equality arm on the same parameter
    // (`n == 1` to `n == 1 || n == 2`). Any input equal to the new literal
    // then flips the whole chain, so the chain's change is the returned
    // change. Every other connective tail keeps no sink: a changed operand
    // of `x > 1 || y` may be masked by `y`.
    let op = binary.op_kind();
    let appended_arm = matches!(op, Some(ast::BinaryOp::LogicOp(ast::LogicOp::Or)))
        && super::infection::appended_equality_arm(probe, owner).is_some();
    if !matches!(op, Some(ast::BinaryOp::CmpOp(_))) && !appended_arm {
        return None;
    }
    let actual = comparison.syntax().text().to_string();
    // Raw expression bytes retain literal identity; only trailing trivia may
    // be absent from the parser node. Masking alone could equate two strings.
    let matches_actual = |text: &str| {
        text.trim()
            .strip_prefix(actual.trim())
            .is_some_and(|rest| code(rest).is_empty())
    };
    if !matches_actual(&probe.expression) || !matches_actual(probe.after.as_deref()?) {
        return None;
    }
    let offset = line.checked_sub(owner.start_line)?;
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&owner.body);
    if masked.lines().nth(offset)?.matches(&expression).count() != 1 {
        return None;
    }
    Some(LocalTextFact {
        line,
        text: expression,
    })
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
        .is_some_and(|ch| ch == '_' || ch.is_ascii_lowercase())
        && name
            .chars()
            .all(|ch| ch == '_' || ch.is_ascii_lowercase() || ch.is_ascii_digit())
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
    let mut at_probe = returned.iter().filter(|path| {
        line_of(path.syntax()) == Some(probe.location.line)
            && path.path().is_some_and(|path| {
                path.qualifier().is_none()
                    // The segment's whole text is the name: no generics.
                    && path
                        .segment()
                        .is_some_and(|segment| segment.syntax().text() == name.as_str())
            })
    });
    let found = at_probe.next()?;
    if at_probe.next().is_some() {
        return None;
    }
    if !owner_binding_visible_at(&function, &body, found.syntax(), &name)? {
        return None;
    }
    let offset = probe.location.line.checked_sub(owner.start_line)?;
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&owner.body);
    let line = masked.lines().nth(offset)?;
    if identifiers(line)
        .filter(|(word, _, _)| *word == name)
        .count()
        != 1
    {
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
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        && text
            .chars()
            .next()
            .is_some_and(|ch| ch == '_' || ch.is_ascii_alphabetic())
}

/// A plain identifier or a `::` path of plain identifiers (`Level::High`,
/// `Self::MAX`, `limits::DEFAULT`): a unit variant, constant or binding
/// named as the branch's whole value (#15274). Generic arguments, a leading
/// `::` and a qualified `<T as Trait>::X` path are not read.
fn is_plain_path(text: &str) -> bool {
    text.split("::").all(is_plain_identifier)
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
                .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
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
    /// Classify the normalized expression once. The order is intentional:
    /// logging wins over configuration, persistence, event, and state-write
    /// signals, matching the former `FlowSinkKind` selection precedence.
    fn from_text(text: &str) -> Option<Self> {
        if looks_like_log_effect(text) {
            Some(Self::Log)
        } else if looks_like_config_effect(text) {
            Some(Self::Config)
        } else if looks_like_persistence_effect(text) {
            Some(Self::Persistence)
        } else if looks_like_event_call_effect(text) {
            Some(Self::Event)
        } else if looks_like_state_write_effect(text) {
            Some(Self::StateWrite)
        } else {
            None
        }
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

fn effect_sink_kind(text: &str) -> FlowSinkKind {
    let normalized = text.to_ascii_lowercase();
    FlowEffectKind::from_text(&normalized)
        .map(FlowEffectKind::sink_kind)
        .unwrap_or(FlowSinkKind::CallEffect)
}

fn looks_like_event_call_effect(text: &str) -> bool {
    [
        ".publish(",
        ".emit(",
        ".send(",
        ".dispatch(",
        ".notify(",
        ".enqueue(",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

fn looks_like_state_write_effect(text: &str) -> bool {
    [
        ".write(",
        ".insert(",
        ".push(",
        ".remove(",
        ".delete(",
        ".increment(",
        ".replace(",
        ".clear(",
        ".extend(",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

fn looks_like_persistence_effect(text: &str) -> bool {
    [".save(", ".persist(", ".store(", ".commit(", ".upsert("]
        .iter()
        .any(|needle| text.contains(needle))
}

fn looks_like_log_effect(text: &str) -> bool {
    text.contains("log::")
        || text.contains("tracing::")
        || [
            "println!(",
            "eprintln!(",
            "trace!(",
            "debug!(",
            "info!(",
            "warn!(",
            "error!(",
        ]
        .iter()
        .any(|needle| text.contains(needle))
}

fn looks_like_config_effect(text: &str) -> bool {
    text.contains("config.")
        || text.contains("settings.")
        || [
            ".set_config(",
            ".configure(",
            ".set_option(",
            ".set_default(",
            ".set_var(",
        ]
        .iter()
        .any(|needle| text.contains(needle))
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
            character.is_ascii_alphanumeric() || character == '_' || character == ':'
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
        .find(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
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
            .split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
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

fn return_sink_text(text: &str) -> String {
    text.trim()
        .trim_start_matches("return ")
        .trim_end_matches(';')
        .trim_end_matches(',')
        .trim()
        .to_string()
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
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        && field
            .chars()
            .next()
            .is_some_and(|ch| ch == '_' || ch.is_ascii_alphabetic())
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
mod tests {
    use super::super::propagation_witness::PathCompleteness;
    use super::*;
    use crate::analysis::facts::FunctionSourceRole;
    use crate::analysis::rust_index::ReturnFact;
    use std::path::PathBuf;

    /// #15274: the inline tail `if` names its value arms exactly, and a
    /// value only part of an arm, a multi-line `if`, or an arm with
    /// statements is not an arm.
    #[test]
    fn an_inline_tail_if_names_only_its_whole_value_arms() {
        let returned = "if x % 2 == 0 { None } else { Some(0) }";
        assert!(inline_tail_if_has_arm(returned, "None"));
        assert!(inline_tail_if_has_arm(returned, " Some(0) "));
        assert!(!inline_tail_if_has_arm(returned, "0"));
        assert!(!inline_tail_if_has_arm(returned, "x % 2 == 0"));
        assert!(!inline_tail_if_has_arm("if a { 1 }\nelse { 2 }", "1"));
        assert!(!inline_tail_if_has_arm("if a { log(); 1 } else { 2 }", "1"));
        assert!(!inline_tail_if_has_arm(
            "if a { 1 } else if b { 2 } else { 3 }",
            "3"
        ));
        assert!(!inline_tail_if_has_arm("Some(1)", "Some(1)"));
        // A trailing comment does not hide the arms.
        assert!(inline_tail_if_has_arm(
            "if a { None } else { Some(0) } // even inputs",
            "None"
        ));
    }

    /// #15189: a long line's memoized arm reading equals the scan, also
    /// when lines alternate and when only an arm's string differs.
    #[test]
    fn memoized_inline_arm_reading_equals_the_scan_for_long_lines() -> Result<(), String> {
        let chain = |arm_text: &str, last: &str| {
            let mut line = String::from("if a == 0 { r = 1; }");
            for arm in 1..200 {
                line.push_str(&format!(" else if a == {arm} {{ {arm_text} }}"));
            }
            line.push_str(&format!(" else {{ {last} }}"));
            line
        };
        let lines = [
            chain("r = 1;", "r = 1;"),
            chain("r = 1;", "r = 2;"),
            chain("r = \"yes\";", "r = \"low\";"),
            chain("r = 1; // { note", "r = 1;"),
            "if a { r = 1; } else { r = 1; }".to_string(),
        ];
        if !lines[..4].iter().all(|line| line.len() >= 1024) {
            return Err("chains must be long enough to enter the memo".to_string());
        }
        for round in 0..3 {
            for line in &lines {
                let expected = scan_inline_arms_all_agree(line);
                for _repeat in 0..round + 1 {
                    if inline_arms_all_agree(line) != expected {
                        return Err(format!(
                            "round {round}: memo differs from the scan for {line:?}"
                        ));
                    }
                }
            }
        }
        if !inline_arms_all_agree(&lines[0]) || inline_arms_all_agree(&lines[1]) {
            return Err("an all-agreeing chain and a differing chain read the same".to_string());
        }
        Ok(())
    }

    /// #15189: every seam of one long `else if` line asks the arm reading
    /// through the memo, so the full scan runs once, not once per seam.
    #[test]
    fn one_long_line_is_scanned_for_inline_arms_once_across_its_seams() -> Result<(), String> {
        let mut line = String::from("if a == 0 { 0 }");
        for arm in 1..64 {
            line.push_str(&format!(" else if a == {arm} {{ {arm} }}"));
        }
        line.push_str(" else { a }");
        if line.len() < 1024 {
            return Err(format!(
                "line is {} bytes, below the memo floor",
                line.len()
            ));
        }
        FLOW_SCANS.with(|cell| cell.set((0, 0)));
        for seam in 0..64 {
            if inline_arms_all_agree(&line) {
                return Err(format!("seam {seam}: differing arms read as agreeing"));
            }
        }
        let (arm_scans, _) = FLOW_SCANS.with(std::cell::Cell::get);
        if arm_scans != 1 {
            return Err(format!(
                "64 seams ran {arm_scans} full arm scans, expected 1"
            ));
        }
        Ok(())
    }

    /// #15189: every predicate probe of one long body asks the mutation
    /// reading through the memo, so the full scan runs once per body.
    #[test]
    fn one_long_body_is_scanned_for_local_mutation_once_across_its_probes() -> Result<(), String> {
        let filler = "    if a == 3 { 3 } else { 4 };\n".repeat(64);
        let body = format!("{{\n{filler}    let mut z = 1;\n}}");
        FLOW_SCANS.with(|cell| cell.set((0, 0)));
        for probe in 0..1900 {
            if !body_may_mutate_locals(&body) {
                return Err(format!(
                    "probe {probe}: `let mut` body read as not mutating"
                ));
            }
        }
        let (_, body_scans) = FLOW_SCANS.with(std::cell::Cell::get);
        if body_scans != 1 {
            return Err(format!(
                "1,900 probes ran {body_scans} full body scans, expected 1"
            ));
        }
        Ok(())
    }

    /// #15189: a long body's memoized mutation reading equals the scan, also
    /// when bodies alternate and when the only `&mut` sits in a comment.
    #[test]
    fn memoized_body_mutation_reading_equals_the_scan_for_long_bodies() -> Result<(), String> {
        let filler = "    if a == 1 { 1 } else { 2 };\n".repeat(64);
        let bodies = [
            format!("{{\n{filler}    bump(&mut x);\n}}"),
            format!("{{\n{filler}    // bump(&mut x);\n}}"),
            format!("{{\n{filler}    let mut y = 1;\n}}"),
            format!("{{\n{filler}}}"),
        ];
        for round in 0..3 {
            for body in &bodies {
                if body.len() < 1024 {
                    return Err("bodies must be long enough to enter the memo".to_string());
                }
                let expected = scan_body_may_mutate_locals(body);
                for _repeat in 0..round + 1 {
                    if body_may_mutate_locals(body) != expected {
                        return Err(format!("round {round}: memo differs from the scan"));
                    }
                }
            }
        }
        let answers: Vec<bool> = bodies
            .iter()
            .map(|body| body_may_mutate_locals(body))
            .collect();
        if answers != [true, false, true, false] {
            return Err(format!("mutation readings were {answers:?}"));
        }
        Ok(())
    }

    /// #7063: a turbofish `Err::<T, E>(..)` constructs the same error as
    /// `Err(..)`, so its return-value sink is the error variant, not the
    /// nearest plain return.
    #[test]
    fn turbofish_err_return_sinks_to_the_error_variant() {
        let owner = function(
            "pub fn refund(amount: i64) -> Result<i64, PayError> {\n    if amount > 10_000 {\n        return Err::<i64, PayError>(PayError::Limit);\n    }\n    Ok(amount)\n}",
        );
        for family in [ProbeFamily::ReturnValue, ProbeFamily::SideEffect] {
            let probe = probe(
                family.clone(),
                "return Err::<i64, PayError>(PayError::Limit);",
                3,
            );
            let sinks = local_flow_sinks(&probe, Some(&owner));
            assert!(
                sinks
                    .iter()
                    .any(|sink| sink.kind == FlowSinkKind::ErrorVariant
                        && sink.text == "Result::Err(PayError::Limit)"),
                "{family:?}: {sinks:?}"
            );
        }

        // A custom `MyErr::<E>(..)` constructor is not `Result::Err`; the
        // `Err::<` inside its name must not bind the error identity.
        let custom = function(
            "pub fn refund(amount: i64) -> MyErr<PayError> {\n    if amount > 10_000 {\n        return MyErr::<PayError>(PayError::Limit);\n    }\n    MyErr::<PayError>(PayError::None)\n}",
        );
        for family in [ProbeFamily::ReturnValue, ProbeFamily::SideEffect] {
            let probe = probe(
                family.clone(),
                "return MyErr::<PayError>(PayError::Limit);",
                3,
            );
            let sinks = local_flow_sinks(&probe, Some(&custom));
            assert!(
                sinks
                    .iter()
                    .all(|sink| sink.kind != FlowSinkKind::ErrorVariant),
                "{family:?}: {sinks:?}"
            );
        }

        // A discarded turbofish `Err` propagates nowhere.
        for discarded in [
            "drop(Err::<(), PayError>(PayError::Limit));",
            "let _ = Err::<(), PayError>(PayError::Limit);",
        ] {
            let probe = probe(ProbeFamily::SideEffect, discarded, 3);
            let sinks = local_flow_sinks(&probe, Some(&owner));
            assert!(
                sinks.iter().all(|sink| sink.kind == FlowSinkKind::Unknown),
                "{discarded}: {sinks:?}"
            );
        }
    }

    /// #15029: a char-literal chain on the owner's tail sinks to the return
    /// like its integer twin; a lifetime is not a char literal.
    #[test]
    fn char_literal_tail_reaches_the_return_sink() {
        for text in [
            "c == ',' || c == ';'",
            "c == '\\n'",
            "c == '\\''",
            "c == '\\u{1F600}'",
        ] {
            assert!(contains_char_literal(text), "{text}");
            assert!(is_obvious_return_expression(text), "{text}");
        }
        for text in ["x as &'a str", "a || b", "'", "''", "'a"] {
            assert!(!contains_char_literal(text), "{text}");
        }
        let owner = tail_owner("pub fn is_sep(c: char) -> bool {\n    c == ',' || c == ';'\n}");
        let probe = probe(ProbeFamily::ReturnValue, "c == ',' || c == ';'", 2);
        let sinks = local_flow_sinks(&probe, Some(&owner));
        assert_eq!(sinks.len(), 1, "{sinks:?}");
        assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue, "{sinks:?}");
    }

    /// #15274: the return-value probe of a comparison that is the owner's
    /// whole tail reaches the return sink whatever its operands spell, as
    /// its predicate twin does.
    #[test]
    fn name_only_comparison_tail_reaches_the_return_sink() {
        for (body, expression) in [
            (
                "pub fn over_limit(n: u32) -> bool {\n    n >= LIMIT\n}",
                "n >= LIMIT",
            ),
            (
                "pub fn under(n: u32) -> bool {\n    n < limits::MAX\n}",
                "n < limits::MAX",
            ),
            (
                "pub fn over_limit(n: u32) -> bool {\n    (n >= LIMIT)\n}",
                "n >= LIMIT",
            ),
        ] {
            assert!(!is_obvious_return_expression(expression), "{expression}");
            let owner = tail_owner(body);
            let sinks = local_flow_sinks(
                &probe(ProbeFamily::ReturnValue, expression, 2),
                Some(&owner),
            );
            assert_eq!(sinks.len(), 1, "{body}: {sinks:?}");
            assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue, "{body}");
            assert_eq!(sinks[0].text, expression, "{body}");
            assert_eq!(sinks[0].line, 2, "{body}");
        }
    }

    /// A tail over a local, or over a parameter the body rebinds, is computed
    /// inside the owner: no reader maps a test's arguments to it, so crediting
    /// the return would credit a boundary nobody established (RIPR-SPEC-0158
    /// example 5, verdict-corpus case `spec-b-0158-dynamic-default`).
    #[test]
    fn name_only_comparison_tail_over_a_local_keeps_the_unknown_sink() {
        for (body, expression) in [
            (
                "pub fn hit(input: &str, delim: char) -> bool {\n    let floor = input.len().min(1);\n    let end = input.rfind(delim).map_or(floor, |idx| idx);\n    let start = delim.len_utf8();\n    end >= start\n}",
                "end >= start",
            ),
            (
                "pub fn over_limit(n: u32) -> bool {\n    let n = n / 2;\n    n >= LIMIT\n}",
                "n >= LIMIT",
            ),
            (
                "pub fn over_limit(n: u32) -> bool {\n    let (n, _) = split(n);\n    n >= LIMIT\n}",
                "n >= LIMIT",
            ),
            (
                "pub fn over_limit(n: u32) -> bool {\n    let LIMIT = n;\n    n >= LIMIT\n}",
                "n >= LIMIT",
            ),
        ] {
            let owner = tail_owner(body);
            let line = body.lines().count() - 1;
            let sinks = local_flow_sinks(
                &probe(ProbeFamily::ReturnValue, expression, line),
                Some(&owner),
            );
            assert_eq!(sinks.len(), 1, "{body}: {sinks:?}");
            assert_eq!(sinks[0].kind, FlowSinkKind::Unknown, "{body}");
        }
        // Two parameters, a field, or no parameter at all: no reader pairs a
        // test's arguments to that boundary.
        for (signature, expression) in [
            ("width: usize, limit: usize", "width <= limit"),
            ("n: u32, limits: &Limits", "n < limits.max"),
            ("&self, n: u32", "n >= self.max"),
            ("_n: u32", "FLOOR >= LIMIT"),
        ] {
            let body = format!("pub fn fits({signature}) -> bool {{\n    {expression}\n}}");
            let owner = tail_owner(&body);
            let sinks = local_flow_sinks(
                &probe(ProbeFamily::ReturnValue, expression, 2),
                Some(&owner),
            );
            assert_eq!(sinks[0].kind, FlowSinkKind::Unknown, "{body}");
        }
        // An equality over names has no boundary to hold a test to.
        for expression in ["a == b", "b != a"] {
            let body = format!("pub fn same(a: &str, b: &str) -> bool {{\n    {expression}\n}}");
            let owner = tail_owner(&body);
            let sinks = local_flow_sinks(
                &probe(ProbeFamily::ReturnValue, expression, 2),
                Some(&owner),
            );
            assert_eq!(sinks[0].kind, FlowSinkKind::Unknown, "{body}");
        }
        // A statement that binds nothing the tail reads changes nothing.
        let owner = tail_owner(
            "pub fn over_limit(n: u32) -> bool {\n    let _guard = enter();\n    n >= LIMIT\n}",
        );
        let sinks = local_flow_sinks(
            &probe(ProbeFamily::ReturnValue, "n >= LIMIT", 3),
            Some(&owner),
        );
        assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue, "{sinks:?}");
    }

    /// #15274: a tail that spells a value keeps the sink it had, with its
    /// literals intact. Reading it through the comparison-tail reader would
    /// blank them (`c ==     || c == `) and break the witness match.
    #[test]
    fn literal_comparison_tail_keeps_its_own_return_sink_text() {
        for (body, expression) in [
            (
                "pub fn is_sep(c: char) -> bool {\n    c == ',' || c == ';'\n}",
                "c == ',' || c == ';'",
            ),
            (
                "pub fn is_flag(flag: &str) -> bool {\n    flag == \"-v\"\n}",
                "flag == \"-v\"",
            ),
            (
                "pub fn over_limit(n: u32) -> bool {\n    n >= 1000\n}",
                "n >= 1000",
            ),
        ] {
            let owner = tail_owner(body);
            let sinks = local_flow_sinks(
                &probe(ProbeFamily::ReturnValue, expression, 2),
                Some(&owner),
            );
            assert_eq!(sinks.len(), 1, "{body}: {sinks:?}");
            assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue, "{body}");
            assert_eq!(sinks[0].text, expression, "{body}");
        }
    }

    /// #15274: only the owner's whole one-comparison tail is read. A unit
    /// owner, a `let`-bound comparison, a connective tail whose other operand
    /// can mask the change, a comparison that is a statement, and a probe
    /// retargeted from other changed text keep the unknown sink.
    #[test]
    fn name_only_comparison_off_the_owner_tail_keeps_the_unknown_sink() {
        for (body, expression, after) in [
            (
                "pub fn check(n: u32) {\n    n >= LIMIT\n}",
                "n >= LIMIT",
                "n >= LIMIT",
            ),
            (
                "pub fn over(n: u32) -> bool {\n    let over = n >= LIMIT;\n    over\n}",
                "n >= LIMIT",
                "let over = n >= LIMIT;",
            ),
            (
                "pub fn over(n: u32, ready: bool) -> bool {\n    n >= LIMIT && ready\n}",
                "n >= LIMIT && ready",
                "n >= LIMIT && ready",
            ),
            (
                "pub fn over(n: u32, ready: bool) -> bool {\n    n >= LIMIT\n        && ready\n}",
                "n >= LIMIT",
                "n >= LIMIT",
            ),
            (
                "pub fn over(n: u32) -> bool {\n    n >= LIMIT;\n    true\n}",
                "n >= LIMIT",
                "n >= LIMIT",
            ),
            (
                "pub fn over(n: u32) -> bool {\n    n >= LIMIT\n}",
                "n >= LIMIT",
                "limit()",
            ),
        ] {
            let owner = tail_owner(body);
            let mut probe = probe(ProbeFamily::ReturnValue, expression, 2);
            probe.after = Some(after.to_string());
            let sinks = local_flow_sinks(&probe, Some(&owner));
            assert_eq!(sinks.len(), 1, "{body}: {sinks:?}");
            assert_eq!(sinks[0].kind, FlowSinkKind::Unknown, "{body}: {sinks:?}");
        }
        // Another function's probe never borrows this owner's tail.
        let owner = tail_owner("pub fn over_limit(n: u32) -> bool {\n    n >= LIMIT\n}");
        let mut foreign = probe(ProbeFamily::ReturnValue, "n >= LIMIT", 2);
        foreign.owner = Some(SymbolId("src/lib.rs::other".to_string()));
        let sinks = local_flow_sinks(&foreign, Some(&owner));
        assert_eq!(sinks[0].kind, FlowSinkKind::Unknown, "{sinks:?}");
    }

    /// #15274: a tail `if` whose arms are paths (unit variants, constants)
    /// decides the returned value like one whose arms are literals.
    #[test]
    fn tail_if_with_path_branches_flows_to_the_returned_value() {
        for (body, sink) in [
            (
                "pub fn level(n: u32) -> Level {\n    if n > 10 { Level::High } else { Level::Low }\n}",
                "Level::High",
            ),
            (
                "pub fn cap(n: u32) -> u32 {\n    if n > 10 { limits::tier::HIGH } else { Self::LOW }\n}",
                "limits::tier::HIGH",
            ),
            (
                "pub fn level(n: u32) -> Level {\n    if n > 10 { Level::High } else if n > 5 { Level::Mid } else { Level::Low }\n}",
                "Level::High",
            ),
        ] {
            let owner = tail_owner(body);
            let sinks = local_flow_sinks(&probe(ProbeFamily::Predicate, "n > 10", 2), Some(&owner));
            assert_eq!(sinks.len(), 1, "{body}: {sinks:?}");
            assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue, "{body}");
            assert_eq!(sinks[0].text, sink, "{body}");
            assert_eq!(sinks[0].line, 2, "{body}");
        }
        for path in ["Level::High", "Self::MAX", "limits::DEFAULT", "value", "_x"] {
            assert!(is_plain_path(path), "{path}");
        }
        for path in [
            "",
            "::core::MAX",
            "Level::",
            "Level::<T>::High",
            "<T as Limit>::MAX",
            "Level::High as u8",
            "a.b",
            "Level :: High",
            "9lives",
        ] {
            assert!(!is_plain_path(path), "{path}");
        }
    }

    /// #15274: arms that return the same path leave the condition without a
    /// returned value to decide, and a path the reader does not read whole
    /// is no plain value.
    #[test]
    fn tail_if_with_unread_or_equal_path_branches_fails_closed() {
        for body in [
            "pub fn level(n: u32) -> Level {\n    if n > 10 { Level::Low } else { Level::Low }\n}",
            "pub fn level(n: u32) -> u8 {\n    if n > 10 { <A as Limit>::MAX } else { <B as Limit>::MAX }\n}",
            "pub fn level(n: u32) -> u8 {\n    if n > 10 { Tier::<A>::MAX } else { Tier::<B>::MAX }\n}",
            "pub fn level(n: u32) {\n    if n > 10 { Level::High } else { Level::Low }\n}",
            // Two spellings of one variant.
            "pub fn level(n: u32) -> Level {\n    if n > 10 { Level::High } else { crate::Level::High }\n}",
            "pub fn level(n: u32) -> Level {\n    if n > 10 { Self::High } else { Level::High }\n}",
        ] {
            let owner = tail_owner(body);
            let sinks = local_flow_sinks(&probe(ProbeFamily::Predicate, "n > 10", 2), Some(&owner));
            assert!(
                !sinks
                    .iter()
                    .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
                "`{body}` must not produce a return-value sink: {sinks:?}"
            );
        }
    }

    #[test]
    fn tail_if_that_is_an_operand_of_a_wider_tail_fails_closed() {
        for body in [
            "pub fn level(n: u32, force: bool) -> bool {\n    force ||\n    if n > 10 { Mode::HIGH } else { Mode::LOW }\n}",
            "pub fn level(n: u32, force: bool) -> bool {\n    force ||\n    // the boundary\n    if n > 10 { true } else { false }\n}",
            "pub fn level(n: u32, base: u32) -> u32 {\n    base +\n    if n > 10 { 1 } else { 0 }\n}",
        ] {
            let owner = tail_owner(body);
            let line = body.lines().count() - 1;
            let sinks =
                local_flow_sinks(&probe(ProbeFamily::Predicate, "n > 10", line), Some(&owner));
            assert!(
                !sinks
                    .iter()
                    .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
                "`{body}` must not produce a return-value sink: {sinks:?}"
            );
        }
        // The same `if` after a finished statement is the tail itself.
        let owner = tail_owner(
            "pub fn level(n: u32) -> Level {\n    let _ = n;\n    if n > 10 { Level::High } else { Level::Low }\n}",
        );
        let sinks = local_flow_sinks(&probe(ProbeFamily::Predicate, "n > 10", 3), Some(&owner));
        assert!(
            sinks
                .iter()
                .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
            "{sinks:?}"
        );
    }

    #[test]
    fn predicate_flow_uses_nearest_return_after_changed_line() {
        let owner = function(
            "pub fn score(amount: i32) -> i32 {\n    if amount > 10 {\n        amount - 1\n    }\n}",
        );
        let probe = probe(ProbeFamily::Predicate, "amount > 10", 2);

        let sinks = local_flow_sinks(&probe, Some(&owner));

        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue);
        assert_eq!(sinks[0].text, "amount - 1");
        assert_eq!(sinks[0].line, 3);
    }

    #[test]
    fn same_line_owner_tail_comparison_reaches_return_sink() {
        for (body, expression, line) in [
            (
                "pub fn gate(input: u32) -> bool { 10 <= input }",
                "10 <= input",
                1,
            ),
            (
                "pub fn gate(input: u32) -> bool { (10 <= input) }",
                "10 <= input",
                1,
            ),
            (
                "pub fn gate(input: u32) -> bool { input >= 10 }",
                "input >= 10",
                1,
            ),
            (
                "pub fn gate(input: u32) -> bool { input >= 10 // threshold\n}",
                "input >= 10 // threshold",
                1,
            ),
            (
                "pub fn gate(input: u32) -> bool {\n  input >= 10\n}",
                "input >= 10",
                2,
            ),
        ] {
            let owner = tail_owner(body);
            let probe = probe(ProbeFamily::Predicate, expression, line);
            let sinks = local_flow_sinks(&probe, Some(&owner));
            assert_eq!(sinks.len(), 1, "{body}: {sinks:?}");
            assert_eq!(
                sinks[0].kind,
                FlowSinkKind::ReturnValue,
                "{body}: {sinks:?}"
            );
            assert_eq!(sinks[0].line, line);
            assert_eq!(sinks[0].owner.as_ref(), Some(&owner.id));
        }
    }

    #[test]
    fn same_line_owner_tail_refuses_non_tail_ambiguous_and_foreign_predicates() {
        for (body, expression) in [
            (
                "pub fn gate(input: u32) -> bool { let b = input >= 10; b }",
                "input >= 10",
            ),
            (
                "pub fn gate(input: u32) -> bool { input >= 10; true }",
                "input >= 10",
            ),
            (
                "pub fn gate(input: u32) -> bool { (input >= 10) && true }",
                "input >= 10",
            ),
            (
                "pub fn gate(input: u32) -> bool { { input >= 10 } }",
                "input >= 10",
            ),
            (
                "pub fn gate(input: u32) -> impl Fn() -> bool { || input >= 10 }",
                "input >= 10",
            ),
            (
                "pub fn gate(input: u32) -> bool { let _ = input >= 10; input >= 10 }",
                "input >= 10",
            ),
            ("pub fn gate(input: u32) { input >= 10; }", "input >= 10"),
            (
                "pub fn gate(input: u32, callback: fn() -> bool) { input >= 10; }",
                "input >= 10",
            ),
            (
                "pub fn gate(input: u32) -> bool { input >= 10 }\npub fn sibling(input: u32) -> bool { input >= 10 }",
                "input >= 10",
            ),
        ] {
            let owner = tail_owner(body);
            let probe = probe(ProbeFamily::Predicate, expression, 1);
            assert_eq!(
                predicate_as_owner_tail(&probe, Some(&owner)),
                None,
                "{body}"
            );
        }
        let owner = tail_owner("pub fn gate(input: u32) -> bool { input >= 10 }");
        let mut probe = probe(ProbeFamily::Predicate, "input >= 10", 1);
        probe.after = Some("input > 10".to_string());
        assert_eq!(predicate_as_owner_tail(&probe, Some(&owner)), None);
        probe.after = Some("input >= 10".to_string());
        probe.owner = Some(SymbolId("src/lib.rs::sibling".to_string()));
        assert_eq!(predicate_as_owner_tail(&probe, Some(&owner)), None);
        probe.owner = Some(owner.id.clone());
        probe.location.file = std::path::PathBuf::from("src/other.rs");
        assert_eq!(predicate_as_owner_tail(&probe, Some(&owner)), None);
    }

    /// #15027: a returned `||` tail reaches the return sink only when it is
    /// an appended equality arm on the same parameter; other connective tails
    /// keep no sink because an operand may be masked.
    #[test]
    fn appended_equality_arm_tail_reaches_return_sink_and_other_or_tails_do_not() {
        for (body, before, after) in [
            (
                "pub fn gate(n: u32) -> bool { n == 1 || n == 2 }",
                "n == 1",
                "n == 1 || n == 2",
            ),
            (
                "pub fn gate(c: char) -> bool { c == ',' || c == ';' }",
                "c == ','",
                "c == ',' || c == ';'",
            ),
            (
                "pub fn gate(flag: &str) -> bool { flag == \"-v\" || flag == \"--verbose\" }",
                "flag == \"-v\"",
                "flag == \"-v\" || flag == \"--verbose\"",
            ),
        ] {
            let owner = tail_owner(body);
            let mut probe = probe(ProbeFamily::Predicate, after, 1);
            probe.before = Some(before.to_string());
            let sinks = local_flow_sinks(&probe, Some(&owner));
            assert!(
                sinks
                    .iter()
                    .any(|sink| sink.kind == FlowSinkKind::ReturnValue && sink.line == 1),
                "{body}: {sinks:?}"
            );
        }
        for (body, before, after) in [
            (
                "pub fn gate(x: u32, y: bool) -> bool { x >= 1 || y }",
                "x >= 1",
                "x >= 1 || y",
            ),
            (
                "pub fn gate(n: u32, m: u32) -> bool { n == 1 || m == 2 }",
                "n == 1",
                "n == 1 || m == 2",
            ),
            (
                "pub fn gate(flag: Flag) -> bool { flag == \"-v\" || flag == \"--verbose\" }",
                "flag == \"-v\"",
                "flag == \"-v\" || flag == \"--verbose\"",
            ),
            (
                "pub fn gate(n: f64) -> bool { n == 1 || n == 2 }",
                "n == 1",
                "n == 1 || n == 2",
            ),
            (
                "pub fn gate(n: u32) -> bool { n == 1 || n == 2 || n == 3 }",
                "n == 1",
                "n == 1 || n == 2 || n == 3",
            ),
        ] {
            let owner = tail_owner(body);
            let mut probe = probe(ProbeFamily::Predicate, after, 1);
            probe.before = Some(before.to_string());
            assert_eq!(
                predicate_as_owner_tail(&probe, Some(&owner)),
                None,
                "{body}"
            );
        }
        // Without a recorded pre-edit text the chain is not an appended arm.
        let owner = tail_owner("pub fn gate(n: u32) -> bool { n == 1 || n == 2 }");
        let probe = probe(ProbeFamily::Predicate, "n == 1 || n == 2", 1);
        assert_eq!(predicate_as_owner_tail(&probe, Some(&owner)), None);
    }

    #[test]
    fn predicate_that_is_the_owner_tail_flows_to_the_returned_value() {
        let owner = tail_owner("pub fn ships_free(items: u32) -> bool {\n    items >= 10\n}");
        let probe = probe(ProbeFamily::Predicate, "items >= 10", 2);

        let sinks = local_flow_sinks(&probe, Some(&owner));

        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue);
        assert_eq!(sinks[0].text, "items >= 10");
        assert_eq!(sinks[0].line, 2);
    }

    #[test]
    fn tail_if_with_inline_literal_branches_flows_to_the_returned_value() {
        let owner = tail_owner(
            "pub fn discount(quantity: u32) -> u32 {\n    if quantity >= 7 { 20 } else { 0 }\n}",
        );
        let probe = probe(ProbeFamily::Predicate, "quantity >= 7", 2);

        let sinks = local_flow_sinks(&probe, Some(&owner));

        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue);
        assert_eq!(sinks[0].text, "20");
        assert_eq!(sinks[0].line, 2);
    }

    #[test]
    fn tail_if_with_inline_parameter_branches_flows_to_the_returned_value() {
        let owner = tail_owner(
            "pub fn capped(value: i32, cap: i32) -> i32 {\n    if value > cap { cap } else { value }\n}",
        );
        let probe = probe(ProbeFamily::Predicate, "value > cap", 2);

        let sinks = local_flow_sinks(&probe, Some(&owner));

        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue);
        assert_eq!(sinks[0].line, 2);
    }

    #[test]
    fn tail_if_with_string_branches_flows_to_the_returned_value() {
        let owner = tail_owner(
            "pub fn label(x: i32) -> &'static str {\n    if x > 1 { \"high\" } else { \"low\" }\n}",
        );
        let probe = probe(ProbeFamily::Predicate, "x > 1", 2);

        let sinks = local_flow_sinks(&probe, Some(&owner));

        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue);
        assert_eq!(sinks[0].text, "\"high\"");
    }

    /// #10880: arms that assign the same value cannot decide what the tail
    /// returns, whether or not the tail applies an operator to the binding.
    #[test]
    fn statement_if_with_identical_arms_has_no_return_sink() {
        let layouts = [
            "pub fn f(x: i32) -> i32 {\n    let r;\n    if x >= 5 { r = 1; } else { r = 1; }\n    r + 0\n}",
            "pub fn f(x: i32) -> i32 {\n    let r;\n    if x >= 5 {\n        r = 1;\n    } else {\n        r = 1;\n    }\n    r + 0\n}",
        ];
        for body in layouts {
            let mut owner = function(body);
            owner.returns = vec![ReturnFact {
                line: body.lines().count() - 1,
                text: "r + 0".to_string(),
            }];
            let probe = probe(ProbeFamily::Predicate, "x >= 5", 3);
            let sinks = local_flow_sinks(&probe, Some(&owner));
            assert!(
                sinks
                    .iter()
                    .all(|sink| sink.kind != FlowSinkKind::ReturnValue),
                "{body}: {sinks:?}"
            );
        }
    }

    /// An `else if` with no final `else` is not a two-arm pair: when neither
    /// condition holds the binding keeps its earlier value.
    #[test]
    fn statement_if_ladder_without_a_final_else_keeps_its_return_sink() {
        let body = "pub fn f(x: i32, y: bool) -> i32 {\n    let mut r = 0;\n    if x >= 5 {\n        r = 1;\n    } else if y {\n        r = 1;\n    }\n    r + 0\n}";
        let mut owner = function(body);
        owner.returns = vec![ReturnFact {
            line: body.lines().count() - 1,
            text: "r + 0".to_string(),
        }];
        let probe = probe(ProbeFamily::Predicate, "x >= 5", 3);
        let sinks = local_flow_sinks(&probe, Some(&owner));
        assert!(
            sinks
                .iter()
                .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
            "{sinks:?}"
        );
    }

    #[test]
    fn statement_if_with_distinct_arms_keeps_its_return_sink() {
        let layouts = [
            "pub fn f(x: i32) -> i32 {\n    let r;\n    if x >= 5 { r = 1; } else { r = 2; }\n    r + 0\n}",
            "pub fn f(x: i32) -> i32 {\n    let r;\n    if x >= 5 {\n        r = 1;\n    } else {\n        r = 2;\n    }\n    r + 0\n}",
            // A ladder whose last arm repeats the first is observable for some
            // inputs (x = 3 takes the middle arm), so the first keeps its sink.
            "pub fn f(x: i32) -> i32 {\n    let r;\n    if x >= 5 {\n        r = 1;\n    } else if x > 2 {\n        r = 3;\n    } else {\n        r = 1;\n    }\n    r + 0\n}",
        ];
        for body in layouts {
            let mut owner = function(body);
            owner.returns = vec![ReturnFact {
                line: body.lines().count() - 1,
                text: "r + 0".to_string(),
            }];
            let probe = probe(ProbeFamily::Predicate, "x >= 5", 3);
            let sinks = local_flow_sinks(&probe, Some(&owner));
            assert!(
                sinks
                    .iter()
                    .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
                "{body}: {sinks:?}"
            );
        }
    }

    #[test]
    fn tail_if_with_a_diverging_branch_uses_the_returning_branch_as_sink() {
        let owner =
            tail_owner("pub fn price(x: i32) -> i32 {\n    if x > 1 { panic!() } else { 0 }\n}");
        let probe = probe(ProbeFamily::Predicate, "x > 1", 2);

        let sinks = local_flow_sinks(&probe, Some(&owner));

        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue);
        assert_eq!(sinks[0].text, "0");
    }

    /// #10711: the same tail `if` written on the signature line has the same
    /// sink as the rustfmt layout, on the owner's own line.
    #[test]
    fn tail_if_on_the_signature_line_flows_like_the_rustfmt_layout() {
        let compact =
            tail_owner("pub fn grade(score: u32) -> u32 { if score > 50 { 1 } else { 0 } }");
        let formatted =
            tail_owner("pub fn grade(score: u32) -> u32 {\n    if score > 50 { 1 } else { 0 }\n}");

        let compact_sinks = local_flow_sinks(
            &probe(ProbeFamily::Predicate, "score > 50", 1),
            Some(&compact),
        );
        let formatted_sinks = local_flow_sinks(
            &probe(ProbeFamily::Predicate, "score > 50", 2),
            Some(&formatted),
        );

        assert_eq!(compact_sinks.len(), 1);
        assert_eq!(compact_sinks[0].kind, FlowSinkKind::ReturnValue);
        assert_eq!(compact_sinks[0].text, "1");
        assert_eq!(compact_sinks[0].line, 1);
        assert_eq!(compact_sinks[0].kind, formatted_sinks[0].kind);
        assert_eq!(compact_sinks[0].text, formatted_sinks[0].text);
    }

    /// A brace inside the signature (a const-generic array length) is not the
    /// body's opening brace.
    #[test]
    fn tail_if_on_the_signature_line_finds_the_body_brace_past_signature_braces() {
        let owner = tail_owner(
            "pub fn pick<const N: usize>(score: u32) -> [u32; { N + 1 }] { if score > 50 { first } else { second } }",
        );

        let sinks = local_flow_sinks(
            &probe(ProbeFamily::Predicate, "score > 50", 1),
            Some(&owner),
        );

        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].text, "first");
    }

    /// The inline body range is computed on the masked line and applied to the
    /// raw line. Masking keeps every byte offset (comments and string bytes
    /// become spaces, one per byte), so non-ASCII text and a trailing comment
    /// do not shift the extracted branch text.
    #[test]
    fn tail_if_on_the_signature_line_keeps_branch_text_with_non_ascii_and_comments() {
        let owner = tail_owner(
            "pub fn label(x: i32) -> &'static str { if x > 1 { \"h\u{e9}llo \u{2713}\" } else { \"low\" } } // \u{fc}n\u{ef} } {",
        );

        let sinks = local_flow_sinks(&probe(ProbeFamily::Predicate, "x > 1", 1), Some(&owner));

        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].text, "\"h\u{e9}llo \u{2713}\"");
        let masked = crate::analysis::language::mask_rust_comments_and_strings(&owner.body);
        assert_eq!(masked.len(), owner.body.len());
    }

    #[test]
    fn tail_if_on_the_signature_line_fails_closed_for_a_unit_owner() {
        let owner = tail_owner("pub fn bump(score: u32) -> () { if score > 50 { 1 } else { 0 } }");

        let sinks = local_flow_sinks(
            &probe(ProbeFamily::Predicate, "score > 50", 1),
            Some(&owner),
        );

        assert!(
            sinks
                .iter()
                .all(|sink| sink.kind != FlowSinkKind::ReturnValue)
        );
    }

    #[test]
    fn one_line_else_if_ladder_flows_the_first_arm_to_the_returned_value() {
        let owner = tail_owner(
            "pub fn tier(units: u32) -> &'static str {\n    if 100 <= units { \"bulk\" } else if units >= 10 { \"pack\" } else { \"single\" }\n}",
        );
        let probe = probe(ProbeFamily::Predicate, "100 <= units", 2);

        let sinks = local_flow_sinks(&probe, Some(&owner));

        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue);
        assert_eq!(sinks[0].text, "\"bulk\"");
        assert_eq!(sinks[0].line, 2);
    }

    #[test]
    fn one_line_else_if_ladder_with_several_continuations_keeps_the_first_arm() {
        let owner = tail_owner(
            "pub fn tier(units: u32) -> &'static str {\n    if units >= 100 { \"bulk\" } else if units >= 10 { \"pack\" } else if units > 1 { \"few\" } else { \"single\" }\n}",
        );
        let first = probe(ProbeFamily::Predicate, "units >= 100", 2);
        let rival = probe(ProbeFamily::Predicate, "units >= 10", 2);

        let sinks = local_flow_sinks(&first, Some(&owner));

        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue);
        assert_eq!(sinks[0].text, "\"bulk\"");
        // A later arm's condition is not the first condition, so it has no sink.
        assert!(local_flow_sinks(&rival, Some(&owner)).is_empty());
    }

    #[test]
    fn arms_that_return_the_same_value_leave_the_condition_without_a_sink() {
        for body in [
            // Two arms, same value.
            "pub fn f(x: i32) -> i32 {\n    if x > 1 { 1 } else { 1 }\n}",
            // The first two arms of a ladder agree.
            "pub fn f(x: i32) -> i32 {\n    if x > 1 { 1 } else if x > 0 { 1 } else { 3 }\n}",
            // The last arm repeats the first.
            "pub fn f(x: i32) -> i32 {\n    if x > 1 { 1 } else if x > 0 { 2 } else { 1 }\n}",
        ] {
            let owner = tail_owner(body);
            let probe = probe(ProbeFamily::Predicate, "x > 1", 2);

            let sinks = local_flow_sinks(&probe, Some(&owner));

            assert!(
                !sinks
                    .iter()
                    .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
                "`{body}` must not produce a return-value sink: {sinks:?}"
            );
        }
    }

    #[test]
    fn returned_call_branch_if_keeps_return_value_sink() {
        let body = "pub fn pick(flag: bool) -> i32 {\n    if flag { one() } else { two() }\n}";
        let owner = tail_owner(body);
        let probe = probe(ProbeFamily::Predicate, "flag", 2);
        let sinks = local_flow_sinks(&probe, Some(&owner));
        assert!(
            sinks
                .iter()
                .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
            "returned call branches must keep a return-value sink: {sinks:?}"
        );
    }

    #[test]
    fn local_push_before_return_keeps_return_value_sink() {
        let body = "pub fn count(flag: bool) -> usize {\n    let mut items = vec![];\n    if flag { items.push(1); }\n    items.len()\n}";
        let owner = tail_owner(body);
        let probe = probe(ProbeFamily::Predicate, "flag", 3);
        let sinks = local_flow_sinks(&probe, Some(&owner));
        assert!(
            sinks
                .iter()
                .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
            "mutating branch calls must not suppress the return sink: {sinks:?}"
        );
    }

    #[test]
    fn arm_with_value_tail_or_local_mutation_is_not_side_effect_only() {
        assert!(arm_is_side_effect_only("log(1);"));
        assert!(arm_is_side_effect_only("log(1); audit(2);"));
        // The tail expression after the last `;` is the arm's value.
        assert!(!arm_is_side_effect_only("log(1); compute()"));
        assert!(!arm_is_side_effect_only("compute()"));
        // Local-state mutators change a value the function may later return.
        for mutator in [
            "items.clear();",
            "s.push_str(\"x\");",
            "v.pop();",
            "v.truncate(1);",
            "v.append(&mut w);",
            "v.retain(|x| *x > 0);",
            "v.sort();",
            "v.push_back(1);",
        ] {
            assert!(!arm_is_side_effect_only(mutator), "{mutator}");
        }
    }

    #[test]
    fn early_exit_macros_keep_the_return_sink() {
        for stmt in [
            "bail!(\"invalid\");",
            "anyhow::bail!(\"invalid\");",
            "ensure!(ok, \"bad\");",
            "return_err!(e);",
            "panic!(\"x\");",
            "unreachable!();",
            "todo!();",
            "unimplemented!();",
        ] {
            assert!(!arm_is_side_effect_only(stmt), "{stmt}");
        }
        assert!(arm_is_side_effect_only("log_it(1);"));
        let body = "pub fn run(bad: bool) -> Result<i32, E> {\n    if bad {\n        bail!(\"invalid\");\n    }\n    Ok(42)\n}";
        let owner = tail_owner(body);
        assert!(!predicate_branch_side_effect_only(Some(&owner), 2));
    }

    #[test]
    fn mutable_borrow_or_binding_keeps_the_return_sink() {
        assert!(!arm_is_side_effect_only("bump(&mut x);"));
        let direct = "pub fn run(flag: bool) -> i32 {\n    let mut x = 0;\n    if flag {\n        bump(&mut x);\n    }\n    x\n}";
        let alias = "pub fn run(flag: bool) -> i32 {\n    let mut x = 0;\n    let r = &mut x;\n    if flag {\n        bump(r);\n    }\n    x\n}";
        for (body, line) in [(direct, 3), (alias, 4)] {
            let owner = tail_owner(body);
            assert!(
                !predicate_branch_side_effect_only(Some(&owner), line),
                "{body}"
            );
        }
        let clean = "pub fn run(flag: bool) -> i32 {\n    if flag {\n        side_only(1);\n    }\n    42\n}";
        let owner = tail_owner(clean);
        assert!(predicate_branch_side_effect_only(Some(&owner), 2));
    }

    #[test]
    fn side_effect_only_branch_does_not_lend_nearest_return_as_sink() {
        let body = "pub fn open(exrescode: bool) -> i32 {\n    if !exrescode {\n        side_only(1);\n    }\n    42\n}";
        let owner = tail_owner(body);
        let probe = probe(ProbeFamily::Predicate, "!exrescode", 2);
        let sinks = local_flow_sinks(&probe, Some(&owner));
        assert!(
            !sinks
                .iter()
                .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
            "side-effect-only branch must not credit a return-value sink: {sinks:?}"
        );
    }

    #[test]
    fn side_effect_only_branch_with_value_assignment_keeps_return_sink() {
        let body = "pub fn pick(flag: bool) -> i32 {\n    let r;\n    if flag { side_only(1); } else { r = 2; }\n    r + 0\n}";
        let owner = tail_owner(body);
        let probe = probe(ProbeFamily::Predicate, "flag", 3);
        let sinks = local_flow_sinks(&probe, Some(&owner));
        assert!(
            sinks
                .iter()
                .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
            "mixed arms must keep a value sink: {sinks:?}"
        );
    }

    #[test]
    fn identical_inline_arms_do_not_lend_the_next_line_as_a_branch_value() {
        for tail in ["r + 0", "r * 2", "r.max(0)"] {
            let body = format!(
                "pub fn f(x: i32) -> i32 {{\n    let r;\n    if x > 5 {{ r = 1; }} else {{ r = 1; }}\n    {tail}\n}}"
            );
            let owner = tail_owner(&body);
            let probe = probe(ProbeFamily::Predicate, "x > 5", 3);

            let sinks = local_flow_sinks(&probe, Some(&owner));

            assert!(
                !sinks
                    .iter()
                    .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
                "`{body}` must not produce a return-value sink: {sinks:?}"
            );
        }
    }

    #[test]
    fn three_identical_inline_arms_lose_the_sink_and_a_differing_last_arm_keeps_it() {
        let identical = "pub fn f(c: bool, d: bool) -> i32 {\n    let r;\n    if c { r = 1; } else if d { r = 1; } else { r = 1; }\n    r + 0\n}";
        let owner = tail_owner(identical);
        let first = probe(ProbeFamily::Predicate, "c", 3);
        assert!(local_flow_sinks(&first, Some(&owner)).is_empty());

        // The last arm differs, so the condition still decides what `r` is.
        let differing = "pub fn f(c: bool, d: bool) -> i32 {\n    let r;\n    if c { r = 1; } else if d { r = 1; } else { r = 2; }\n    r + 0\n}";
        let owner = tail_owner(differing);
        let second = probe(ProbeFamily::Predicate, "c", 3);
        assert_eq!(local_flow_sinks(&second, Some(&owner)).len(), 1);
    }

    #[test]
    fn differing_inline_arms_and_closures_keep_the_adjacent_value() {
        for (body, line) in [
            (
                "pub fn f(x: i32) -> i32 {\n    let r = if x > 5 { 1 } else { 0 };\n    r + 0\n}",
                2,
            ),
            (
                "pub fn f(x: u32) -> u32 {\n    let _unused = || x > 1;\n    7\n}",
                2,
            ),
        ] {
            let owner = tail_owner(body);
            let probe = probe(ProbeFamily::Predicate, "x > 5", line);

            let sinks = local_flow_sinks(&probe, Some(&owner));

            assert_eq!(sinks.len(), 1, "`{body}`: {sinks:?}");
        }
    }

    #[test]
    fn later_arms_that_only_agree_with_each_other_keep_the_first_sink() {
        let owner = tail_owner(
            "pub fn f(x: i32) -> i32 {\n    if x > 1 { 1 } else if x > 0 { 2 } else { 2 }\n}",
        );
        let probe = probe(ProbeFamily::Predicate, "x > 1", 2);

        let sinks = local_flow_sinks(&probe, Some(&owner));

        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].text, "1");
    }

    #[test]
    fn multi_line_chain_arms_that_repeat_the_first_value_leave_no_sink() {
        for body in [
            "pub fn f(x: i32) -> i32 {\n    if x > 1 {\n        1\n    } else {\n        1\n    }\n}",
            "pub fn f(x: i32) -> i32 {\n    if x > 1 {\n        1\n    } else if x > 0 {\n        1\n    } else {\n        3\n    }\n}",
            "pub fn f(x: i32) -> i32 {\n    if x > 1 {\n        1\n    } else if x > 0 {\n        2\n    } else {\n        1\n    }\n}",
        ] {
            let owner = tail_owner(body);
            let probe = probe(ProbeFamily::Predicate, "x > 1", 2);

            let sinks = local_flow_sinks(&probe, Some(&owner));

            assert!(
                !sinks
                    .iter()
                    .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
                "`{body}` must not produce a return-value sink: {sinks:?}"
            );
        }
    }

    #[test]
    fn multi_line_chain_with_distinct_or_later_only_equal_arms_keeps_the_first_sink() {
        for body in [
            "pub fn f(x: i32) -> i32 {\n    if x > 1 {\n        1\n    } else if x > 0 {\n        2\n    } else {\n        3\n    }\n}",
            "pub fn f(x: i32) -> i32 {\n    if x > 1 {\n        1\n    } else if x > 0 {\n        2\n    } else {\n        2\n    }\n}",
            "pub fn f(x: i32) -> i32 {\n    if x > 1 {\n        1\n    } else {\n        2\n    }\n}",
        ] {
            let owner = tail_owner(body);
            let probe = probe(ProbeFamily::Predicate, "x > 1", 2);

            let sinks = local_flow_sinks(&probe, Some(&owner));

            assert_eq!(sinks.len(), 1, "`{body}`: {sinks:?}");
            assert_eq!(sinks[0].text, "1");
        }
    }

    #[test]
    fn one_line_else_if_ladder_fails_closed_off_plain_value_arms() {
        for body in [
            // A statement inside a later arm is not a plain branch value.
            "pub fn f(x: i32) -> i32 {\n    if x > 1 { 3 } else if x > 0 { log(); 2 } else { 1 }\n}",
            // The ladder never closes with a final `else`.
            "pub fn f(x: i32) -> i32 {\n    if x > 1 { 3 } else if x > 0 { 2 }\n}",
            // Text after the closing `else` arm is not part of the tail.
            "pub fn f(x: i32) -> i32 {\n    if x > 1 { 3 } else if x > 0 { 2 } else { 1 } + 1\n}",
            // A diverging first arm leaves the later arms unread.
            "pub fn f(x: i32) -> i32 {\n    if x > 1 { panic!() } else if x > 0 { 2 } else { 1 }\n}",
            // A nested block arm is not a plain branch value.
            "pub fn f(x: i32) -> i32 {\n    if x > 1 { 3 } else if x > 0 { { 2 } } else { 1 }\n}",
        ] {
            let owner = tail_owner(body);
            let probe = probe(ProbeFamily::Predicate, "x > 1", 2);

            let sinks = local_flow_sinks(&probe, Some(&owner));

            assert!(
                !sinks
                    .iter()
                    .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
                "`{body}` must not produce a return-value sink: {sinks:?}"
            );
        }
    }

    #[test]
    fn tail_if_sink_fails_closed_when_the_if_is_not_the_tail_or_branches_are_not_values() {
        for body in [
            // The `if` is a statement, not the tail expression.
            "pub fn f(x: i32) -> i32 {\n    if x > 1 { 20 } else { 0 };\n    do_work();\n    42\n}",
            // A unit owner has no return value to flow to.
            "pub fn check(x: i32) {\n    if x > 1 { foo(); } else { bar(); }\n}",
            // A nested block branch is not a plain branch value.
            "pub fn f(x: i32) -> i32 {\n    if x > 1 { { 20 } } else { 0 }\n}",
            // An arrow inside a parameter type is not an owner return type.
            "pub fn dispatch(x: i32, callback: fn() -> i32) {\n    if x > 1 { notify() } else { log() }\n}",
            // Both branches diverging produces no returned value.
            "pub fn f(x: i32) -> i32 {\n    if x > 1 { panic!() } else { todo!() }\n}",
            // The probe text inside a branch value is not the `if` condition.
            "pub fn f(a: bool) -> bool {\n    if a { x > 1 } else { false }\n}",
        ] {
            let owner = tail_owner(body);
            let probe = probe(ProbeFamily::Predicate, "x > 1", 2);

            let sinks = local_flow_sinks(&probe, Some(&owner));

            assert!(
                !sinks
                    .iter()
                    .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
                "`{body}` must not produce a return-value sink: {sinks:?}"
            );
        }
    }

    #[test]
    fn predicate_tail_with_a_trailing_comment_still_flows_to_the_returned_value() {
        let owner = tail_owner(
            "pub fn ships_free(items: u32) -> bool {\n    items >= 10 // free-shipping line\n}",
        );
        let mut probe = probe(
            ProbeFamily::Predicate,
            "items >= 10 // free-shipping line",
            2,
        );
        probe.after = Some("items >= 10 // free-shipping line".to_string());

        let sinks = local_flow_sinks(&probe, Some(&owner));

        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue);
        assert_eq!(sinks[0].text, "items >= 10");
        assert_eq!(sinks[0].line, 2);
    }

    #[test]
    fn predicate_tail_sink_fails_closed_off_the_bare_returned_comparison() {
        // (owner body, probe expression, probe `after` text): a unit owner,
        // a comparison continued by `&&` on the next line, a let-bound
        // comparison, and a predicate retargeted from a changed `let`
        // initializer (its changed text is the initializer, not the tail).
        for (body, expression, after) in [
            (
                "pub fn check(items: u32) {\n    items >= 10\n}",
                "items >= 10",
                "items >= 10",
            ),
            (
                "pub fn ships_free(items: u32, ready: bool) -> bool {\n    items >= 10\n        && ready\n}",
                "items >= 10",
                "items >= 10",
            ),
            (
                "pub fn ships_free(items: u32) -> bool {\n    let free = items >= 10;\n    free\n}",
                "items >= 10",
                "let free = items >= 10;",
            ),
            (
                "pub fn within(other: &str) -> bool {\n    size == 3\n}",
                "size == 3",
                "other.len()",
            ),
        ] {
            let owner = tail_owner(body);
            let mut probe = probe(ProbeFamily::Predicate, expression, 2);
            probe.after = Some(after.to_string());

            let sinks = local_flow_sinks(&probe, Some(&owner));

            assert!(
                !sinks
                    .iter()
                    .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
                "`{body}` must not treat `{expression}` as the returned value: {sinks:?}"
            );
        }
    }

    #[test]
    fn error_path_flow_uses_exact_error_variant_text() {
        let probe = probe(
            ProbeFamily::ErrorPath,
            "return Err(AuthError::RevokedToken);",
            2,
        );

        let sinks = local_flow_sinks(&probe, None);

        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].kind, FlowSinkKind::ErrorVariant);
        assert_eq!(sinks[0].text, "Result::Err(AuthError::RevokedToken)");
    }

    #[test]
    fn propagation_names_first_visible_sink() {
        let probe = probe(ProbeFamily::Predicate, "amount > 10", 2);
        let sinks = vec![FlowSinkFact {
            kind: FlowSinkKind::ReturnValue,
            text: "amount - 1".to_string(),
            line: 3,
            owner: None,
        }];

        let evidence = propagation_evidence(&probe, &sinks);

        assert_eq!(evidence.state, StageState::Yes);
        assert_eq!(
            evidence.summary,
            "Changed behavior appears to influence returned value: amount - 1"
        );
    }

    #[test]
    fn direct_sink_propagation_requires_complete_owner_bound_witness() {
        for (family, expression, kind) in [
            (
                ProbeFamily::ReturnValue,
                "amount",
                FlowSinkKind::ReturnValue,
            ),
            (
                ProbeFamily::ErrorPath,
                "Result::Err(error)",
                FlowSinkKind::ErrorVariant,
            ),
            (
                ProbeFamily::FieldConstruction,
                "status: amount",
                FlowSinkKind::StructField,
            ),
        ] {
            let probe = probe(family, expression, 2);
            let sinks = vec![FlowSinkFact {
                kind,
                text: expression.to_string(),
                line: 3,
                owner: probe.owner.clone(),
            }];
            let witness = super::super::propagation_witness::current_path_witness(&probe, &sinks);
            let evidence = propagation_evidence_with_witness(&probe, &sinks, witness.as_ref());
            assert_eq!(evidence.state, StageState::Yes);
        }

        let comma_probe = probe(ProbeFamily::FieldConstruction, "status: amount", 2);
        let comma_sinks = vec![FlowSinkFact {
            kind: FlowSinkKind::StructField,
            text: "status: amount,".to_string(),
            line: 3,
            owner: comma_probe.owner.clone(),
        }];
        let comma_witness =
            super::super::propagation_witness::current_path_witness(&comma_probe, &comma_sinks);
        assert!(comma_witness.is_some());
        let comma_evidence =
            propagation_evidence_with_witness(&comma_probe, &comma_sinks, comma_witness.as_ref());
        assert_eq!(comma_evidence.state, StageState::Yes);

        let field_probe = probe(ProbeFamily::FieldConstruction, "status: amount", 2);
        let sinks = vec![FlowSinkFact {
            kind: FlowSinkKind::StructField,
            text: "status: amount".to_string(),
            line: 3,
            owner: field_probe.owner.clone(),
        }];
        let witness = super::super::propagation_witness::current_path_witness(&field_probe, &sinks);

        let mut invalid = witness.clone();
        if let Some(witness) = invalid.as_mut() {
            witness.semantic_digest = "sha256:invalid".to_string();
        }
        assert_eq!(
            propagation_evidence_with_witness(&field_probe, &sinks, invalid.as_ref()).state,
            StageState::Weak
        );

        let mut sibling = sinks.clone();
        sibling[0].owner = Some(SymbolId("src/lib.rs::sibling".to_string()));
        assert_eq!(
            propagation_evidence_with_witness(&field_probe, &sibling, witness.as_ref()).state,
            StageState::Weak
        );

        let probe = probe(ProbeFamily::ReturnValue, "amount", 2);
        let sinks = vec![
            FlowSinkFact {
                kind: FlowSinkKind::ReturnValue,
                text: "sibling".to_string(),
                line: 3,
                owner: probe.owner.clone(),
            },
            FlowSinkFact {
                kind: FlowSinkKind::ReturnValue,
                text: "amount".to_string(),
                line: 4,
                owner: probe.owner.clone(),
            },
        ];
        let witness = super::super::propagation_witness::current_path_witness(&probe, &sinks);
        assert_eq!(
            propagation_evidence_with_witness(&probe, &sinks, witness.as_ref()).state,
            StageState::Yes
        );

        let mut invalid_cases = Vec::new();
        if let Some(witness) = witness {
            let mut invalid_delta = witness.clone();
            invalid_delta.behavior.delta = "effect".to_string();
            invalid_delta.semantic_digest = invalid_delta.compute_semantic_digest();
            invalid_cases.push(invalid_delta);

            let mut invalid_schema = witness.clone();
            invalid_schema.schema_version = 99;
            invalid_schema.semantic_digest = invalid_schema.compute_semantic_digest();
            invalid_cases.push(invalid_schema);

            let mut invalid_family = witness.clone();
            invalid_family.behavior.family = "error_path".to_string();
            invalid_family.semantic_digest = invalid_family.compute_semantic_digest();
            invalid_cases.push(invalid_family);

            let mut invalid_completeness = witness;
            invalid_completeness.completeness = PathCompleteness::Partial;
            invalid_completeness.semantic_digest = invalid_completeness.compute_semantic_digest();
            invalid_cases.push(invalid_completeness);
        }
        for invalid in invalid_cases {
            let evidence = propagation_evidence_with_witness(&probe, &sinks, Some(&invalid));
            assert_eq!(evidence.state, StageState::Weak);
            assert!(
                evidence
                    .summary
                    .starts_with("No complete owner-bound propagation witness")
            );
        }
    }

    #[test]
    fn candidate_only_and_orthogonal_direct_sinks_do_not_propagate_yes() {
        let probe = probe(ProbeFamily::ReturnValue, "amount", 2);
        let sinks = vec![FlowSinkFact {
            kind: FlowSinkKind::ReturnValue,
            text: "Ok(amount)".to_string(),
            line: 3,
            owner: probe.owner.clone(),
        }];
        let witness = super::super::propagation_witness::current_path_witness(&probe, &sinks);
        let evidence = propagation_evidence_with_witness(&probe, &sinks, witness.as_ref());
        assert_eq!(evidence.state, StageState::Weak);
        assert!(
            evidence
                .summary
                .starts_with("Propagation witness is incomplete for")
        );

        let opaque = vec![FlowSinkFact {
            kind: FlowSinkKind::ReturnValue,
            text: "Box<dyn Handler>::amount".to_string(),
            line: 3,
            owner: probe.owner.clone(),
        }];
        assert_eq!(
            propagation_evidence_with_witness(&probe, &opaque, None).state,
            StageState::Weak
        );
    }

    #[test]
    fn propagation_is_unknown_for_static_unknown_probe() {
        let probe = probe(ProbeFamily::StaticUnknown, "let value = total;", 2);

        let evidence = propagation_evidence(&probe, &[]);

        assert_eq!(evidence.state, StageState::Unknown);
        assert_eq!(
            evidence.summary,
            "No propagation model is available for this changed syntax"
        );
    }

    #[test]
    fn propagation_is_unknown_when_only_unknown_flow_sink_exists() {
        let probe = probe(ProbeFamily::ReturnValue, "opaque_value", 2);
        let sinks = vec![FlowSinkFact {
            kind: FlowSinkKind::Unknown,
            text: "unknown sink".to_string(),
            line: 2,
            owner: None,
        }];

        let evidence = propagation_evidence(&probe, &sinks);

        assert_eq!(evidence.state, StageState::Unknown);
        assert_eq!(
            evidence.summary,
            "Propagation is not statically obvious from syntax-first analysis"
        );
    }

    #[test]
    fn static_unknown_flow_returns_unknown_sink() {
        let probe = probe(ProbeFamily::StaticUnknown, "let value = total;", 2);

        let sinks = local_flow_sinks(&probe, None);

        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].kind, FlowSinkKind::Unknown);
        assert_eq!(sinks[0].text, "unknown sink");
    }

    #[test]
    fn side_effect_flow_distinguishes_error_return_and_call_effect() {
        let error_probe = probe(
            ProbeFamily::SideEffect,
            "return Err(AuthError::ExpiredToken);",
            2,
        );
        let call_probe = probe(ProbeFamily::SideEffect, "adapter.flush();", 2);

        let error_sinks = local_flow_sinks(&error_probe, None);
        let call_sinks = local_flow_sinks(&call_probe, None);

        assert_eq!(error_sinks[0].kind, FlowSinkKind::ErrorVariant);
        assert_eq!(error_sinks[0].text, "Result::Err(AuthError::ExpiredToken)");
        assert_eq!(call_sinks[0].kind, FlowSinkKind::CallEffect);
        assert_eq!(call_sinks[0].text, "adapter.flush()");
    }

    #[test]
    fn side_effect_flow_names_event_state_persistence_log_and_config_sinks() {
        let cases = [
            ("events.publish(score);", FlowSinkKind::EventCall),
            ("cache.insert(key, value);", FlowSinkKind::StateWrite),
            ("repository.save(invoice);", FlowSinkKind::Persistence),
            ("log::info!(\"saved\");", FlowSinkKind::LogMessage),
            (
                "config.set_option(\"mode\", mode);",
                FlowSinkKind::ConfigChange,
            ),
        ];

        for (expression, expected_kind) in cases {
            let probe = probe(ProbeFamily::SideEffect, expression, 2);
            let sinks = local_flow_sinks(&probe, None);

            assert_eq!(sinks.len(), 1, "{expression}");
            assert_eq!(sinks[0].kind, expected_kind, "{expression}");
            assert_eq!(
                sinks[0].text,
                expression.trim_end_matches(';'),
                "{expression}"
            );
        }
    }

    #[test]
    fn flow_effect_kind_parses_each_effect_and_preserves_precedence() {
        let cases = [
            ("events.publish(score);", Some(FlowEffectKind::Event)),
            (
                "cache.insert(key, value);",
                Some(FlowEffectKind::StateWrite),
            ),
            (
                "repository.save(invoice);",
                Some(FlowEffectKind::Persistence),
            ),
            ("log::info!(\"saved\");", Some(FlowEffectKind::Log)),
            (
                "config.set_option(\"mode\", mode);",
                Some(FlowEffectKind::Config),
            ),
            ("calculate(score);", None),
        ];

        for (expression, expected_kind) in cases {
            assert_eq!(
                FlowEffectKind::from_text(&expression.to_ascii_lowercase()),
                expected_kind,
                "{expression}"
            );
        }

        assert_eq!(
            FlowEffectKind::from_text("log::info!(config.set_option(\"mode\", mode));"),
            Some(FlowEffectKind::Log),
            "log classification must retain the former precedence"
        );
    }

    #[test]
    fn call_deletion_flow_distinguishes_return_value() {
        let probe = probe(ProbeFamily::CallDeletion, "return Ok(total);", 2);

        let sinks = local_flow_sinks(&probe, None);

        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue);
        assert_eq!(sinks[0].text, "Ok(total)");
    }

    #[test]
    fn field_construction_flow_reports_struct_field() {
        let probe = probe(ProbeFamily::FieldConstruction, "status: Status::Ready", 2);

        let sinks = local_flow_sinks(&probe, None);

        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].kind, FlowSinkKind::StructField);
        assert_eq!(sinks[0].text, "status: Status::Ready");
    }

    #[test]
    fn match_arm_flow_distinguishes_error_variant_and_match_result() {
        let error_probe = probe(
            ProbeFamily::MatchArm,
            "State::Bad => Err(AuthError::Bad),",
            2,
        );
        let value_probe = probe(ProbeFamily::MatchArm, "State::Good => total + 1,", 2);

        let error_sinks = local_flow_sinks(&error_probe, None);
        let value_sinks = local_flow_sinks(&value_probe, None);

        assert_eq!(error_sinks[0].kind, FlowSinkKind::ErrorVariant);
        assert_eq!(error_sinks[0].text, "Result::Err(AuthError::Bad)");
        assert_eq!(value_sinks[0].kind, FlowSinkKind::MatchArm);
        assert_eq!(value_sinks[0].text, "total + 1");
    }

    /// #14420: a head-only arm probe (`Size::Medium =>`, the parser's arm
    /// shape) names the arm's same-line result as its sink, so the value a
    /// test must pin reaches the gap row. Near misses keep the head.
    #[test]
    fn head_only_arm_sink_reads_the_same_line_result() {
        let owner = function(
            "pub fn price(size: Size) -> u32 {\n    match size {\n        Size::Small => 300,\n        Size::Medium => 450, // new tier\n        Size::Large => { 500 }\n        Size::Huge =>\n            900,\n        Size::Odd => compute(\"=>\", 1),\n        Size::Bad => Err(PriceError::Bad),\n    }\n}\n",
        );
        let sink_text = |expression: &str, line: usize| {
            let sinks = local_flow_sinks(
                &probe(ProbeFamily::MatchArm, expression, line),
                Some(&owner),
            );
            assert_eq!(sinks[0].kind, FlowSinkKind::MatchArm, "{expression}");
            sinks[0].text.clone()
        };
        assert_eq!(sink_text("Size::Small =>", 3), "300");
        // A trailing line comment is not part of the result.
        assert_eq!(sink_text("Size::Medium =>", 4), "450");
        // A block body, a body on the next line and a head that is not this
        // line's head keep the head too; a `=>` inside a string is not an arm.
        assert_eq!(sink_text("Size::Large =>", 5), "Size::Large =>");
        assert_eq!(sink_text("Size::Huge =>", 6), "Size::Huge =>");
        assert_eq!(sink_text("Size::Odd =>", 8), "compute(\"=>\", 1)");
        assert_eq!(sink_text("Size::Other =>", 3), "Size::Other =>");
        // The kind still follows the probe text: a head-only `Err` arm stays a
        // match-arm sink naming its head, as before.
        assert_eq!(sink_text("Size::Bad =>", 9), "Size::Bad =>");
        // A probe that already carries its body is unchanged.
        assert_eq!(sink_text("Size::Small => 301,", 3), "301");
        // Two arms on one line are not one arm's result.
        let mut packed = function(
            "pub fn price(size: Size) -> u32 {\n    match size { Size::Small => 1, Size::Large => 2 }\n}\n",
        );
        assert_eq!(
            local_flow_sinks(
                &probe(ProbeFamily::MatchArm, "Size::Small =>", 2),
                Some(&packed)
            )[0]
            .text,
            "Size::Small =>"
        );
        // An owner that starts deep in its file reads the probe's own line;
        // a `//` inside a string is kept, and multibyte text slices cleanly.
        packed = function(
            "pub fn label(size: Size) -> &'static str {\n    match size {\n        Size::Small => \"http://s/é\", // ü\n        Size::Large => \"ü\",\n    }\n}\n",
        );
        packed.start_line = 40;
        assert_eq!(
            local_flow_sinks(
                &probe(ProbeFamily::MatchArm, "Size::Small =>", 42),
                Some(&packed)
            )[0]
            .text,
            "\"http://s/é\""
        );
        assert_eq!(
            local_flow_sinks(
                &probe(ProbeFamily::MatchArm, "Size::Large =>", 43),
                Some(&packed)
            )[0]
            .text,
            "\"ü\""
        );
        assert_eq!(
            local_flow_sinks(
                &probe(ProbeFamily::MatchArm, "Size::Large =>", 3),
                Some(&packed)
            )[0]
            .text,
            "Size::Large =>"
        );
        // A result continued on the next line keeps the head: its first line
        // alone (`base`, `a ||`, `"x"`) would name a wrong value. A last arm
        // without a comma reads when the match closes on the next line, and
        // a comment after a raw string holding a quote is cut.
        packed = function(
            "pub fn price(size: Size, base: u32) -> u32 {\n    match size {\n        Size::Small => base\n            + 1,\n        Size::Medium => a ||\n            b,\n        Size::Large => \"x\"\n            .len(),\n        Size::Raw => r#\"a\"b\"#.len(), // c\n        Size::Huge => 900\n        // last arm\n    }\n}\n",
        );
        let read = |head: &str, line: usize| {
            local_flow_sinks(&probe(ProbeFamily::MatchArm, head, line), Some(&packed))[0]
                .text
                .clone()
        };
        assert_eq!(read("Size::Small =>", 3), "Size::Small =>");
        assert_eq!(read("Size::Medium =>", 5), "Size::Medium =>");
        assert_eq!(read("Size::Large =>", 7), "Size::Large =>");
        assert_eq!(read("Size::Raw =>", 9), "r#\"a\"b\"#.len()");
        assert_eq!(read("Size::Huge =>", 10), "900");
        // A `=>` inside a string or comment pattern is not the arm arrow: the
        // probe is head-only and the line's real result is read.
        let literal = function(
            "pub fn label(s: &str) -> u32 {\n    match s {\n        \"a=>b\" => 450,\n        _ => 0,\n    }\n}\n",
        );
        let read_literal = |head: &str| {
            local_flow_sinks(&probe(ProbeFamily::MatchArm, head, 3), Some(&literal))[0]
                .text
                .clone()
        };
        assert_eq!(read_literal("\"a=>b\" =>"), "450");
        assert_eq!(read_literal("\"a=>b\" => 451,"), "451");
        // A turbofish `Err::<..>(..)` result is an error construction too, so
        // the head is kept as for `Err(..)`.
        let turbofish = function(
            "pub fn state(s: State) -> Result<u32, E> {\n    match s {\n        State::Bad => Err::<u32, E>(E::Bad),\n        _ => Ok(0),\n    }\n}\n",
        );
        assert_eq!(
            local_flow_sinks(
                &probe(ProbeFamily::MatchArm, "State::Bad =>", 3),
                Some(&turbofish)
            )[0]
            .text,
            "State::Bad =>"
        );
        // Without an owner there is no source to read.
        let sinks = local_flow_sinks(&probe(ProbeFamily::MatchArm, "Size::Small =>", 3), None);
        assert_eq!(sinks[0].text, "Size::Small =>");
    }

    #[test]
    fn return_value_flow_distinguishes_unknown_and_obvious_expression() {
        let unknown_probe = probe(ProbeFamily::ReturnValue, "opaque_value", 2);
        let value_probe = probe(ProbeFamily::ReturnValue, "total + 1", 2);

        let unknown_sinks = local_flow_sinks(&unknown_probe, None);
        let value_sinks = local_flow_sinks(&value_probe, None);

        assert_eq!(unknown_sinks[0].kind, FlowSinkKind::Unknown);
        assert_eq!(unknown_sinks[0].text, "unknown sink");
        assert_eq!(value_sinks[0].kind, FlowSinkKind::ReturnValue);
        assert_eq!(value_sinks[0].text, "total + 1");
    }

    #[test]
    fn predicate_flow_uses_field_construction_when_no_return_is_available() {
        let owner = FunctionSummary {
            id: SymbolId("src/lib.rs::score".to_string()),
            name: "score".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 5,
            body: "pub fn score(amount: i32) -> Response {\n    if amount > 10 {\n        status: amount,\n    }\n}"
                .into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            item: Default::default(),
            impl_context: Default::default(),
        };
        let probe = probe(ProbeFamily::Predicate, "amount > 10", 2);

        let sinks = local_flow_sinks(&probe, Some(&owner));

        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].kind, FlowSinkKind::StructField);
        assert_eq!(sinks[0].text, "status: amount");
    }

    // Regression for a false propagation claim: a `let`-bound predicate with
    // no return in scope must not credit an unrelated struct field (one whose
    // value expression shares no identifier with the predicate) as the flow
    // sink. Picking the first colon-shaped line regardless of relevance
    // reported a fabricated "propagation: yes" for a field that could never
    // have been influenced by the changed comparison.
    #[test]
    fn predicate_flow_does_not_credit_unrelated_struct_field() {
        let owner = FunctionSummary {
            id: SymbolId("src/lib.rs::quote".to_string()),
            name: "quote".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 6,
            body: "pub fn quote(amount: i32, threshold: i32) -> Quote {\n    let eligible = amount >= threshold;\n    Quote {\n        code: 200,\n        eligible,\n    }\n}"
                .into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            item: Default::default(),
            impl_context: Default::default(),
        };
        let probe = probe(ProbeFamily::Predicate, "amount >= threshold", 2);

        let sinks = local_flow_sinks(&probe, Some(&owner));

        assert!(
            sinks.is_empty(),
            "an unrelated literal field must not be credited as the predicate's flow sink, got {sinks:?}"
        );
    }

    #[test]
    fn predicate_flow_credits_struct_field_that_references_predicate_operand() {
        let owner = FunctionSummary {
            id: SymbolId("src/lib.rs::quote".to_string()),
            name: "quote".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 6,
            body: "pub fn quote(amount: i32, threshold: i32) -> Quote {\n    let eligible = amount >= threshold;\n    Quote {\n        code: 200,\n        remaining: threshold,\n    }\n}"
                .into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            item: Default::default(),
            impl_context: Default::default(),
        };
        let probe = probe(ProbeFamily::Predicate, "amount >= threshold", 2);

        let sinks = local_flow_sinks(&probe, Some(&owner));

        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].kind, FlowSinkKind::StructField);
        assert_eq!(sinks[0].text, "remaining: threshold");
    }

    fn function(body: &str) -> FunctionSummary {
        FunctionSummary {
            id: SymbolId("src/lib.rs::score".to_string()),
            name: "score".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: body.lines().count(),
            body: body.into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: vec![ReturnFact {
                line: 3,
                text: "amount - 1".to_string(),
            }],
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            item: Default::default(),
            impl_context: Default::default(),
        }
    }

    /// #6694: `if c { a } else { b }` as a helper's whole body over two
    /// distinct parameters sinks the condition at the first branch value;
    /// every other shape keeps no sink.
    #[test]
    fn parameter_returning_tail_if_sinks_the_condition_only_when_whole_and_distinct() {
        let sinks = |body: &str| {
            let owner = function(body);
            local_flow_sinks(
                &probe(ProbeFamily::Predicate, "cap < value", 2),
                Some(&owner),
            )
        };
        let capped = |branches: &str, prefix: &str| {
            format!(
                "fn capped<T: PartialOrd + Copy>(value: T, cap: T) -> T {{\n{prefix}    if cap < value {{\n{branches}}}\n}}"
            )
        };
        let found = sinks(&capped(
            "        cap\n    } else {\n        value\n    ",
            "",
        ));
        assert!(
            found
                .iter()
                .any(|sink| sink.kind == FlowSinkKind::ReturnValue
                    && sink.text == "cap"
                    && sink.line == 3),
            "{found:?}"
        );
        for (label, body) in [
            (
                "a statement before the if",
                capped(
                    "        cap\n    } else {\n        value\n    ",
                    "    let value = value;\n",
                ),
            ),
            (
                "the same parameter in both branches",
                capped("        value\n    } else {\n        value\n    ", ""),
            ),
            (
                "a branch that is no parameter",
                capped("        cap\n    } else {\n        other\n    ", ""),
            ),
            (
                "a statement after the branches",
                capped("        cap\n    } else {\n        value\n    ", "")
                    .replace("    }\n}", "    }\n    ;\n}"),
            ),
        ] {
            let found = sinks(&body);
            assert!(
                found
                    .iter()
                    .all(|sink| sink.text != "cap" && sink.text != "value"),
                "{label}: {found:?}"
            );
        }
        // A unit-returning function has no value to decide.
        let unit = sinks(
            "fn capped(value: u32, cap: u32) {\n    if cap < value {\n        cap\n    } else {\n        value\n    }\n}",
        );
        assert!(
            unit.iter()
                .all(|sink| sink.text != "cap" && sink.text != "value"),
            "{unit:?}"
        );
    }

    // ── #6695: `.ok_or(Variant)?` propagates that error from the owner ──

    const OK_OR_LINE: &str = "let d = digit(c).ok_or_else(|| CodeError::NotDigit)?;";

    fn ok_or_owner(body: &str) -> FunctionSummary {
        FunctionSummary {
            returns: Vec::new(),
            ..function(body)
        }
    }

    fn ok_or_propagation(body: &str, line: usize) -> (Vec<FlowSinkFact>, StageEvidence) {
        let owner = ok_or_owner(body);
        let probe = probe(ProbeFamily::ErrorPath, OK_OR_LINE, line);
        let sinks = local_flow_sinks(&probe, Some(&owner));
        let witness = super::super::propagation_witness::current_path_witness(&probe, &sinks);
        let evidence = propagation_evidence_with_witness(&probe, &sinks, witness.as_ref());
        (sinks, evidence)
    }

    #[test]
    fn question_mark_ok_or_in_the_owner_body_is_a_complete_error_witness() {
        let (sinks, evidence) = ok_or_propagation(
            "pub fn parse_code(s: &str) -> Result<u32, CodeError> {\n    let mut value = 0;\n    for c in s.chars().take(4) {\n        let d = digit(c).ok_or_else(|| CodeError::NotDigit)?;\n        value = value * 10 + d;\n    }\n    Ok(value)\n}",
            4,
        );
        assert_eq!(sinks.len(), 1, "{sinks:?}");
        assert_eq!(sinks[0].kind, FlowSinkKind::ErrorVariant);
        assert_eq!(sinks[0].text, "Result::Err(CodeError::NotDigit)");
        assert_eq!(evidence.state, StageState::Yes, "{}", evidence.summary);
        assert!(
            evidence
                .summary
                .contains("Complete propagation witness reaches error variant"),
            "{}",
            evidence.summary
        );
    }

    #[test]
    fn question_mark_ok_or_inside_a_closure_or_async_block_is_not_owner_propagation() {
        for (body, line) in [
            // A braced closure body: `?` returns from the closure.
            (
                "pub fn parse_code(s: &str) -> Result<Vec<u32>, CodeError> {\n    s.chars().map(|c| {\n        let d = digit(c).ok_or_else(|| CodeError::NotDigit)?;\n        Ok(d)\n    }).collect()\n}",
                3,
            ),
            // A closure body without braces, continued on the next line.
            (
                "pub fn parse_code(s: &str) -> Result<Vec<u32>, CodeError> {\n    let all = s.chars().map(|c|\n        let d = digit(c).ok_or_else(|| CodeError::NotDigit)?;\n    );\n    Ok(all)\n}",
                3,
            ),
            // An async block returns from the block's future.
            (
                "pub fn parse_code(s: &str) -> Result<u32, CodeError> {\n    let fut = async move {\n        let d = digit(c).ok_or_else(|| CodeError::NotDigit)?;\n        Ok(d)\n    };\n    Ok(0)\n}",
                3,
            ),
            // The owner body line does not hold the changed expression.
            (
                "pub fn parse_code(s: &str) -> Result<u32, CodeError> {\n    let d = other(c).ok_or_else(|| CodeError::NotDigit)?;\n    Ok(d)\n}",
                2,
            ),
        ] {
            let (sinks, evidence) = ok_or_propagation(body, line);
            assert!(
                sinks
                    .iter()
                    .all(|sink| sink.text != "Result::Err(CodeError::NotDigit)"),
                "no owner-level error sink for {body:?}: {sinks:?}"
            );
            assert_ne!(evidence.state, StageState::Yes, "{body:?}");
        }
    }

    #[test]
    fn question_mark_ok_or_scan_masks_char_literals_but_keeps_lifetimes() {
        // A `'}'` char literal inside a closure must not pop the closure's
        // delimiter: the `?` still returns from the closure (CodeRabbit,
        // PR #6786). Without masking, the scan saw every delimiter closed
        // and emitted an owner-level error sink.
        let (sinks, evidence) = ok_or_propagation(
            "pub fn parse_code(s: &str) -> Result<u32, CodeError> {\n    let f = |c: char| -> Result<u32, CodeError> {\n        if c == '}' { return Ok(0); }\n        let d = digit(c).ok_or_else(|| CodeError::NotDigit)?;\n        Ok(d)\n    };\n    f('1')\n}",
            4,
        );
        assert!(
            sinks
                .iter()
                .all(|sink| sink.text != "Result::Err(CodeError::NotDigit)"),
            "a closure-local `?` after a '}}' literal is not owner propagation: {sinks:?}"
        );
        assert_ne!(evidence.state, StageState::Yes, "{}", evidence.summary);

        // Positive control: a `'}'` literal and a lifetime/label in the
        // owner body itself leave the line at owner level.
        let (sinks, evidence) = ok_or_propagation(
            "pub fn parse_code<'a>(s: &'a str) -> Result<u32, CodeError> {\n    let close = '}';\n    'outer: for c in s.chars() {\n        let d = digit(c).ok_or_else(|| CodeError::NotDigit)?;\n        if d == 0 { break 'outer; }\n    }\n    Ok(close as u32)\n}",
            4,
        );
        assert_eq!(sinks.len(), 1, "{sinks:?}");
        assert_eq!(sinks[0].text, "Result::Err(CodeError::NotDigit)");
        assert_eq!(evidence.state, StageState::Yes, "{}", evidence.summary);
    }

    #[test]
    fn question_mark_ok_or_sink_requires_the_owner_error_type_to_be_the_variant_enum() {
        // Same type: the `?` returns the variant unchanged.
        let owner = ok_or_owner(
            "pub fn parse(x: Option<u8>) -> Result<u8, Inner> {\n    let v = x.ok_or(Inner::Bad)?;\n    Ok(v)\n}",
        );
        let probe = probe(ProbeFamily::ErrorPath, "let v = x.ok_or(Inner::Bad)?;", 2);
        let sinks = local_flow_sinks(&probe, Some(&owner));
        assert!(
            sinks
                .iter()
                .any(|sink| sink.text == "Result::Err(Inner::Bad)"),
            "{sinks:?}"
        );
        // Converting type: `?` turns `Inner::Bad` into whatever `From<Inner>
        // for Outer` builds, so no exact owner-level variant is claimed.
        for signature in [
            "pub fn parse(x: Option<u8>) -> Result<u8, Outer> {",
            "pub fn parse(x: Option<u8>) -> Result<u8> {",
            "pub fn parse(x: Option<u8>) -> io::Result<u8> {",
            "pub fn parse(x: Option<u8>) -> Result<u8, Box<dyn Error>> {",
        ] {
            let owner = ok_or_owner(&format!(
                "{signature}\n    let v = x.ok_or(Inner::Bad)?;\n    Ok(v)\n}}"
            ));
            let sinks = local_flow_sinks(&probe, Some(&owner));
            assert!(
                sinks
                    .iter()
                    .all(|sink| sink.text != "Result::Err(Inner::Bad)"),
                "{signature}: {sinks:?}"
            );
            // The fallback sink flow does emit cannot complete the witness
            // through the generic identity rule either.
            let witness = super::super::propagation_witness::current_path_witness(&probe, &sinks);
            let evidence = propagation_evidence_with_witness(&probe, &sinks, witness.as_ref());
            assert_ne!(
                evidence.state,
                StageState::Yes,
                "{signature}: {}",
                evidence.summary
            );
        }
        // A same-named enum in another module, and a `fn`-level generic that
        // shadows the crate enum's name, are different error types.
        for (definition, variant) in [
            (
                "pub fn parse(x: Option<u8>) -> Result<u8, E> {\n    let v = x.ok_or(other::E::Bad)?;\n    Ok(v)\n}",
                "other::E::Bad",
            ),
            (
                "pub fn parse<E: From<crate::E>>(x: Option<u8>) -> Result<u8, E> {\n    let v = x.ok_or(crate::E::Bad)?;\n    Ok(v)\n}",
                "crate::E::Bad",
            ),
            (
                "pub fn parse<'a, E>(x: Option<&'a u8>) -> Result<u8, E> {\n    let v = x.ok_or(E::Bad)?;\n    Ok(*v)\n}",
                "E::Bad",
            ),
            (
                "pub fn parse<F: Fn(u8) -> u8, E>(x: Option<u8>, f: F) -> Result<u8, E> {\n    let v = x.ok_or(E::Bad)?;\n    Ok(f(v))\n}",
                "E::Bad",
            ),
        ] {
            let owner = ok_or_owner(definition);
            assert!(
                !owner_error_type_names_variant_enum(Some(&owner), variant),
                "{definition}"
            );
        }
        // `crate::` on either side is the same local path.
        let owner = ok_or_owner(
            "pub fn parse(x: Option<u8>) -> Result<u8, crate::E> {\n    let v = x.ok_or(E::Bad)?;\n    Ok(v)\n}",
        );
        assert!(owner_error_type_names_variant_enum(Some(&owner), "E::Bad"));
        assert!(owner_error_type_names_variant_enum(
            Some(&owner),
            "crate::E::Bad"
        ));
        // Nested generics in the success type still split at the right comma.
        let owner = ok_or_owner(
            "pub fn parse(x: Option<u8>) -> Result<Vec<(u8, u8)>, crate::Inner> {\n    let v = x.ok_or(Inner::Bad)?;\n    Ok(vec![(v, v)])\n}",
        );
        assert!(owner_error_type_names_variant_enum(
            Some(&owner),
            "Inner::Bad"
        ));
    }

    #[test]
    fn question_mark_ok_or_in_a_braceless_next_line_closure_is_not_owner_propagation() {
        // The closure head ends the previous line and its body is the probe
        // line, with no brace between them: the `?` returns from the closure.
        const LINE: &str = "c.ok_or(CodeError::NotDigit)?;";
        let owner = ok_or_owner(
            "pub fn parse_code(s: &str) -> Result<u32, CodeError> {\n    let f = |c: Option<Result<u32, CodeError>>|\n        c.ok_or(CodeError::NotDigit)?;\n    Ok(0)\n}",
        );
        let probe = probe(ProbeFamily::ErrorPath, LINE, 3);
        assert!(!question_mark_returns_from_owner(&probe, Some(&owner)));
        let sinks = local_flow_sinks(&probe, Some(&owner));
        assert!(
            sinks
                .iter()
                .all(|sink| sink.text != "Result::Err(CodeError::NotDigit)"),
            "{sinks:?}"
        );
        // Positive control: the same line directly in the owner body.
        let owner = ok_or_owner(
            "pub fn parse_code(c: Option<u32>) -> Result<u32, CodeError> {\n    let total = 1;\n    c.ok_or(CodeError::NotDigit)?;\n    Ok(total)\n}",
        );
        assert!(question_mark_returns_from_owner(&probe, Some(&owner)));
    }

    /// #10875: a comparison bound by a `let` whose name nothing reads cannot
    /// influence the owner's value, so the later literal is not its sink.
    #[test]
    fn dead_let_bound_comparison_has_no_value_sink() {
        for (body, expression) in [
            (
                "pub fn score(n: u32) -> u32 {\n    let _flag = n == 5;\n    7\n}",
                "n == 5",
            ),
            (
                "pub fn score(n: u32) -> u32 {\n    let _flag = n == 5;\n    7\n}",
                "let _flag = n == 5;",
            ),
            (
                "pub fn score(n: u32) -> u32 {\n    let mut unused = (n == 5);\n    7\n}",
                "n == 5",
            ),
            (
                "pub fn score(n: u32) -> u32 {\n    let _: bool = n == 5;\n    7\n}",
                "n == 5",
            ),
            (
                "pub fn score(n: u32) -> u32 {\n    let _ = n == 5;\n    7\n}",
                "n == 5",
            ),
            (
                "pub fn score(n: u32) -> u32 {\n    let _flag = n == 5;\n    let _other = 1;\n    7\n}",
                "n == 5",
            ),
        ] {
            let owner = tail_owner(body);
            let probe = probe(ProbeFamily::Predicate, expression, 2);
            let sinks = local_flow_sinks(&probe, Some(&owner));
            assert!(
                !sinks.is_empty() && sinks.iter().all(|sink| sink.kind == FlowSinkKind::Unknown),
                "{body}: {sinks:?}"
            );
            let evidence = propagation_evidence_with_witness(&probe, &sinks, None);
            assert_eq!(evidence.state, StageState::Unknown, "{body}");
        }
    }

    /// #10875 controls: any later occurrence of the name (a read, a shadowing
    /// rebind, a macro or closure capture, an inline format argument) keeps the
    /// binding live, as do shapes the dead-binding rule does not admit.
    #[test]
    fn read_or_unproven_let_bound_comparison_keeps_its_value_sink() {
        for body in [
            // `_`-prefixed but read.
            "pub fn score(n: u32) -> u32 {\n    let _flag = n == 5;\n    if _flag { 7 } else { 8 }\n}",
            "pub fn score(n: u32) -> u32 {\n    let flag = n == 5;\n    if flag { 7 } else { 8 }\n}",
            // A rebind of the name counts as a use (conservative).
            "pub fn score(n: u32) -> u32 {\n    let flag = n == 5;\n    let flag = 1;\n    flag + 6\n}",
            // Macro and closure uses.
            "pub fn score(n: u32) -> u32 {\n    let flag = n == 5;\n    assert!(flag);\n    7\n}",
            "pub fn score(n: u32) -> u32 {\n    let flag = n == 5;\n    let f = || flag;\n    7\n}",
            "pub fn score(n: u32) -> String {\n    let flag = n == 5;\n    format!(\"{flag}\")\n}",
            // The initializer is not the bare comparison.
            "pub fn score(n: u32) -> u32 {\n    let _g = guard(n == 5);\n    7\n}",
            // A raw identifier is read as its plain spelling.
            "pub fn score(n: u32) -> u32 {\n    let r#flag = n == 5;\n    if flag { 7 } else { 8 }\n}",
            // The same comparison also guards the line, so the probe may be
            // the `if` condition rather than the `let`.
            "pub fn score(n: u32) -> u32 {\n    if n == 5 { let _t = n == 5; return 1; }\n    7\n}",
        ] {
            let owner = tail_owner(body);
            let probe = probe(ProbeFamily::Predicate, "n == 5", 2);
            let sinks = local_flow_sinks(&probe, Some(&owner));
            assert!(
                sinks.iter().all(|sink| !sink.text.contains("never read")),
                "{body}: {sinks:?}"
            );
        }
        // The `_`-prefixed-but-read binding keeps its returned-value sink.
        let owner = tail_owner(
            "pub fn score(n: u32) -> u32 {\n    let _flag = n == 5;\n    if _flag { 7 } else { 8 }\n}",
        );
        let probe = probe(ProbeFamily::Predicate, "n == 5", 2);
        let sinks = local_flow_sinks(&probe, Some(&owner));
        assert!(
            sinks
                .iter()
                .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
            "{sinks:?}"
        );
    }

    /// An enclosing block condition that holds a dead `let` keeps its own value
    /// flow: the nested statement's dead binding is not the outer probe's sink.
    #[test]
    fn outer_condition_with_a_nested_dead_let_keeps_its_own_flow() {
        let owner = tail_owner(
            "pub fn score(n: u32) -> u32 {\n    if { let unused = n == 5; n > 0 } { 7 } else { 8 }\n}",
        );
        let probe = probe(ProbeFamily::Predicate, "{ let unused = n == 5; n > 0 }", 2);
        let sinks = local_flow_sinks(&probe, Some(&owner));
        assert!(
            sinks.iter().all(|sink| !sink.text.contains("never read")),
            "{sinks:?}"
        );
        // Control: the nested statement's own comparison is still dead.
        let inner = super::dead_let_bound_comparison(
            &self::probe(ProbeFamily::Predicate, "n == 5", 2),
            Some(&owner),
        );
        assert_eq!(inner.as_deref(), Some("unused"));
    }

    fn tail_owner(body: &str) -> FunctionSummary {
        let mut owner = FunctionSummary {
            returns: Vec::new(),
            ..function(body)
        };
        if let Some(name) = body
            .split_once("fn ")
            .and_then(|(_, rest)| rest.split_once('('))
        {
            owner.name = name.0.to_string();
        }
        owner
    }

    // ── Fix B: value_is_swallowed ─────────────────────────────────────────

    #[test]
    fn swallowed_ok_tail_yields_unknown_sink() {
        let probe = probe(ProbeFamily::SideEffect, "self.persist(amount * 9).ok();", 2);
        let sinks = local_flow_sinks(&probe, None);
        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].kind, FlowSinkKind::Unknown);
        assert!(sinks[0].text.contains("discarded"));
    }

    #[test]
    fn wildcard_discard_binding_yields_unknown_sink() {
        let probe = probe(ProbeFamily::SideEffect, "let _ = compute(x);", 2);
        let sinks = local_flow_sinks(&probe, None);
        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].kind, FlowSinkKind::Unknown);
    }

    #[test]
    fn typed_wildcard_discard_binding_yields_unknown_sink() {
        // #2401: `let _: Ty = expr;` is a typed wildcard discard. The flow
        // stage must flag it as swallowed, matching the infection stage's
        // is_wildcard_discard (which already handles `let _:`).
        let probe = probe(ProbeFamily::SideEffect, "let _: i32 = compute(x);", 2);
        let sinks = local_flow_sinks(&probe, None);
        assert_eq!(sinks.len(), 1);
        assert_eq!(
            sinks[0].kind,
            FlowSinkKind::Unknown,
            "typed wildcard `let _:` must be swallowed, matching infection stage"
        );
    }

    #[test]
    fn whitespace_padded_wildcard_discards_are_still_swallowed() {
        // #3233: whitespace is not semantically meaningful between `let`,
        // `_`, and the binding token. Both stages consume the shared
        // predicate, so these tokenizations must not resurrect a flow sink.
        for expression in [
            "let _ : i32 = compute(x);",
            "let _=compute(x);",
            "let   _   =   compute(x);",
        ] {
            let probe = probe(ProbeFamily::SideEffect, expression, 2);
            let sinks = local_flow_sinks(&probe, None);
            assert_eq!(
                sinks.len(),
                1,
                "`{expression}` must produce exactly one sink"
            );
            assert_eq!(
                sinks[0].kind,
                FlowSinkKind::Unknown,
                "`{expression}` must be swallowed across whitespace shapes"
            );
        }
    }

    #[test]
    fn drop_wrapper_yields_unknown_sink() {
        let probe = probe(ProbeFamily::SideEffect, "drop(compute(x));", 2);
        let sinks = local_flow_sinks(&probe, None);
        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].kind, FlowSinkKind::Unknown);
    }

    #[test]
    fn returned_call_is_not_swallowed_stays_return_value() {
        // Control: `return self.persist(amount*9)` is NOT swallowed — stays exposed
        let probe = probe(
            ProbeFamily::SideEffect,
            "return self.persist(amount * 9);",
            2,
        );
        let sinks = local_flow_sinks(&probe, None);
        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue);
    }

    #[test]
    fn chained_ok_map_is_not_swallowed() {
        // `x.ok().map(f)` is NOT a tail-discard: the value continues to flow
        let probe = probe(
            ProbeFamily::SideEffect,
            "self.compute().ok().map(transform)",
            2,
        );
        let sinks = local_flow_sinks(&probe, None);
        assert_eq!(sinks.len(), 1);
        // Should NOT be Unknown — the value is not swallowed
        assert_ne!(sinks[0].kind, FlowSinkKind::Unknown);
    }

    // ── Fix C: is_non_escaping_effect ────────────────────────────────────

    #[test]
    fn println_macro_yields_unknown_sink() {
        let probe = probe(
            ProbeFamily::SideEffect,
            "println!(\"amount is {}\", amount * 9);",
            2,
        );
        let sinks = local_flow_sinks(&probe, None);
        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].kind, FlowSinkKind::Unknown);
    }

    #[test]
    fn eprintln_macro_yields_unknown_sink() {
        let probe = probe(ProbeFamily::SideEffect, "eprintln!(\"err {}\", msg);", 2);
        let sinks = local_flow_sinks(&probe, None);
        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].kind, FlowSinkKind::Unknown);
    }

    #[test]
    fn log_info_macro_stays_log_message_not_downgraded() {
        // Control: `log::info!` is a capturable sink — must NOT be downgraded
        let probe = probe(
            ProbeFamily::SideEffect,
            "log::info!(\"amount is {}\", amount * 9);",
            2,
        );
        let sinks = local_flow_sinks(&probe, None);
        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].kind, FlowSinkKind::LogMessage);
    }

    #[test]
    fn local_vec_push_yields_unknown_sink() {
        // A provably-local Vec receiver: `let mut items = Vec::new(); items.push(x)`
        let owner = FunctionSummary {
            id: SymbolId("src/lib.rs::collect".to_string()),
            name: "collect".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 5,
            body:
                "pub fn collect(x: i32) {\n    let mut items = Vec::new();\n    items.push(x);\n}"
                    .into(),
            calls: crate::analysis::facts::SharedFactSlice::empty(),
            returns: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            source_role: FunctionSourceRole::Production,
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            impl_attrs: Vec::new(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            item: Default::default(),
            impl_context: Default::default(),
        };
        let probe = probe(ProbeFamily::SideEffect, "items.push(x * 9);", 3);
        let sinks = local_flow_sinks(&probe, Some(&owner));
        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].kind, FlowSinkKind::Unknown);
    }

    #[test]
    fn self_field_push_stays_state_write_not_downgraded() {
        // Control: `self.items.push(x)` — `self` is not a local binding, must stay Yes
        let probe = probe(ProbeFamily::SideEffect, "self.items.push(x * 9);", 2);
        let sinks = local_flow_sinks(&probe, None);
        assert_eq!(sinks.len(), 1);
        // `self` receiver is NOT considered local-dropped — stays StateWrite
        assert_eq!(sinks[0].kind, FlowSinkKind::StateWrite);
    }

    #[test]
    fn direct_collection_state_write_requires_complete_witness() {
        let probe = probe(ProbeFamily::SideEffect, "items.push(5)", 2);
        let sinks = vec![FlowSinkFact {
            kind: FlowSinkKind::StateWrite,
            text: "items.push(5)".to_string(),
            line: 3,
            owner: probe.owner.clone(),
        }];
        let witness = super::super::propagation_witness::current_path_witness(&probe, &sinks);
        let evidence = propagation_evidence_with_witness(&probe, &sinks, witness.as_ref());
        assert_eq!(evidence.state, StageState::Yes);
        assert!(evidence.summary.contains("Complete propagation witness"));

        assert_eq!(
            propagation_evidence_with_witness(&probe, &sinks, None).state,
            StageState::Weak
        );

        let mut invalid = witness.clone();
        if let Some(witness) = invalid.as_mut() {
            witness.semantic_digest = "sha256:invalid".to_string();
        }
        assert_eq!(
            propagation_evidence_with_witness(&probe, &sinks, invalid.as_ref()).state,
            StageState::Weak
        );
    }

    #[test]
    fn event_call_side_effect_keeps_legacy_syntax_propagation() {
        let probe = probe(ProbeFamily::SideEffect, "events.publish(score)", 2);
        let sinks = vec![FlowSinkFact {
            kind: FlowSinkKind::EventCall,
            text: "events.publish(score)".to_string(),
            line: 3,
            owner: probe.owner.clone(),
        }];
        let evidence = propagation_evidence_with_witness(&probe, &sinks, None);
        assert_eq!(evidence.state, StageState::Yes);
        assert!(
            evidence
                .summary
                .contains("Changed behavior appears to influence")
        );
    }

    #[test]
    fn cache_insert_call_deletion_keeps_legacy_syntax_propagation() {
        // observation_verified_call_deletion: `cache.insert` shares a method
        // name with Vec::insert and must not enter the #4575 push family.
        let probe = probe(
            ProbeFamily::CallDeletion,
            "cache.insert(\"result_key\", result)",
            2,
        );
        let sinks = vec![FlowSinkFact {
            kind: FlowSinkKind::StateWrite,
            text: "cache.insert(\"result_key\", result)".to_string(),
            line: 3,
            owner: probe.owner.clone(),
        }];
        let evidence = propagation_evidence_with_witness(&probe, &sinks, None);
        assert_eq!(evidence.state, StageState::Yes);
        assert!(
            evidence
                .summary
                .contains("Changed behavior appears to influence")
        );
        assert!(
            !evidence.summary.contains("Complete propagation witness"),
            "admitting cache.insert would drift delivered CallDeletion goldens"
        );
    }

    fn probe(family: ProbeFamily, expression: &str, line: usize) -> Probe {
        Probe {
            before_condition: None,
            id: ProbeId("probe:test".to_string()),
            location: SourceLocation::new("src/lib.rs", line, 1),
            owner: Some(SymbolId("src/lib.rs::score".to_string())),
            family,
            delta: DeltaKind::Control,
            before: None,
            after: Some(expression.to_string()),
            expression: expression.to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        }
    }
}

//! A one-line edit whose only change is a string literal inside a chain of
//! string methods over an owner parameter (#17798, #17881).
//!
//! `value = name.lower().replace("_", "-")` to `.replace("_", "+")` gives a
//! different result only for a `name` that holds an underscore. A strong
//! exact-value assertion whose every call passes a string both versions map
//! to the same text (`canonicalize("Foo")`) passes before and after the
//! edit, so reach plus a strong oracle does not discriminate it.
//!
//! This is the string twin of the numeric rule in `constant_arithmetic.rs`
//! and shares its gates: the same line shapes (`return <expr>` or
//! `<name> = <expr>`), a stable parameter, a non-recursive owner, the strong
//! call rows of `boundary.rs`, and the caller's check that every path to the
//! owner is a direct call. The expression is one parameter followed by
//! `.lower()`, `.upper()`, `.strip()`, `.lstrip()`, `.rstrip()` with no
//! argument, or `.replace(old, new)` with two plain string literals. Every
//! string involved must decode to printable ASCII (call inputs: no escape), where these
//! methods behave the same in Python and in the evaluator here; anything
//! else leaves the verdict to the other rules. Evaluation is bounded
//! (`CHAIN_BUDGET`): a chain with too many steps or a text past the byte
//! limit is not evaluated.

use super::PythonOwner;
use super::assertion_selection::PythonAssertionFocus;
use super::boundary::strong_owner_call_values;
use super::call_variant::{PythonCallVariantEvidence, spellings};
use super::constant_arithmetic::{runs_on_every_call, statement_expression};
use super::discriminators::python_string_literal_value;
use super::module_callees::calls_own_name;
use super::related_tests::PythonRelatedCandidate;
use crate::domain::OwnerKind;
use rustpython_parser::Tok;
use rustpython_parser::ast::{self, Expr};

/// One step of the method chain.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    Lower,
    Upper,
    Strip,
    LeftStrip,
    RightStrip,
    Replace(String, String),
}

/// A changed line pair read as two chains over one parameter.
struct ChangedChain {
    param: String,
    old_steps: Vec<Step>,
    new_steps: Vec<Step>,
    old_text: String,
    new_text: String,
}

/// Evidence that every strong related call passes the chain's parameter a
/// string both versions transform alike, or None.
pub(super) fn python_string_transform_evidence(
    old_line: &str,
    new_line: &str,
    line: usize,
    owner: &PythonOwner,
    owner_source: Option<&str>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<PythonCallVariantEvidence> {
    if !matches!(
        owner.owner_kind,
        Some(OwnerKind::Function | OwnerKind::Method | OwnerKind::ClassMethod)
    ) || owner.term_facts.calls_own_name()
    {
        return None;
    }
    let ChangedChain {
        param,
        old_steps,
        new_steps,
        old_text,
        new_text,
    } = changed_chain(old_line, new_line)?;
    // A function of the owner's module that calls the owner (a fallback the
    // owner itself calls, say) can re-enter the changed line with an input no
    // test row spells, so the rows are not every input the test drives. The
    // check is textual over the module (a mention in a docstring or comment
    // counts) and fails closed; without the module
    // source the rule does not apply.
    if !owner_source.is_some_and(|source| !calls_own_name(source, &owner.name)) {
        return None;
    }
    if !owner
        .parameters
        .iter()
        .any(|parameter| parameter.name == param)
        || !owner.term_facts.is_stable_parameter(&param)
    {
        return None;
    }
    let rows = strong_owner_call_values(owner, related_candidates, focus)?;
    if rows.is_empty() {
        return None;
    }
    for row in &rows {
        let input = plain_string(row.values.get(&param)?)?;
        // A chain over budget is not evaluated; the verdict stays with the
        // other rules.
        if apply(&old_steps, &input, CHAIN_BUDGET)? != apply(&new_steps, &input, CHAIN_BUDGET)? {
            return None;
        }
    }
    // The finding asks for an input the two chains transform differently, so
    // one must be known to exist: a later step can undo the edit
    // (`.replace("_", "-").replace("+", "-")` against
    // `.replace("_", "+").replace("+", "-")`), and then no input separates the
    // versions. Without a witness the verdict stays with the other rules.
    let witness = first_difference(&old_steps, &new_steps)?;
    // The witness is named as a repair target only when every call runs the
    // line, as in the numeric rule, and only when it reads back as the same
    // string inside the quoted hint.
    let example = owner_source
        .is_some_and(|source| runs_on_every_call(source, owner, line))
        .then_some(witness)
        .filter(|candidate| shown_verbatim(candidate));
    Some(PythonCallVariantEvidence {
        discriminator: format!(
            "`{param}` with a value that `{old_text}` and `{new_text}` evaluate differently{}",
            match example {
                Some(example) => format!(", such as `\"{example}\"`"),
                None => String::new(),
            }
        ),
        old_call: old_text,
        new_call: new_text,
    })
}

/// The parameter, both step lists and both spellings of a line pair whose
/// only differing tokens are string literals and whose expression is a
/// readable chain on both sides.
fn changed_chain(old_line: &str, new_line: &str) -> Option<ChangedChain> {
    let indent = |line: &str| line.len() - line.trim_start().len();
    if old_line.get(..indent(old_line)) != new_line.get(..indent(new_line)) {
        return None;
    }
    let old_tokens = spellings(old_line)?;
    let new_tokens = spellings(new_line)?;
    if old_tokens.len() != new_tokens.len() {
        return None;
    }
    let mut changed = false;
    for ((old_tok, old_text), (new_tok, new_text)) in old_tokens.iter().zip(&new_tokens) {
        if old_tok == new_tok && old_text == new_text {
            continue;
        }
        if !matches!(old_tok, Tok::String { .. }) || !matches!(new_tok, Tok::String { .. }) {
            return None;
        }
        changed = true;
    }
    if !changed {
        return None;
    }
    let (old_target, old_expr, old_text) = statement_expression(old_line)?;
    let (new_target, new_expr, new_text) = statement_expression(new_line)?;
    if old_target != new_target {
        return None;
    }
    let (old_param, old_steps) = chain(&old_expr)?;
    let (new_param, new_steps) = chain(&new_expr)?;
    (old_param == new_param && !old_steps.is_empty() && old_steps != new_steps).then_some(
        ChangedChain {
            param: old_param,
            old_steps,
            new_steps,
            old_text,
            new_text,
        },
    )
}

/// The root parameter and the steps applied to it, innermost first. A chain
/// with more steps than the budget allows is not read.
fn chain(expr: &Expr) -> Option<(String, Vec<Step>)> {
    chain_within(expr, CHAIN_BUDGET.steps)
}

fn chain_within(expr: &Expr, steps_left: usize) -> Option<(String, Vec<Step>)> {
    match expr {
        Expr::Name(name) => Some((name.id.to_string(), Vec::new())),
        Expr::Call(call) if call.keywords.is_empty() => {
            let steps_left = steps_left.checked_sub(1)?;
            let Expr::Attribute(attribute) = call.func.as_ref() else {
                return None;
            };
            let step = match (attribute.attr.as_str(), call.args.as_slice()) {
                ("lower", []) => Step::Lower,
                ("upper", []) => Step::Upper,
                ("strip", []) => Step::Strip,
                ("lstrip", []) => Step::LeftStrip,
                ("rstrip", []) => Step::RightStrip,
                ("replace", [from, to]) => {
                    let from = constant_string(from)?;
                    if from.is_empty() {
                        return None;
                    }
                    Step::Replace(from, constant_string(to)?)
                }
                _ => return None,
            };
            let (param, mut steps) = chain_within(&attribute.value, steps_left)?;
            steps.push(step);
            Some((param, steps))
        }
        _ => None,
    }
}

fn constant_string(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Constant(ast::ExprConstant {
            value: ast::Constant::Str(value),
            kind: None,
            ..
        }) if is_plain(value) => Some(value.clone()),
        _ => None,
    }
}

/// Printable ASCII: the text on which Python's and Rust's case mapping,
/// whitespace stripping and substring replacement agree.
fn is_plain(text: &str) -> bool {
    text.bytes().all(|byte| (0x20..=0x7e).contains(&byte))
}

/// A call row's literal argument as a plain string: one unprefixed string
/// literal with no escape, or None.
fn plain_string(literal: &str) -> Option<String> {
    let value = python_string_literal_value(literal)?;
    (is_plain(&value) && !value.contains('\\')).then_some(value)
}

/// The work one chain evaluation may do. A growing `.replace(old, new)`
/// multiplies the text at every step, so a short line can spell a chain whose
/// result is far larger than any source file; such a chain is left unread.
#[derive(Clone, Copy)]
struct ChainBudget {
    /// Most steps in one chain.
    steps: usize,
    /// Most bytes in the input and in every intermediate result.
    bytes: usize,
}

const CHAIN_BUDGET: ChainBudget = ChainBudget {
    steps: 32,
    bytes: 64 * 1024,
};

/// The text the chain gives `input`, or None when the chain has more steps
/// than the budget allows or any value would exceed its byte limit. The size
/// of a replacement is computed before it is allocated.
fn apply(steps: &[Step], input: &str, budget: ChainBudget) -> Option<String> {
    if steps.len() > budget.steps || input.len() > budget.bytes {
        return None;
    }
    let mut value = input.to_string();
    for step in steps {
        value = match step {
            Step::Lower => value.to_ascii_lowercase(),
            Step::Upper => value.to_ascii_uppercase(),
            Step::Strip => value.trim_matches(' ').to_string(),
            Step::LeftStrip => value.trim_start_matches(' ').to_string(),
            Step::RightStrip => value.trim_end_matches(' ').to_string(),
            Step::Replace(from, to) => {
                if to.len() > from.len() {
                    let matches = value.matches(from.as_str()).count();
                    let projected = matches
                        .checked_mul(to.len() - from.len())
                        .and_then(|growth| growth.checked_add(value.len()))?;
                    if projected > budget.bytes {
                        return None;
                    }
                }
                value.replace(from.as_str(), to)
            }
        };
    }
    Some(value)
}

/// A string both chains evaluate within budget and transform differently,
/// tried from the strings the chains themselves name (`"_"` for a changed `.replace("_", ...)`).
fn first_difference(old: &[Step], new: &[Step]) -> Option<String> {
    old.iter()
        .chain(new)
        .filter_map(|step| match step {
            Step::Replace(from, _) => Some(from),
            _ => None,
        })
        // `a{from}b` survives a `strip` step that would eat a searched string
        // made of spaces or padded with them.
        .flat_map(|from| {
            [
                from.clone(),
                from.to_ascii_uppercase(),
                format!(" {from} "),
                format!("a{from}b"),
            ]
        })
        // A candidate either chain cannot evaluate within budget is not an
        // example.
        .find(|candidate| {
            match (
                apply(old, candidate, CHAIN_BUDGET),
                apply(new, candidate, CHAIN_BUDGET),
            ) {
                (Some(old_value), Some(new_value)) => old_value != new_value,
                _ => false,
            }
        })
}

/// Whether `text` printed as a double-quoted Python literal inside a backtick
/// span reads back as itself. A quote, a backslash or a backtick would need
/// an escape there (`\n` printed bare reads as a newline).
fn shown_verbatim(text: &str) -> bool {
    !text.contains(['"', '\\', '`'])
}

/// The value a one-statement chain line gives `input`, for the tests.
#[cfg(test)]
pub(super) fn transformed(line: &str, input: &str) -> Option<String> {
    let (_, expr, _) = statement_expression(line)?;
    let (_, steps) = chain(&expr)?;
    apply(&steps, input, CHAIN_BUDGET)
}

/// `transformed` under a caller-chosen byte limit, for the budget tests.
#[cfg(test)]
pub(super) fn transformed_within(line: &str, input: &str, bytes: usize) -> Option<String> {
    let (_, expr, _) = statement_expression(line)?;
    let (_, steps) = chain(&expr)?;
    apply(
        &steps,
        input,
        ChainBudget {
            steps: CHAIN_BUDGET.steps,
            bytes,
        },
    )
}

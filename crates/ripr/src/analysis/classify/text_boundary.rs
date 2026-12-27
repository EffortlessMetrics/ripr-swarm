//! A changed character comparison whose related tests pass the character
//! inside a text (#5305).
//!
//! In `for digit in input.bytes() { if digit > b'9' { .. } }` the compared
//! value is one character of `input`, so a test that calls the owner with
//! `"192a"` passes the boundary character `9` although no argument is
//! `b'9'`. ripr does not follow which characters of a text reach the
//! comparison. It must then neither credit the boundary, since the loop may
//! stop earlier, nor report the boundary input as missing, since an agent
//! would add a test that is already there. This reading only names that
//! uncertainty. It never raises a finding.

use super::activation::{
    ActivationWithBoundaryInput, comparison_operands, condition_without_layout,
    function_parameters, has_observed_boundary_equality, owner_input_values,
    returned_comparison_view,
};
use super::context::ProbeContext;
use super::infection::boolean_conditions;
use super::owner_value_sink::parse_expression;
use crate::analysis::extract::extract_literals;
use crate::analysis::language::mask_rust_comments_and_strings;
use crate::analysis::rust_index::FunctionSummary;
use crate::analysis::syntax::parse_clean_source_file;
use crate::domain::{DiscriminatorShape, ProbeFamily, ValueContext};
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasArgList},
};

/// Marks the reason in a stage summary, so a generic "no boundary input"
/// line is not printed beside it.
pub(super) const TEXT_HOLDS_BOUNDARY: &str = "a related test passes text that holds ";

/// The longest text literal the reason quotes.
const QUOTED_TEXT_LIMIT: usize = 40;

pub(in crate::analysis) fn refine_text_boundary(
    context: &ProbeContext<'_>,
    gathered: &mut ActivationWithBoundaryInput,
) {
    let probe = context.boundary_probe();
    let is_missing_boundary = |shape: DiscriminatorShape| shape == DiscriminatorShape::Boundary;
    let names_missing_input = gathered
        .activation
        .missing_discriminators
        .iter()
        .any(|fact| is_missing_boundary(fact.shape));
    let (expression, before) = match probe.family {
        ProbeFamily::Predicate => (probe.expression.clone(), probe.before.clone()),
        // A returned comparison shares the predicate's gap. Without one its
        // own readings may credit the returned value, so they stand.
        ProbeFamily::ReturnValue if names_missing_input => match returned_comparison_view(probe) {
            Some(view) => (view.expression, view.before),
            None => return,
        },
        _ => return,
    };
    let Some(owner) = context.owner_fn else {
        return;
    };
    if gathered.literal_length_boundary.is_some()
        || gathered.slice_counter_boundary.is_some()
        || has_observed_boundary_equality(&gathered.activation)
    {
        return;
    }
    let Some(boundaries) = changed_characters(&expression, before.as_deref()) else {
        return;
    };
    let Some(characters) = boundary_characters(&boundaries) else {
        return;
    };
    // Only a value an owner call passes to a named parameter. A table row is
    // also listed as an input, but its cells include the expected results.
    let parameters = function_parameters(owner);
    let arguments = gathered
        .activation
        .observed_values
        .iter()
        .filter(|fact| fact.context == ValueContext::FunctionArgument)
        .filter_map(|fact| fact.value.split_once(" = "))
        .filter(|(name, _)| parameters.iter().any(|parameter| parameter == name))
        .map(|(_, value)| value)
        .collect::<Vec<_>>();
    let Some(text) = text_holding_every(&characters, &arguments) else {
        return;
    };
    // Checked last: these parse or scan the owner and every input.
    if owner_input_values(&gathered.activation)
        .iter()
        .flat_map(|input| extract_literals(input))
        .any(|literal| literal.ends_with('\''))
        || reads_receiver(&expression)
        || takes_a_character(owner)
    {
        return;
    }
    let quoted = if text.chars().count() <= QUOTED_TEXT_LIMIT && !text.contains('\n') {
        format!(" (`{text}`)")
    } else {
        String::new()
    };
    let reason = format!(
        "{TEXT_HOLDS_BOUNDARY}the changed boundary [{}] to `{}`{quoted}, and ripr does not follow which characters of a text reach the comparison",
        boundaries.join(", "),
        owner.name
    );
    gathered
        .activation
        .missing_discriminators
        .retain(|fact| !is_missing_boundary(fact.shape));
    // A reason already named (an operand ripr cannot read, a guard that
    // decides) stays first: it says more about the condition.
    gathered.unresolved_boundary = Some(match gathered.unresolved_boundary.take() {
        Some(named) => format!("{named}; {reason}"),
        None => reason,
    });
}

/// The character literals the changed comparisons compare with. `None` when a
/// changed condition is not a comparison with one, such as a bound on a count
/// beside it or a flag: an input at that condition is another question.
fn changed_characters(expression: &str, before: Option<&str>) -> Option<Vec<String>> {
    let new = boolean_conditions(expression);
    let old = before.map(boolean_conditions).unwrap_or_default();
    let changed = if new.len() == old.len() {
        new.iter()
            .zip(&old)
            .filter(|(new, old)| condition_without_layout(new) != condition_without_layout(old))
            .map(|(new, _)| *new)
            .collect::<Vec<_>>()
    } else {
        new
    };
    let mut characters = changed
        .into_iter()
        .map(|condition| {
            let (left, right) = comparison_operands(condition)?;
            [right, left].into_iter().find_map(|operand| {
                let operand = operand.trim_matches(['(', ')', '*', '&', ' ']);
                let literals = extract_literals(operand);
                (operand.ends_with('\'') && literals == [operand]).then(|| operand.to_string())
            })
        })
        .collect::<Option<Vec<_>>>()?;
    characters.sort();
    characters.dedup();
    Some(characters)
}

enum Character {
    Char(char),
    Byte(u8),
}

/// The values of the changed boundaries.
fn boundary_characters(boundaries: &[String]) -> Option<Vec<Character>> {
    if boundaries.is_empty() {
        return None;
    }
    boundaries
        .iter()
        .map(|literal| {
            let ast::Expr::Literal(literal) = parse_expression(literal)? else {
                return None;
            };
            match literal.kind() {
                ast::LiteralKind::Char(ch) => ch.value().ok().map(Character::Char),
                ast::LiteralKind::Byte(byte) => byte.value().ok().map(Character::Byte),
                _ => None,
            }
        })
        .collect()
}

/// The first input that is one text literal holding every boundary, as it is
/// written in the test.
fn text_holding_every(boundaries: &[Character], inputs: &[&str]) -> Option<String> {
    inputs
        .iter()
        .filter(|input| input.contains('"'))
        .find_map(|input| {
            let literal = text_literal(parse_expression(input)?)?;
            let bytes = match literal.kind() {
                ast::LiteralKind::String(text) => text.value().ok()?.into_owned().into_bytes(),
                ast::LiteralKind::ByteString(text) => text.value().ok()?.into_owned(),
                _ => return None,
            };
            let text = std::str::from_utf8(&bytes).ok();
            boundaries
                .iter()
                .all(|boundary| match boundary {
                    Character::Byte(byte) => bytes.contains(byte),
                    Character::Char(ch) => match text {
                        Some(text) => text.contains(*ch),
                        None => u8::try_from(*ch).is_ok_and(|byte| bytes.contains(&byte)),
                    },
                })
                .then(|| literal.syntax().text().to_string())
        })
}

/// The text literal `expr` passes unchanged: written in place, borrowed, or
/// through a conversion that keeps every character.
fn text_literal(expr: ast::Expr) -> Option<ast::Literal> {
    match expr {
        ast::Expr::Literal(literal) => Some(literal),
        ast::Expr::ParenExpr(paren) => text_literal(paren.expr()?),
        ast::Expr::RefExpr(reference) => text_literal(reference.expr()?),
        ast::Expr::MethodCallExpr(call) => {
            let keeps_text = matches!(
                &*call.name_ref()?.text(),
                "as_bytes" | "as_ref" | "as_str" | "into" | "to_owned" | "to_string" | "to_vec"
            );
            let bare = call.arg_list()?.args().next().is_none();
            (keeps_text && bare).then(|| text_literal(call.receiver()?))?
        }
        ast::Expr::CallExpr(call) => {
            let path = call.expr()?.syntax().text().to_string();
            let mut arguments = call.arg_list()?.args();
            let argument = arguments.next()?;
            (path == "String::from" && arguments.next().is_none())
                .then(|| text_literal(argument))?
        }
        _ => None,
    }
}

/// Whether the comparison reads the receiver (`c == self.separator`): that
/// value comes from the object, not from the text argument.
fn reads_receiver(expression: &str) -> bool {
    mask_rust_comments_and_strings(expression)
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .any(|word| word == "self")
}

/// Whether the owner takes a character or byte of its own. The comparison
/// may read that parameter, and then a text beside it says nothing about the
/// boundary. An owner whose signature does not parse counts as taking one.
fn takes_a_character(owner: &FunctionSummary) -> bool {
    let Some(parameters) = parse_clean_source_file(owner.body.as_str())
        .and_then(|parse| parse.tree().syntax().descendants().find_map(ast::Fn::cast))
        .and_then(|function| function.param_list())
    else {
        return true;
    };
    parameters.params().any(|parameter| {
        let Some(ty) = parameter.ty() else {
            return true;
        };
        // `&[u8]`, `[u8; 4]` and `Vec<u8>` are texts here; `u8`, `&char`
        // and `Option<char>` are one character.
        let ty: String = ty
            .syntax()
            .text()
            .to_string()
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect();
        let ty = ty.trim_start_matches(['&', '(']).trim_start_matches("mut");
        let ty = ty
            .strip_prefix("Option<")
            .and_then(|inner| inner.strip_suffix('>'))
            .unwrap_or(ty);
        matches!(ty, "u8" | "char" | "Self")
    })
}

#[cfg(test)]
mod tests;

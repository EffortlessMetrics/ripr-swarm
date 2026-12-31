//! An expected value that is the changed owner's own result, held in a local
//! or passed through a `format!` that adds nothing (#23087).
//!
//! `assert_eq!(label(1), label(1))` compares the owner with itself, and the
//! readings in the parent module say so when the owner call, or a helper that
//! runs it, stands in the assertion. The same value behind a `let`
//! (`let want = first();`), a template of placeholders only
//! (`format!("{k}")`) or a closure moves with the change just as much. Here
//! each side is written out first and then judged by those readings.
//!
//! The answer only caps an assertion's strength; it grants no credit.

use super::{
    called_paths, calls_owner, equality_operands, expected_computed_through_owner,
    expected_operand_rebound_from_owner, owner_selected_expected::unread_name_bound_from_owner,
};
use crate::analysis::classify::owner_value_sink::parse_expression;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, AstToken,
    ast::{self, HasArgList, HasName},
};

/// How many names and templates are followed from one side.
const STEPS: usize = 8;

/// What the readings need to know about the test and the changed owner.
pub(super) struct Sides<'a> {
    pub(super) test_body: &'a str,
    pub(super) owner: &'a str,
    pub(super) free_owner: bool,
    /// Whether a called function runs the owner.
    pub(super) reaches_owner: &'a dyn Fn(Option<&str>, &str) -> bool,
    /// The value of a name the test binds once, strings masked.
    pub(super) operand_value: &'a dyn Fn(&str) -> Option<String>,
}

impl Sides<'_> {
    /// Whether one side of the equality `text` is the owner's result and the
    /// other, written out, is computed from the owner too.
    pub(super) fn both_come_from_owner(&self, text: &str) -> bool {
        let Some([left, right]) = equality_operands(text) else {
            return false;
        };
        let stated = [left.trim(), right.trim()];
        let [left, right] = [self.written_out(&left), self.written_out(&right)];
        // The caller has judged the assertion as stated.
        let changed = stated != [left.as_str(), right.as_str()];
        let in_place = format!("assert_eq!({left}, {right})");
        changed
            && (expected_computed_through_owner(
                &in_place,
                self.owner,
                self.free_owner,
                self.reaches_owner,
            ) || expected_operand_rebound_from_owner(
                &in_place,
                self.test_body,
                self.owner,
                self.free_owner,
                self.operand_value,
            ))
            || [(&left, &right), (&right, &left)]
                .into_iter()
                .any(|(actual, expected)| {
                    calls_owner(actual, self.owner, self.free_owner)
                        && (self.closure_runs_owner(expected)
                            || template_pieces(expected).is_some_and(|pieces| {
                                pieces.iter().any(|piece| self.holds_owner(piece))
                            }))
                })
    }

    /// `operand` with a name replaced by its one binding, and a template that
    /// is a single placeholder by the value it prints.
    fn written_out(&self, operand: &str) -> String {
        let mut current = operand.trim().to_string();
        for _ in 0..STEPS {
            let printed = template_pieces(&current).and_then(|mut pieces| {
                let only = pieces.pop()?;
                pieces.is_empty().then_some(only)
            });
            let Some(next) = printed
                .or_else(|| self.bound_value(&current))
                .or_else(|| self.read_from_binding(&current))
            else {
                break;
            };
            current = next;
        }
        current
    }

    /// `want.n` with `want` replaced by its binding. The reads after the name
    /// stay, so two different reads of one value are still told apart.
    fn read_from_binding(&self, operand: &str) -> Option<String> {
        // Without a read there is no base to look up.
        if !operand.contains('.') {
            return None;
        }
        let mut base = parse_expression(operand)?;
        loop {
            base = match &base {
                ast::Expr::FieldExpr(read) => read.expr()?,
                ast::Expr::MethodCallExpr(read) if read.arg_list()?.args().next().is_none() => {
                    read.receiver()?
                }
                _ => break,
            };
        }
        let base = base.syntax().text().to_string();
        let reads = operand.trim().strip_prefix(&base)?;
        (!reads.is_empty())
            .then(|| self.bound_value(&base))
            .flatten()
            .map(|value| format!("({value}){reads}"))
    }

    /// The binding's value with its strings, which the shared reader masks.
    fn bound_value(&self, name: &str) -> Option<String> {
        let masked = (self.operand_value)(name)?;
        let parse = parse_clean_source_file_memoized(self.test_body)?;
        let written = parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::LetStmt::cast)
            .find_map(|statement| {
                let ast::Pat::IdentPat(pattern) = statement.pat()? else {
                    return None;
                };
                (pattern.name()?.text() == name)
                    .then(|| statement.initializer())
                    .flatten()
            });
        Some(written.map_or(masked, |value| value.syntax().text().to_string()))
    }

    fn holds_owner(&self, piece: &str) -> bool {
        let value = self.written_out(piece);
        calls_owner(&value, self.owner, self.free_owner)
            || called_paths(&value)
                .iter()
                .any(|(ty, called)| (self.reaches_owner)(ty.as_deref(), called))
            || self.closure_runs_owner(&value)
            || unread_name_bound_from_owner(self.test_body, &value, self.owner, self.free_owner)
    }

    /// Whether `value` calls a closure of the test that calls the owner.
    fn closure_runs_owner(&self, value: &str) -> bool {
        called_paths(value).iter().any(|(ty, called)| {
            ty.is_none()
                && self.bound_value(called).is_some_and(|closure| {
                    matches!(parse_expression(&closure), Some(ast::Expr::ClosureExpr(_)))
                        && calls_owner(&closure, self.owner, self.free_owner)
                })
        })
    }
}

/// The values printed by a `format!` whose template is placeholders only.
/// `None` for any other expression, and for a template with text of its own
/// (`format!("item-{n}")`), which can tell a wrong value apart.
fn template_pieces(expression: &str) -> Option<Vec<String>> {
    // Most operands are no template; do not parse them to find out.
    if !expression.contains("format") {
        return None;
    }
    let ast::Expr::MacroExpr(call) = parse_expression(expression)? else {
        return None;
    };
    let call = call.macro_call()?;
    if call.path()?.segment()?.name_ref()?.text() != "format" {
        return None;
    }
    let tree = call.token_tree()?.syntax().text().to_string();
    let inner = tree.get(1..tree.len().checked_sub(1)?)?;
    let ast::Expr::TupleExpr(arguments) = parse_expression(&format!("({inner},)"))
        .or_else(|| parse_expression(&format!("({inner})")))?
    else {
        return None;
    };
    let mut arguments = arguments.fields();
    let ast::Expr::Literal(template) = arguments.next()? else {
        return None;
    };
    let template = ast::String::cast(template.token())?;
    let template = template.value().ok()?.to_string();
    let mut named: Vec<String> = Vec::new();
    let mut pieces: Vec<String> = Vec::new();
    for argument in arguments {
        let value = match &argument {
            ast::Expr::BinExpr(binding)
                if matches!(
                    binding.op_kind(),
                    Some(ast::BinaryOp::Assignment { op: None })
                ) =>
            {
                named.push(binding.lhs()?.syntax().text().to_string());
                binding.rhs()?
            }
            _ => argument,
        };
        // A printed string literal is text of the test's own.
        if matches!(&value, ast::Expr::Literal(literal)
            if matches!(literal.kind(), ast::LiteralKind::String(_)))
        {
            return None;
        }
        pieces.push(value.syntax().text().to_string());
    }
    let mut rest = template.as_str();
    while !rest.is_empty() {
        let (placeholder, after) = rest.strip_prefix('{')?.split_once('}')?;
        if placeholder.starts_with('{') {
            return None;
        }
        let name = placeholder.split(':').next()?.trim();
        if name.starts_with(|first: char| first.is_alphabetic() || first == '_')
            && !named.iter().any(|known| known == name)
        {
            pieces.push(name.to_string());
        }
        rest = after;
    }
    Some(pieces)
}

#[cfg(test)]
mod tests;

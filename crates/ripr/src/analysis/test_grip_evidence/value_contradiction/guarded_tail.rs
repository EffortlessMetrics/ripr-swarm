//! #20528: read a shared constructor tail below early-return guards.
//!
//! ```text
//! fn bump(n: i32) -> Option<i32> {
//!     if n > 100 { return None; }
//!     Some(n * 2)          // changed to Some(n * 3)
//! }
//! ```
//!
//! The constructor peel (#15414) reads only an owner whose whole body is the
//! one constructor, so a guard above the tail left the two versions
//! uncompared and a pin at `bump(0)` kept its credit although `Some(0)` is
//! the value on both versions.
//!
//! Equal payloads at a pin suffice for agreement when both versions share
//! the guards and neither calls itself. A difference requires more (#22612).
//! Only a call known to get past every guard can witness a difference in
//! the tail. A self call in the guards or the tail needs the whole owner.

use super::{Value, bool_payload_operand_range, branch_index, fold_function_value_within};
use crate::analysis::syntax::parse_clean_source_file;
use ra_ap_syntax::{AstNode, SyntaxKind, ast, ast::HasName};

/// The owner's parameters and the disjunction of its early exits, folded
/// at the same integer width as a boolean payload.
pub(super) struct Guards {
    pub(super) exits: String,
    range: (i128, i128),
}

impl Guards {
    pub(super) fn reaches_tail(&self, arguments: &[i128]) -> bool {
        fold_function_value_within(&self.exits, arguments, Some(self.range))
            == Some(Value::Bool(false))
    }
}

/// Keep the shared guards for the witness search alongside the payloads
/// used to compare asserted inputs. A wrapper may have replaced the
/// function's header, so look for calls of the original `owner_name`.
pub(super) fn shared_payloads(
    current: &str,
    baseline: &str,
    owner_name: &str,
) -> Option<((String, String), Guards)> {
    let current = split_guards(current, owner_name)?;
    let baseline = split_guards(baseline, owner_name)?;
    if current.guards != baseline.guards || current.exits != baseline.exits {
        return None;
    }
    let payloads = super::shared_constructor_payloads(&current.tail, &baseline.tail)?;
    let range = bool_payload_operand_range(&current.exits)?;
    Some((
        payloads,
        Guards {
            exits: current.exits,
            range,
        },
    ))
}

struct GuardedTail {
    guards: Vec<String>,
    exits: String,
    tail: String,
}

/// One or more `if <condition> { return <value>; }` statements above a tail.
/// A `mut` anywhere in the parameter list refuses: a condition could then
/// change a value the tail reads. A condition holding a macro, closure,
/// block, assignment, `let` or `.await` refuses for the same reason.
fn split_guards(body: &str, owner_name: &str) -> Option<GuardedTail> {
    let parse = parse_clean_source_file(body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let param_list = function.param_list()?;
    if param_list
        .syntax()
        .descendants_with_tokens()
        .any(|element| element.kind() == SyntaxKind::MUT_KW)
    {
        return None;
    }
    let block = function.body()?;
    let statements = block.stmt_list()?;
    let tail = statements.tail_expr()?;
    let mut guards = Vec::new();
    let mut conditions = Vec::new();
    for statement in statements.statements() {
        let ast::Stmt::ExprStmt(statement) = statement else {
            return None;
        };
        let ast::Expr::IfExpr(guard) = statement.expr()? else {
            return None;
        };
        let condition = guard.condition()?;
        if guard.else_branch().is_some() || !is_plain_condition(&condition) {
            return None;
        }
        let then = guard.then_branch()?.stmt_list()?;
        let returned = match (then.statements().next(), then.tail_expr()) {
            (None, Some(ast::Expr::ReturnExpr(returned))) => returned,
            (Some(ast::Stmt::ExprStmt(only)), None) if then.statements().count() == 1 => {
                match only.expr()? {
                    ast::Expr::ReturnExpr(returned) => returned,
                    _ => return None,
                }
            }
            _ => return None,
        };
        returned.expr()?;
        guards.push(guard.syntax().text().to_string());
        conditions.push(format!("({})", condition.syntax().text()));
    }
    // The same function can be called as either `bump` or `r#bump`.
    let name = owner_name.trim_start_matches("r#");
    if guards.is_empty()
        || branch_index::calls_itself(&function, &block, name)
        || (body.contains("r#")
            && branch_index::calls_itself(&function, &block, &format!("r#{name}")))
    {
        return None;
    }
    let header = format!(
        "fn {}{}",
        function.name()?.text(),
        param_list.syntax().text()
    );
    let return_type = function
        .ret_type()
        .map(|ret| format!(" {}", ret.syntax().text()))
        .unwrap_or_default();
    Some(GuardedTail {
        guards,
        exits: format!("{header} -> bool {{ {} }}", conditions.join(" || ")),
        tail: format!(
            "{header}{return_type} {{\n    {}\n}}\n",
            tail.syntax().text()
        ),
    })
}

/// Whether evaluating `condition` can change nothing the tail reads.
fn is_plain_condition(condition: &ast::Expr) -> bool {
    condition.syntax().descendants().all(|node| {
        let assigns = ast::BinExpr::cast(node.clone())
            .and_then(|binary| binary.op_kind())
            .is_some_and(|op| matches!(op, ast::BinaryOp::Assignment { .. }));
        !assigns
            && !matches!(
                node.kind(),
                SyntaxKind::MACRO_EXPR
                    | SyntaxKind::MACRO_CALL
                    | SyntaxKind::CLOSURE_EXPR
                    | SyntaxKind::BLOCK_EXPR
                    | SyntaxKind::LET_EXPR
                    | SyntaxKind::AWAIT_EXPR
            )
    }) && !condition
        .syntax()
        .descendants_with_tokens()
        .any(|element| element.kind() == SyntaxKind::MUT_KW)
}

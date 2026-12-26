//! Follow a test helper's argument to the read that could observe its effects.
//! Snapshot local initializers at their statement, before any later hand-off.

mod cloned_receipt;

use super::{EffectStateCarrier, Tok, ident, matching_close, punct, tokenize};
use crate::analysis::classify::reveal::assertion_comparison_operands;
use crate::analysis::rust_index::TestSummary;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, ast,
    ast::{HasArgList, HasName},
};
use std::collections::{BTreeMap, BTreeSet};

/// A name has exactly one role at the current statement, including after shadowing.
enum Binding {
    Receiver,
    OwnerCalled,
    AfterHelper,
    Snapshot,
    MutableAlias(String),
}

#[derive(Default)]
struct Locals(BTreeMap<String, Binding>);

pub(super) fn observers(
    test: &TestSummary,
    carrier: &EffectStateCarrier,
) -> BTreeMap<usize, BTreeSet<String>> {
    let mut found = BTreeMap::<usize, BTreeSet<String>>::new();
    if !test.body.contains(&carrier.owner_name) {
        return found;
    }
    let Some(parsed) = parse_clean_source_file_memoized(&test.body) else {
        return found;
    };
    let Some(stmts) = parsed
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)
        .and_then(|function| function.body()?.stmt_list())
    else {
        return found;
    };
    let mut locals = Locals::default();
    for node in stmts
        .statements()
        .map(|stmt| stmt.syntax().clone())
        .chain(stmts.tail_expr().map(|expr| expr.syntax().clone()))
    {
        let source = node.text().to_string();
        let text = source.trim().trim_end_matches(';');
        // Conditional statements need not run. Nested blocks and macros can
        // reassign a receiver without a top-level assignment. Such a statement
        // ends the binding history rather than lending it to a later call.
        if text.starts_with('#')
            || node.descendants().skip(1).any(|child| {
                ast::BlockExpr::can_cast(child.kind()) || ast::ClosureExpr::can_cast(child.kind())
            })
        {
            locals = Locals::default();
            continue;
        }
        if (text.starts_with("assert_eq!") || text.starts_with("assert_ne!"))
            && let Some(operands) = assertion_comparison_operands(text)
        {
            let [left, right] = operands.map(|operand| locals.observes(&tokenize(operand)));
            if left != right {
                let at = usize::from(node.text_range().start());
                let line = test.start_line + test.body[..at].matches('\n').count();
                found.entry(line).or_default().insert(text.to_owned());
            }
            locals = Locals::default();
            continue;
        }
        if let Some(declaration) = ast::LetStmt::cast(node.clone()) {
            let Some(ast::Pat::IdentPat(pat)) = declaration.pat() else {
                // Destructuring can shadow bindings under several names.
                locals = Locals::default();
                continue;
            };
            let (Some(name), Some(expr)) = (pat.name(), declaration.initializer()) else {
                locals = Locals::default();
                continue;
            };
            if expr
                .syntax()
                .descendants()
                .any(|child| ast::MacroCall::can_cast(child.kind()))
            {
                locals = Locals::default();
                continue;
            }
            let name = name.text().to_string();
            let value = tokenize(&expr.syntax().text().to_string());
            let observed = locals.observes(&value);
            let alias = match value.as_slice() {
                [Tok::Punct('&'), Tok::Ident(m), Tok::Ident(receiver)]
                    if m == "mut" && locals.called(receiver) =>
                {
                    Some(receiver.clone())
                }
                _ => None,
            };
            locals.apply_call(&expr, carrier, test);
            let binding = if let Some(receiver) = alias {
                Some(Binding::MutableAlias(receiver))
            } else if matches!(value.as_slice(), [Tok::Ident(ty), Tok::Punct(':'), Tok::Punct(':'), Tok::Ident(constructor), Tok::Punct('('), ..]
                if ty == &carrier.self_ty && matches!(constructor.as_str(), "new" | "default"))
                || declaration
                    .ty()
                    .is_some_and(|ty| ty.syntax().text().to_string() == carrier.self_ty)
            {
                Some(Binding::Receiver)
            } else {
                observed.then_some(Binding::Snapshot)
            };
            locals.bind(name, binding);
            continue;
        }
        let expr = ast::ExprStmt::cast(node.clone())
            .and_then(|stmt| stmt.expr())
            .or_else(|| ast::Expr::cast(node.clone()));
        match expr {
            Some(ast::Expr::BinExpr(assign))
                if matches!(
                    assign.op_kind(),
                    Some(ast::BinaryOp::Assignment { op: None })
                ) =>
            {
                let Some(name) = assign.lhs().as_ref().and_then(bare_name) else {
                    locals = Locals::default();
                    continue;
                };
                if locals.called(&name)
                    && let Some((line, text)) =
                        cloned_receipt::observation(&assign, &name, &node, carrier, test)
                {
                    found.entry(line).or_default().insert(text);
                }
                let returned = assign.rhs().is_some_and(|value| {
                    locals.called(&name)
                        && arguments(&value, carrier)
                            .iter()
                            .any(|(position, arg, access)| {
                                *arg == name
                                    && *access == Access::Value
                                    && helper_transfer(test, &value, *position, *access, carrier)
                                        .is_some()
                            })
                });
                locals.bind(name, returned.then_some(Binding::AfterHelper));
            }
            Some(expr) if locals.apply_call(&expr, carrier, test) => {}
            _ => locals = Locals::default(),
        }
    }
    found
}

impl Locals {
    fn called(&self, name: &str) -> bool {
        matches!(
            self.0.get(name),
            Some(Binding::OwnerCalled | Binding::AfterHelper)
        )
    }

    fn bind(&mut self, name: String, binding: Option<Binding>) {
        if self.0.remove(&name).is_some() {
            self.0.retain(
                |_, value| !matches!(value, Binding::MutableAlias(owner) if *owner == name),
            );
        }
        if let Some(binding) = binding {
            self.0.insert(name, binding);
        }
    }

    fn observes(&self, tokens: &[Tok]) -> bool {
        let Some(name) = ident(tokens, 0) else {
            return false;
        };
        let direct_read = tokens.len() == 1
            || (punct(tokens, 1, '.') && ident(tokens, 2).is_some() && (tokens.len() == 3
                || punct(tokens, 3, '(') && matching_close(tokens, 3).is_some_and(|end| {
                    let tail = &tokens[end + 1..];
                    tail.is_empty() || matches!(tail, [Tok::Punct('.'), Tok::Ident(method), Tok::Punct('('), Tok::Punct(')')] if method == "unwrap")
                })));
        direct_read
            && matches!(
                self.0.get(name),
                Some(Binding::AfterHelper | Binding::Snapshot)
            )
    }

    fn apply_call(
        &mut self,
        expr: &ast::Expr,
        carrier: &EffectStateCarrier,
        test: &TestSummary,
    ) -> bool {
        if let ast::Expr::MethodCallExpr(call) = expr
            && let Some(method) = call.name_ref()
            && let Some(receiver) = call.receiver().as_ref().and_then(bare_name)
        {
            if method.text() == carrier.owner_name
                && matches!(
                    self.0.get(&receiver),
                    Some(Binding::Receiver | Binding::OwnerCalled | Binding::AfterHelper)
                )
            {
                self.0.insert(receiver, Binding::OwnerCalled);
                return true;
            }
            if carrier.mutating_readers.contains(method.text()) && self.called(&receiver) {
                self.0.insert(receiver, Binding::AfterHelper);
            }
        }
        if !matches!(expr, ast::Expr::CallExpr(_) | ast::Expr::MethodCallExpr(_)) {
            return false;
        }
        for (position, name, access) in arguments(expr, carrier) {
            let receiver = if access == Access::Mutable && self.called(&name) {
                name
            } else if access != Access::Shared
                && let Some(Binding::MutableAlias(owner)) = self.0.get(&name)
            {
                owner.clone()
            } else {
                continue;
            };
            if helper_transfer(test, expr, position, Access::Mutable, carrier).is_some() {
                self.0.insert(receiver, Binding::AfterHelper);
            }
        }
        true
    }
}

fn bare_name(expr: &ast::Expr) -> Option<String> {
    let ast::Expr::PathExpr(path) = expr else {
        return None;
    };
    Some(path.path()?.as_single_name_ref()?.text().to_string())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    Value,
    Shared,
    Mutable,
}

/// An exact argument of the call. Wrapped, shared and mutable values are
/// different: only a mutable borrow can change later reads of that local.
fn arguments(expr: &ast::Expr, carrier: &EffectStateCarrier) -> Vec<(usize, String, Access)> {
    let list = match expr {
        ast::Expr::CallExpr(call) => {
            let Some(target) = call.expr() else {
                return Vec::new();
            };
            let path = tokenize(&target.syntax().text().to_string());
            if let [
                Tok::Ident(ty),
                Tok::Punct(':'),
                Tok::Punct(':'),
                Tok::Ident(method),
            ] = path.as_slice()
                && (ty == &carrier.self_ty || ty == "Self")
                && carrier.non_reader_methods.contains(method)
            {
                return Vec::new();
            }
            call.arg_list()
        }
        ast::Expr::MethodCallExpr(call) => call.arg_list(),
        _ => None,
    };
    list.into_iter()
        .flat_map(|list| list.args())
        .enumerate()
        .filter_map(|(position, arg)| match arg {
            ast::Expr::RefExpr(reference) => Some((
                position,
                bare_name(&reference.expr()?)?,
                if reference.mut_token().is_some() {
                    Access::Mutable
                } else {
                    Access::Shared
                },
            )),
            arg => Some((position, bare_name(&arg)?, Access::Value)),
        })
        .collect()
}

/// A mutable reference grants permission to write; the resolved helper still
/// has to move the owner's written state. Recognize a direct mutating reader,
/// or a write guarded by a read of that state, on this very parameter.
fn helper_transfer(
    test: &TestSummary,
    call: &ast::Expr,
    position: usize,
    access: Access,
    carrier: &EffectStateCarrier,
) -> Option<ast::Expr> {
    let ast::Expr::CallExpr(call) = call else {
        return None;
    };
    let name = call.expr().as_ref().and_then(bare_name)?;
    let file = carrier.index.files().get(&test.file)?;
    let mut definitions = file.functions.iter().filter(|func| func.name == name);
    let helper = definitions.next()?;
    if definitions.next().is_some()
        || !crate::analysis::classify::owner_pin::same_file_free_helper_call_reaches_owner(
            test,
            helper,
            None,
            carrier.index,
            &Default::default(),
        )
    {
        return None;
    }
    let parsed = parse_clean_source_file_memoized(&helper.body)?;
    let function = parsed
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let parameter = function.param_list()?.params().nth(position)?;
    let ast::Pat::IdentPat(pat) = parameter.pat()? else {
        return None;
    };
    let name = pat.name()?;
    let ty = parameter.ty()?;
    let body = function.body()?;
    let stmts = body.stmt_list()?;
    if body
        .syntax()
        .descendants()
        .any(|node| ast::Attr::can_cast(node.kind()))
    {
        return None;
    }
    let mut statements = stmts.statements();
    let first = statements.next();
    if statements.next().is_some() {
        return None;
    }
    let tail = stmts.tail_expr();
    let action = match (access, ty) {
        (Access::Mutable, ast::Type::RefType(ty))
            if ty.mut_token().is_some()
                && ty
                    .ty()
                    .is_some_and(|ty| ty.syntax().text().to_string() == carrier.self_ty) =>
        {
            match (first, tail) {
                (Some(ast::Stmt::ExprStmt(stmt)), None) => stmt.expr(),
                (None, expr) => expr,
                _ => None,
            }
        }
        (Access::Value, ty)
            if ty.syntax().text().to_string() == carrier.self_ty
                && tail.as_ref().and_then(bare_name).as_deref() == Some(name.text()) =>
        {
            match first {
                Some(ast::Stmt::ExprStmt(stmt)) => stmt.expr(),
                _ => None,
            }
        }
        _ => None,
    };
    state_transfer(&action?, name.text(), carrier)
}

fn receiver_method(expr: &ast::Expr, receiver: &str) -> Option<String> {
    let ast::Expr::MethodCallExpr(method) = expr else {
        return None;
    };
    if method.receiver().as_ref().and_then(bare_name).as_deref() != Some(receiver)
        || !method
            .arg_list()?
            .args()
            .all(|arg| matches!(arg, ast::Expr::Literal(_)) || bare_name(&arg).is_some())
    {
        return None;
    }
    Some(method.name_ref()?.text().to_string())
}

fn receiver_field(expr: &ast::Expr, receiver: &str) -> Option<String> {
    let ast::Expr::FieldExpr(field) = expr else {
        return None;
    };
    if field.expr().as_ref().and_then(bare_name).as_deref() != Some(receiver) {
        return None;
    }
    Some(field.name_ref()?.text().to_string())
}

fn state_transfer(
    expr: &ast::Expr,
    receiver: &str,
    carrier: &EffectStateCarrier,
) -> Option<ast::Expr> {
    if let Some(method) = receiver_method(expr, receiver) {
        return carrier
            .mutating_readers
            .contains(&method)
            .then(|| expr.clone());
    }
    let ast::Expr::IfExpr(branch) = expr else {
        return None;
    };
    let (Some(condition), Some(action)) = (
        branch.condition(),
        branch.then_branch().and_then(|b| b.stmt_list()),
    ) else {
        return None;
    };
    // A guarded text match inside an early return, an unreachable branch,
    // or a disabled statement cannot establish an executed write.
    if branch.else_branch().is_some()
        || !(receiver_method(&condition, receiver)
            .is_some_and(|m| carrier.reader_methods.contains(&m))
            || receiver_field(&condition, receiver)
                .is_some_and(|f| carrier.written_fields.contains(&f)))
    {
        return None;
    }
    let mut inner = action.statements();
    let write = match (inner.next(), inner.next(), action.tail_expr()) {
        (Some(ast::Stmt::ExprStmt(stmt)), None, None) => stmt.expr(),
        (None, None, tail) => tail,
        _ => None,
    };
    let write = write?;
    let transfers = match &write {
        ast::Expr::BinExpr(assign)
            if matches!(assign.op_kind(), Some(ast::BinaryOp::Assignment { .. })) =>
        {
            assign
                .lhs()
                .as_ref()
                .and_then(|lhs| receiver_field(lhs, receiver))
                .is_some()
                && assign.rhs().is_some_and(|rhs| {
                    matches!(rhs, ast::Expr::Literal(_)) || bare_name(&rhs).is_some()
                })
        }
        expr => receiver_method(expr, receiver)
            .is_some_and(|m| m == carrier.owner_name || carrier.mutating_readers.contains(&m)),
    };
    transfers.then_some(write)
}

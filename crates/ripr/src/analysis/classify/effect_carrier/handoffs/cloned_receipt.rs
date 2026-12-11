//! A cloned receiver can acquire a different scalar in a by-value helper.
//! Follow that scalar into the record compared immediately after the rebind.

use super::{
    Access, EffectStateCarrier, TestSummary, Tok, bare_name, helper_transfer, receiver_field,
    receiver_method, tokenize,
};
use crate::analysis::classify::{owner_pin, reveal::assertion_comparison_operands};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxNode, ast,
    ast::{HasArgList, HasAttrs, HasName},
};

pub(super) fn observation(
    assign: &ast::BinExpr,
    receiver: &str,
    statement: &SyntaxNode,
    carrier: &EffectStateCarrier,
    test: &TestSummary,
) -> Option<(usize, String)> {
    let rhs = assign.rhs()?;
    let ast::Expr::CallExpr(helper) = &rhs else {
        return None;
    };
    let mut args = helper.arg_list()?.args();
    let ast::Expr::MethodCallExpr(clone) = args.next()? else {
        return None;
    };
    if args.next().is_some()
        || clone.name_ref()?.text() != "clone"
        || clone.arg_list()?.args().next().is_some()
        || clone.receiver().as_ref().and_then(bare_name).as_deref() != Some(receiver)
    {
        return None;
    }
    let ast::Expr::MethodCallExpr(write) = helper_transfer(test, &rhs, 0, Access::Value, carrier)?
    else {
        return None;
    };
    let mut amounts = write.arg_list()?.args();
    let increase = integer(&amounts.next()?)?;
    if write.name_ref()?.text() != carrier.owner_name
        || increase == 0
        || amounts.next().is_some()
        || !*carrier
            .derived_scalar_clone
            .get_or_init(|| owner_pin::derives_scalar_clone(&carrier.self_ty, carrier.index))
        || owner_pin::targeted_type_name_is_unresolved(test, carrier.index, &carrier.self_ty)
        || owner_pin::test_module_shadows_type(
            test,
            &carrier.index.files().get(&test.file)?.source,
            &carrier.self_ty,
            None,
            carrier.index,
        )
    {
        return None;
    }
    let capture = ast::LetStmt::cast(statement.next_sibling()?)?;
    let ast::Pat::IdentPat(local) = capture.pat()? else {
        return None;
    };
    let ast::Expr::MethodCallExpr(read) = capture.initializer()? else {
        return None;
    };
    if capture.attrs().next().is_some()
        || local.mut_token().is_some()
        || read.receiver().as_ref().and_then(bare_name).as_deref() != Some(receiver)
        || !read.arg_list()?.args().all(|a| integer(&a) == Some(0))
    {
        return None;
    }
    let assertion = capture.syntax().next_sibling()?;
    let text = assertion.text().to_string();
    let text = text.trim().trim_end_matches(';');
    if !text.starts_with("assert_eq!") {
        return None;
    }
    let [left, right] = assertion_comparison_operands(text)?;
    let name = local.name()?;
    let expected = if left.trim() == name.text() {
        right
    } else if right.trim() == name.text() {
        left
    } else {
        return None;
    };
    let tokens = tokenize(expected);
    let [
        Tok::Ident(record),
        Tok::Punct('{'),
        Tok::Ident(field),
        Tok::Punct(':'),
        Tok::Ident(value),
        Tok::Punct('}'),
    ] = tokens.as_slice()
    else {
        return None;
    };
    let opening = starting_amount(statement, receiver, carrier)?;
    let written = updated_field(carrier)?;
    let field_types = super::super::self_type_field_types(&carrier.self_ty, carrier.index)?;
    let max = crate::analysis::classify::helper_transfer::integer_max(field_types.get(&written)?)?;
    let changed = opening.checked_add(increase)?;
    if changed > max
        || changed != value.parse::<u128>().ok()?
        || !guard_changes(carrier, &write, &written, opening, max)?
        || !returns_field(carrier, read.name_ref()?.text(), &written, record, field)
        || !owner_pin::derived_fields_compare_by_value(record, carrier.index)
    {
        return None;
    }

    let at = usize::from(assertion.text_range().start());
    Some((
        test.start_line + test.body[..at].matches('\n').count(),
        text.to_owned(),
    ))
}

fn integer(expr: &ast::Expr) -> Option<u128> {
    let ast::Expr::Literal(literal) = expr else {
        return None;
    };
    let ast::LiteralKind::IntNumber(n) = literal.kind() else {
        return None;
    };
    n.value().ok()
}

/// Establish the opening scalar and the flag's default false value from two
/// adjacent statements, before the cloned value is handed to the helper.
fn starting_amount(
    statement: &SyntaxNode,
    receiver: &str,
    carrier: &EffectStateCarrier,
) -> Option<u128> {
    let call = ast::ExprStmt::cast(statement.prev_sibling()?)?;
    let ast::Expr::MethodCallExpr(owner) = call.expr()? else {
        return None;
    };
    if owner.name_ref()?.text() != carrier.owner_name
        || owner.receiver().as_ref().and_then(bare_name).as_deref() != Some(receiver)
    {
        return None;
    }
    let args = owner.arg_list()?;
    let mut args = args.args();
    let opening = integer(&args.next()?)?;
    if args.next().is_some() {
        return None;
    }
    let init = ast::LetStmt::cast(call.syntax().prev_sibling()?)?;
    let ast::Pat::IdentPat(pat) = init.pat()? else {
        return None;
    };
    let ast::Expr::CallExpr(ctor) = init.initializer()? else {
        return None;
    };
    let ast::Expr::PathExpr(target) = ctor.expr()? else {
        return None;
    };
    let path = target.path()?;
    if pat.name()?.text() != receiver
        || init.attrs().next().is_some()
        || path.segment()?.name_ref()?.text() != "default"
        || path.qualifier()?.as_single_name_ref()?.text() != carrier.self_ty
        || ctor.arg_list()?.args().next().is_some()
    {
        return None;
    }
    Some(opening)
}

/// Only the guarded call can perform the second update. Prove the deleted
/// refresh flips that guard at the actual opening quantity.
fn guard_changes(
    carrier: &EffectStateCarrier,
    write: &ast::MethodCallExpr,
    stock: &str,
    opening: u128,
    max: u128,
) -> Option<bool> {
    let condition = write
        .syntax()
        .ancestors()
        .find_map(ast::IfExpr::cast)?
        .condition()?;
    let ast::Expr::MethodCallExpr(read) = condition else {
        return None;
    };
    if read.arg_list()?.args().next().is_some() {
        return None;
    }
    let getter = method(carrier, read.name_ref()?.text())?
        .body()?
        .stmt_list()?;
    if getter.statements().next().is_some() {
        return None;
    }
    let flag = receiver_field(&getter.tail_expr()?, "self")?;
    let refresh = method(carrier, &carrier.callee_name)?.body()?.stmt_list()?;
    let mut stmts = refresh
        .statements()
        .map(statement_expr)
        .chain(refresh.tail_expr().map(Some));
    let ast::Expr::BinExpr(set) = stmts.next()?? else {
        return None;
    };
    if stmts.next().is_some()
        || set.op_kind()? != (ast::BinaryOp::Assignment { op: None })
        || receiver_field(&set.lhs()?, "self")? != flag
    {
        return None;
    }
    let ast::Expr::BinExpr(compare) = set.rhs()? else {
        return None;
    };
    if receiver_field(&compare.lhs()?, "self")? != stock {
        return None;
    }
    let threshold = integer(&compare.rhs()?)?;
    if threshold > max {
        return None;
    }
    let ast::BinaryOp::CmpOp(op) = compare.op_kind()? else {
        return None;
    };
    Some(match op {
        ast::CmpOp::Eq { negated } => (opening == threshold) != negated,
        ast::CmpOp::Ord {
            ordering: ast::Ordering::Less,
            strict,
        } => opening < threshold || !strict && opening == threshold,
        ast::CmpOp::Ord {
            ordering: ast::Ordering::Greater,
            strict,
        } => opening > threshold || !strict && opening == threshold,
    })
}

fn method(carrier: &EffectStateCarrier, name: &str) -> Option<ast::Fn> {
    if !carrier.non_reader_methods.contains(name) && !carrier.reader_methods.contains(name) {
        return None;
    }
    let mut found = carrier
        .index
        .functions()
        .iter()
        .filter(|f| f.name == name && f.item.has_self_param);
    let definition = found.next()?;
    if found.next().is_some() {
        return None;
    }
    let parsed = parse_clean_source_file_memoized(&definition.body)?;
    let function = parsed
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    (!function
        .syntax()
        .descendants()
        .any(|n| ast::Attr::can_cast(n.kind())))
    .then_some(function)
}

fn statement_expr(statement: ast::Stmt) -> Option<ast::Expr> {
    let ast::Stmt::ExprStmt(statement) = statement else {
        return None;
    };
    statement.expr()
}

fn amount_parameter(method: &ast::Fn) -> Option<String> {
    let mut parameters = method.param_list()?.params();
    let ast::Pat::IdentPat(amount) = parameters.next()?.pat()? else {
        return None;
    };
    if parameters.next().is_some() {
        return None;
    }
    Some(amount.name()?.text().to_string())
}

fn arithmetic_field(expr: &ast::Expr, amount: &str, allow_sub: bool) -> Option<String> {
    let ast::Expr::BinExpr(assign) = expr else {
        return None;
    };
    if !matches!(assign.op_kind()?, ast::BinaryOp::Assignment { op: Some(op) } if op == ast::ArithOp::Add || allow_sub && op == ast::ArithOp::Sub)
        || assign.rhs().as_ref().and_then(bare_name).as_deref() != Some(amount)
    {
        return None;
    }
    receiver_field(&assign.lhs()?, "self")
}

/// The helper calls the owner with a nonzero amount. Require an unconditional
/// scalar adjustment by that parameter followed only by the bounded refresh.
fn updated_field(carrier: &EffectStateCarrier) -> Option<String> {
    let owner = method(carrier, &carrier.owner_name)?;
    let amount = amount_parameter(&owner)?;
    let block = owner.body()?.stmt_list()?;
    let mut exprs = block
        .statements()
        .map(statement_expr)
        .chain(block.tail_expr().map(Some));
    let field = arithmetic_field(&exprs.next()??, &amount, false)?;
    let refresh = exprs.next()??;
    if receiver_method(&refresh, "self").as_deref() != Some(&carrier.callee_name)
        || exprs.next().is_some()
        || carrier.written_fields.contains(&field)
    {
        return None;
    }
    Some(field)
}

/// The getter may offset the same field by its scalar argument before returning
/// it. A record containing a constant or another field does not observe it.
fn returns_field(
    carrier: &EffectStateCarrier,
    name: &str,
    source: &str,
    record: &str,
    field: &str,
) -> bool {
    let Some(getter) = method(carrier, name) else {
        return false;
    };
    let Some(block) = getter.body().and_then(|body| body.stmt_list()) else {
        return false;
    };
    let mut statements = block.statements();
    if let Some(statement) = statements.next() {
        let Some(amount) = amount_parameter(&getter) else {
            return false;
        };
        if statement_expr(statement)
            .and_then(|expr| arithmetic_field(&expr, &amount, true))
            .as_deref()
            != Some(source)
            || statements.next().is_some()
        {
            return false;
        }
    }
    let Some(ast::Expr::RecordExpr(result)) = block.tail_expr() else {
        return false;
    };
    let Some(fields) = result.record_expr_field_list() else {
        return false;
    };
    let mut members = fields.fields();
    let Some(member) = members.next() else {
        return false;
    };
    fields.spread().is_none()
        && members.next().is_none()
        && result
            .path()
            .and_then(|p| p.as_single_name_ref())
            .is_some_and(|p| p.text() == record)
        && member.name_ref().is_some_and(|n| n.text() == field)
        && member
            .expr()
            .and_then(|expr| receiver_field(&expr, "self"))
            .as_deref()
            == Some(source)
}

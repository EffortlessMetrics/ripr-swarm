//! RIPR-SPEC-0360 loop accumulators (#6485): `for w in items { sum += w; }`
//! over a zero-initialized local that the owner returns as its tail.
//!
//! One reader serves the probe (the update is a `return_value` change) and
//! the owner pin (the update reaches the return and the pinned call must walk
//! the iterated parameter). Everything outside the one shape returns `None`
//! and keeps the update's existing `static_unknown`.

use ra_ap_syntax::{
    AstNode, AstToken, SyntaxKind, SyntaxToken,
    ast::{self, HasArgList, HasGenericArgs, HasLoopBody, HasName, RangeItem},
};

/// The accumulator update an owner returns through its tail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LoopAccumulator {
    /// The local the loop adds into and the owner returns.
    pub(crate) local: String,
    /// Zero-based position of the slice-like parameter the loop walks,
    /// counted over the owner's non-`self` parameters.
    pub(crate) walked_position: usize,
    /// The update's term when it is a call of a same-file function on the
    /// loop variable (`double(*x).await * 1`); `None` for a plain term.
    pub(crate) term: Option<CallTerm>,
}

/// RIPR-SPEC-0360 call-in-term: `acc += callee(*x)[.await] [op literal]`.
/// The call's value is read by evaluating the callee, never assumed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CallTerm {
    /// The called function's bare name.
    pub(crate) callee: String,
    /// The update subtracts the term (`-=`, or `acc = acc - term`).
    pub(crate) subtracts: bool,
    /// An operator (`+ - * / %`) and integer literal applied to the call's
    /// value: the `* 1` in `double(*x).await * 1`.
    pub(crate) scale: Option<(char, i128)>,
}

/// The accumulator `update` belongs to, or `None` when any fact is missing.
///
/// The owner is `fn f(.., items: &[T], ..) -> N { let mut acc = 0; for x in
/// items { acc += <term>; } acc }` with nothing else in it: the update is the
/// loop body's only statement, `acc` appears only in its `let`, the update
/// and the tail, and the body holds no other loop, exit, macro, closure or
/// `unsafe`. `<term>` is the loop variable, `*variable` or an integer literal. `acc op= term`
/// and `acc = acc op term` with `op` in `+`, `-` both qualify. Starting from
/// zero, a pinned nonzero result separates `+`/`-`, `*`, `/`, `%`, `&` and
/// statement deletion, because each of those produces the opposite sign or
/// zero.
pub(crate) fn loop_accumulator(
    function: &ast::Fn,
    update: &ast::BinExpr,
) -> Option<LoopAccumulator> {
    if function.unsafe_token().is_some() {
        return None;
    }
    let (local, term) = updated_local(update)?;
    let statement = ast::ExprStmt::cast(update.syntax().parent()?)?;
    let loop_block = ast::StmtList::cast(statement.syntax().parent()?)?;
    let for_expr = ast::ForExpr::cast(loop_block.syntax().parent()?.parent()?)?;
    // The update is the loop body's only statement.
    if loop_block.statements().count() != 1 || loop_block.tail_expr().is_some() {
        return None;
    }
    let body = function.body()?;
    let stmts = body.stmt_list()?;
    // The body is exactly `let mut acc = 0; for .. { update } acc`, in that
    // order, so nothing can shadow the walked parameter or run before the
    // initialization.
    let statements: Vec<ast::Stmt> = stmts.statements().collect();
    let [
        ast::Stmt::LetStmt(initialization),
        ast::Stmt::ExprStmt(loop_statement),
    ] = statements.as_slice()
    else {
        return None;
    };
    if loop_statement.expr().as_ref().map(AstNode::syntax) != Some(for_expr.syntax())
        || !declares_zero(initialization, &local)
    {
        return None;
    }
    let loop_variable = loop_variable(&for_expr)?;
    let walked = walked_parameter(&for_expr)?;
    if walked == local || walked == loop_variable || loop_variable == local {
        return None;
    }
    let subtracts = accumulator_update_subtracts(update)?;
    let method_chain = builtin_method_chain_term(&term, &loop_variable);
    // A plain term, a whitelisted method chain on the loop variable, or a call
    // of one other function on the loop variable.
    let (call_term, awaited) = if is_plain_term(&term, &loop_variable) || method_chain {
        (None, false)
    } else {
        let (call, awaited) = call_term(&term, &loop_variable, subtracts)?;
        if [&local, &walked].contains(&&call.callee)
            || call.callee == loop_variable
            || Some(call.callee.as_str())
                == function
                    .name()
                    .map(|name| name.text().to_string())
                    .as_deref()
        {
            return None;
        }
        (Some(call), awaited)
    };
    if function.async_token().is_some() && call_term.is_none() {
        return None;
    }
    let position = function.param_list()?.params().position(|param| {
        if method_chain {
            parameter_is_str_lines_slice_named(&param, &walked)
        } else {
            parameter_is_integer_slice_named(&param, &walked)
        }
    })?;
    // The owner returns the local as its whole tail.
    let tail = stmts.tail_expr()?;
    if path_ident(&tail).as_deref() != Some(local.as_str()) {
        return None;
    }
    // The shape allows nothing else: no exit, second loop, macro, closure
    // or block that could skip or repeat the update.
    let mut awaits = 0usize;
    for node in function.syntax().descendants() {
        if node.kind() == SyntaxKind::AWAIT_EXPR {
            awaits += 1;
        }
        if matches!(
            node.kind(),
            SyntaxKind::RETURN_EXPR
                | SyntaxKind::BREAK_EXPR
                | SyntaxKind::CONTINUE_EXPR
                | SyntaxKind::TRY_EXPR
                | SyntaxKind::MACRO_CALL
                | SyntaxKind::CLOSURE_EXPR
                | SyntaxKind::LOOP_EXPR
                | SyntaxKind::WHILE_EXPR
                | SyntaxKind::IF_EXPR
                | SyntaxKind::MATCH_EXPR
        ) {
            return None;
        }
        if node.kind() == SyntaxKind::FOR_EXPR && node != *for_expr.syntax() {
            return None;
        }
        if node.kind() == SyntaxKind::BLOCK_EXPR
            && node.parent().map(|parent| parent.kind()) != Some(SyntaxKind::FN)
            && node.parent().map(|parent| parent.kind()) != Some(SyntaxKind::FOR_EXPR)
        {
            return None;
        }
    }
    // The callee is named once, as the call target: a parameter or binding of
    // the same name (`one: fn(u32) -> u32`) would shadow the function ripr
    // evaluates.
    if let Some(call) = &call_term {
        let named = function
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| token.kind() == SyntaxKind::IDENT && token.text() == call.callee)
            .count();
        if named != 1 {
            return None;
        }
    }
    // The one `.await`, if any, is the call term's own.
    if awaits != usize::from(awaited) {
        return None;
    }
    // `acc` is named only by its `let`, the update and the tail.
    let named = function
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| {
            token.kind() == SyntaxKind::IDENT
                && token.text() == local
                && !token_is_method_name_ref(token)
        })
        .count();
    let expected = if update.op_token().is_some_and(|op| op.text() == "=") {
        4
    } else {
        3
    };
    if named != expected {
        return None;
    }
    // The walked parameter is named by its declaration and the loop only.
    let walked_names = function
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == SyntaxKind::IDENT && token.text() == walked)
        .count();
    if walked_names != 2 {
        return None;
    }
    Some(LoopAccumulator {
        local,
        walked_position: position,
        term: call_term,
    })
}

/// The accumulator update on `changed_line` of `body` (the owner's source,
/// the line counted from the `fn` line), when the owner has the
/// RIPR-SPEC-0360 shape.
pub(crate) fn loop_accumulator_at(body: &str, changed_line: usize) -> Option<LoopAccumulator> {
    let parse = super::parse_clean_source_file(body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    function
        .syntax()
        .descendants()
        .filter_map(ast::BinExpr::cast)
        .find(|bin_expr| {
            let start = usize::from(bin_expr.syntax().text_range().start());
            body.get(..start)
                .is_some_and(|before| before.matches('\n').count() == changed_line)
        })
        .and_then(|bin_expr| loop_accumulator(&function, &bin_expr))
}

/// The bare local an update adds to or subtracts from, when its right side is
/// a call-free term that does not mention that local.
fn updated_local(update: &ast::BinExpr) -> Option<(String, ast::Expr)> {
    let local = path_ident(&update.lhs()?)?;
    let op = update.op_token()?;
    let term = match op.text() {
        "+=" | "-=" => update.rhs()?,
        "=" => {
            let inner = ast::BinExpr::cast(update.rhs()?.syntax().clone())?;
            if !matches!(inner.op_token()?.text(), "+" | "-")
                || path_ident(&inner.lhs()?).as_deref() != Some(local.as_str())
            {
                return None;
            }
            inner.rhs()?
        }
        _ => return None,
    };
    if term.syntax().text().contains_char('\n') {
        return None;
    }
    Some((local, term))
}

/// A term whose arithmetic is built in: the loop variable, `*variable` or an
/// integer literal. The elements are a built-in integer type, so `acc op=
/// term` is the primitive operator; a field, a second parameter or any other
/// name could carry a user `AddAssign`/`SubAssign` impl, and an operator
/// inside the term has mutants (`x * 2` to `x + 2`) a pin of the total does
/// not separate.
fn is_plain_term(term: &ast::Expr, loop_variable: &str) -> bool {
    match term {
        ast::Expr::PathExpr(_) => path_ident(term).as_deref() == Some(loop_variable),
        ast::Expr::Literal(literal) => matches!(literal.kind(), ast::LiteralKind::IntNumber(_)),
        ast::Expr::PrefixExpr(prefix) => {
            prefix.op_token().is_some_and(|op| op.text() == "*")
                && prefix
                    .expr()
                    .is_some_and(|inner| path_ident(&inner).as_deref() == Some(loop_variable))
        }
        _ => false,
    }
}

/// A built-in method chain on the loop binding whose value is fixed by the
/// element alone: `line.split_whitespace().count()`. User methods (`w.weight`)
/// could carry a custom `AddAssign`, and operators inside the term have
/// mutants a total pin does not separate.
fn builtin_method_chain_term(term: &ast::Expr, loop_variable: &str) -> bool {
    let ast::Expr::MethodCallExpr(count_call) = term else {
        return false;
    };
    if count_call
        .name_ref()
        .is_none_or(|name| name.text() != "count")
        || count_call
            .arg_list()
            .is_some_and(|args| args.args().next().is_some())
    {
        return false;
    }
    let Some(ast::Expr::MethodCallExpr(split_call)) = count_call.receiver() else {
        return false;
    };
    if split_call
        .name_ref()
        .is_none_or(|name| name.text() != "split_whitespace")
        || split_call
            .arg_list()
            .is_some_and(|args| args.args().next().is_some())
    {
        return false;
    }
    let Some(receiver) = split_call.receiver() else {
        return false;
    };
    path_ident(&receiver).as_deref() == Some(loop_variable)
}

/// `callee(*x)`, `callee(x)`, either followed by `.await`, and optionally
/// one `+ - * / %` with an integer literal on its right. Returns the term and
/// whether it awaits. The call is to one bare same-file name; a path, method
/// or macro could resolve to something ripr cannot read.
fn call_term(term: &ast::Expr, loop_variable: &str, subtracts: bool) -> Option<(CallTerm, bool)> {
    let (call_part, scale) = match term {
        ast::Expr::BinExpr(bin) => {
            let op = bin.op_token()?;
            let operator = match op.text() {
                "+" => '+',
                "-" => '-',
                "*" => '*',
                "/" => '/',
                "%" => '%',
                _ => return None,
            };
            let ast::Expr::Literal(literal) = bin.rhs()? else {
                return None;
            };
            let ast::LiteralKind::IntNumber(number) = literal.kind() else {
                return None;
            };
            // Decimal only: a prefixed literal is not read.
            let text = number.text().replace('_', "");
            let end = text
                .find(|ch: char| !ch.is_ascii_digit())
                .unwrap_or(text.len());
            if text.starts_with("0x") || text.starts_with("0b") || text.starts_with("0o") {
                return None;
            }
            let digits = text[..end].to_string();
            (bin.lhs()?, Some((operator, digits.parse::<i128>().ok()?)))
        }
        other => (other.clone(), None),
    };
    let (call, awaited) = match call_part {
        ast::Expr::AwaitExpr(awaited) => match awaited.expr()? {
            ast::Expr::CallExpr(call) => (call, true),
            _ => return None,
        },
        ast::Expr::CallExpr(call) => (call, false),
        _ => return None,
    };
    let callee = path_ident(&call.expr()?)?;
    let mut arguments = call.arg_list()?.args();
    let argument = arguments.next()?;
    if arguments.next().is_some() {
        return None;
    }
    // `callee(x)` (a `for &x` walk) or `callee(*x)`; the callee's parameter is
    // a built-in integer, so either spelling passes the element by value.
    match &argument {
        ast::Expr::PathExpr(_) => {
            if path_ident(&argument).as_deref() != Some(loop_variable) {
                return None;
            }
        }
        ast::Expr::PrefixExpr(prefix)
            if prefix.op_token().is_some_and(|op| op.text() == "*")
                && prefix
                    .expr()
                    .is_some_and(|inner| path_ident(&inner).as_deref() == Some(loop_variable)) => {}
        _ => return None,
    }
    Some((
        CallTerm {
            callee,
            subtracts,
            scale,
        },
        awaited,
    ))
}

/// The name the loop binds to each element: `w` or `&w`.
fn loop_variable(for_expr: &ast::ForExpr) -> Option<String> {
    let pattern = for_expr.pat()?;
    let ident = match pattern {
        ast::Pat::IdentPat(ident) => ident,
        ast::Pat::RefPat(reference) => match reference.pat()? {
            ast::Pat::IdentPat(ident) => ident,
            _ => return None,
        },
        _ => return None,
    };
    if ident.at_token().is_some() || ident.ref_token().is_some() || ident.mut_token().is_some() {
        return None;
    }
    Some(ident.name()?.text().to_string())
}

fn path_ident(expr: &ast::Expr) -> Option<String> {
    let ast::Expr::PathExpr(path) = expr else {
        return None;
    };
    let path = path.path()?;
    if path.qualifier().is_some() {
        return None;
    }
    Some(path.segment()?.name_ref()?.text().to_string())
}

fn token_is_method_name_ref(token: &SyntaxToken) -> bool {
    let Some(name_ref) = token
        .parent()
        .filter(|parent| parent.kind() == SyntaxKind::NAME_REF)
    else {
        return false;
    };
    name_ref
        .parent()
        .and_then(ast::MethodCallExpr::cast)
        .is_some_and(|call| {
            call.name_ref()
                .is_some_and(|method| method.syntax().text_range() == name_ref.text_range())
        })
}

/// The parameter name `for _ in items` / `items.iter()` walks.
fn walked_parameter(for_expr: &ast::ForExpr) -> Option<String> {
    let iterable = for_expr.iterable()?;
    if let Some(name) = path_ident(&iterable) {
        return Some(name);
    }
    let ast::Expr::MethodCallExpr(call) = iterable else {
        return None;
    };
    if call.name_ref()?.text() != "iter" || call.arg_list()?.args().next().is_some() {
        return None;
    }
    path_ident(&call.receiver()?)
}

/// `lines: &[&str]` (or `&mut [&str]`) walked by `for line in lines`.
fn parameter_is_str_lines_slice_named(param: &ast::Param, name: &str) -> bool {
    let Some(ast::Pat::IdentPat(pattern)) = param.pat() else {
        return false;
    };
    if pattern.name().is_none_or(|ident| ident.text() != name) {
        return false;
    }
    let Some(ty) = param.ty() else {
        return false;
    };
    // Read the reference and its `mut` from the syntax tree: flattened type
    // text would let a by-value user type spelled `mutVec<&str>` pass.
    let walked = match ty {
        ast::Type::RefType(reference) => reference.ty(),
        by_value => Some(by_value),
    };
    let element = match walked {
        Some(ast::Type::SliceType(slice)) => slice.ty(),
        Some(ast::Type::PathType(path)) => vec_element(&path),
        _ => None,
    };
    element.is_some_and(|element| type_spelling_without_lifetimes(&element) == "&str")
}

/// The element type of an unqualified `Vec<T>`.
fn vec_element(path: &ast::PathType) -> Option<ast::Type> {
    let path = path.path()?;
    if path.qualifier().is_some() {
        return None;
    }
    let segment = path.segment()?;
    if segment.name_ref()?.text() != "Vec" {
        return None;
    }
    let mut args = segment.generic_arg_list()?.generic_args();
    let (Some(ast::GenericArg::TypeArg(arg)), None) = (args.next(), args.next()) else {
        return None;
    };
    arg.ty()
}

fn type_spelling_without_lifetimes(ty: &ast::Type) -> String {
    let mut spelling = String::new();
    for token in ty
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
    {
        if token.kind() == SyntaxKind::LIFETIME_IDENT {
            continue;
        }
        spelling.push_str(token.text());
    }
    spelling.chars().filter(|ch| !ch.is_whitespace()).collect()
}

fn parameter_is_integer_slice_named(param: &ast::Param, name: &str) -> bool {
    let Some(ast::Pat::IdentPat(pattern)) = param.pat() else {
        return false;
    };
    if pattern.name().is_none_or(|ident| ident.text() != name) {
        return false;
    }
    let Some(ty) = param.ty() else {
        return false;
    };
    let ty: String = ty
        .syntax()
        .text()
        .to_string()
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    let ty = ty.trim_start_matches('&');
    let ty = ty.strip_prefix("mut").unwrap_or(ty);
    let element = ty
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .or_else(|| {
            ty.strip_prefix("Vec<")
                .and_then(|rest| rest.strip_suffix('>'))
        });
    element.is_some_and(|element| {
        matches!(
            element,
            "i8" | "i16"
                | "i32"
                | "i64"
                | "i128"
                | "isize"
                | "u8"
                | "u16"
                | "u32"
                | "u64"
                | "u128"
                | "usize"
        )
    })
}

/// `let mut <local> = 0;` (an integer zero, optionally suffixed, with no type
/// annotation).
fn declares_zero(let_stmt: &ast::LetStmt, local: &str) -> bool {
    let Some(ast::Pat::IdentPat(pattern)) = let_stmt.pat() else {
        return false;
    };
    if pattern.mut_token().is_none()
        || pattern.name().is_none_or(|name| name.text() != local)
        || let_stmt.ty().is_some()
        || let_stmt.let_else().is_some()
    {
        return false;
    }
    let Some(ast::Expr::Literal(literal)) = let_stmt.initializer() else {
        return false;
    };
    let text: String = literal
        .syntax()
        .text()
        .to_string()
        .chars()
        .filter(|ch| *ch != '_')
        .collect();
    text.strip_prefix('0').is_some_and(|suffix| {
        matches!(
            suffix,
            "" | "u8"
                | "u16"
                | "u32"
                | "u64"
                | "u128"
                | "usize"
                | "i8"
                | "i16"
                | "i32"
                | "i64"
                | "i128"
                | "isize"
        )
    })
}

/// RIPR-SPEC-0370: a `for i in 1..n { acc += i; }` accumulator whose iterable
/// is a range with literal or single-use parameter bounds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RangeBoundUpdate {
    LoopVariable,
    Constant(i128),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LoopRangeBound {
    pub(crate) local: String,
    pub(crate) walked_position: usize,
    pub(crate) subtracts: bool,
    pub(crate) parameter: String,
    pub(crate) update: RangeBoundUpdate,
}

/// Folded range walk for one pinned argument.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RangeFold {
    pub(crate) trip_count: usize,
    pub(crate) fold: i128,
}

const BUILTIN_INTEGER_SUFFIXES: [&str; 12] = [
    "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize",
];

/// A decimal integer literal with an optional sign, digit separators and a
/// built-in integer suffix. Rejects non-decimal bases and trailing tokens.
pub(crate) fn integer_literal_value(text: &str) -> Option<i128> {
    let text = text.trim();
    let (negative, text) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let first = text.chars().next()?;
    if !first.is_ascii_digit() {
        return None;
    }
    let compact: String = text.chars().filter(|ch| *ch != '_').collect();
    if compact.starts_with("0x")
        || compact.starts_with("0b")
        || compact.starts_with("0o")
        || compact.starts_with("0X")
        || compact.starts_with("0B")
        || compact.starts_with("0O")
    {
        return None;
    }
    let end = compact
        .find(|ch: char| !ch.is_ascii_digit())
        .unwrap_or(compact.len());
    if end == 0 {
        return None;
    }
    let digits = &compact[..end];
    let rest = &compact[end..];
    if !rest.is_empty() && !BUILTIN_INTEGER_SUFFIXES.contains(&rest) {
        return None;
    }
    if negative && rest.starts_with('u') {
        return None;
    }
    let value = digits.parse::<i128>().ok()?;
    Some(if negative { -value } else { value })
}

/// Whether a seam expression is the iterable range of a counted `for` loop
/// header (RIPR-SPEC-0370). Method chains and call sites are excluded.
pub(crate) fn is_loop_header_range_probe_expression(expression: &str) -> bool {
    let text = expression.trim();
    let Some(pos) = text.find("..") else {
        return false;
    };
    if text.contains('(') {
        return false;
    }
    if text[..pos].contains('.') {
        return false;
    }
    let after = text[pos + 2..]
        .strip_prefix('=')
        .unwrap_or(&text[pos + 2..]);
    !after.contains('.')
}

/// The range-bound owner on `changed_line` when the owner has the shape.
pub(crate) fn loop_range_bound_at(body: &str, changed_line: usize) -> Option<LoopRangeBound> {
    let parse = super::parse_clean_source_file(body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    function
        .syntax()
        .descendants()
        .filter_map(ast::ForExpr::cast)
        .find(|for_expr| {
            let start = usize::from(for_expr.syntax().text_range().start());
            body.get(..start)
                .is_some_and(|before| before.matches('\n').count() == changed_line)
        })
        .and_then(|for_expr| loop_range_bound(&function, &for_expr))
}

/// The accumulator update `for_expr` belongs to when its iterable is an
/// integer range, or `None` when any fact is missing.
pub(crate) fn loop_range_bound(
    function: &ast::Fn,
    for_expr: &ast::ForExpr,
) -> Option<LoopRangeBound> {
    if function.unsafe_token().is_some() {
        return None;
    }
    let loop_block = for_expr.loop_body()?;
    let loop_list = loop_block.stmt_list()?;
    if loop_list.statements().count() != 1 || loop_list.tail_expr().is_some() {
        return None;
    }
    let ast::Stmt::ExprStmt(update_stmt) = loop_list.statements().next()? else {
        return None;
    };
    let ast::Expr::BinExpr(update) = update_stmt.expr()? else {
        return None;
    };
    let (local, term) = updated_local(&update)?;
    let body = function.body()?;
    let stmts = body.stmt_list()?;
    let statements: Vec<ast::Stmt> = stmts.statements().collect();
    let [
        ast::Stmt::LetStmt(initialization),
        ast::Stmt::ExprStmt(loop_statement),
    ] = statements.as_slice()
    else {
        return None;
    };
    if loop_statement.expr().as_ref().map(AstNode::syntax) != Some(for_expr.syntax())
        || !declares_zero(initialization, &local)
    {
        return None;
    }
    let ast::Expr::RangeExpr(range) = for_expr.iterable()? else {
        return None;
    };
    let loop_variable = loop_variable(for_expr)?;
    let update_kind = if path_ident(&term).as_deref() == Some(loop_variable.as_str()) {
        RangeBoundUpdate::LoopVariable
    } else if let ast::Expr::Literal(literal) = &term
        && matches!(literal.kind(), ast::LiteralKind::IntNumber(_))
        && let Some(value) = integer_literal_value(&literal.syntax().text().to_string())
    {
        RangeBoundUpdate::Constant(value)
    } else {
        return None;
    };
    if !is_plain_term(&term, &loop_variable) {
        return None;
    }
    let subtracts = accumulator_update_subtracts(&update)?;
    let parameter = range_parameter(function, &range)?;
    if parameter == local || parameter == loop_variable || loop_variable == local {
        return None;
    }
    let position = function
        .param_list()?
        .params()
        .position(|param| parameter_is_builtin_integer_named(&param, &parameter))?;
    let tail = stmts.tail_expr()?;
    if path_ident(&tail).as_deref() != Some(local.as_str()) {
        return None;
    }
    if !loop_accumulator_shape_body_clean(function, for_expr.syntax()) {
        return None;
    }
    let named_local = function
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| {
            token.kind() == SyntaxKind::IDENT
                && token.text() == local
                && !token_is_method_name_ref(token)
        })
        .count();
    let expected_local = if update.op_token().is_some_and(|op| op.text() == "=") {
        4
    } else {
        3
    };
    if named_local != expected_local {
        return None;
    }
    let walked_names = function
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == SyntaxKind::IDENT && token.text() == parameter)
        .count();
    if walked_names != 2 {
        return None;
    }
    Some(LoopRangeBound {
        local,
        walked_position: position,
        subtracts,
        parameter,
        update: update_kind,
    })
}

/// Whether the diff changes only the `for` header line between `old_body` and
/// `new_body` at `changed_line`, with the expected old and new header text.
pub(crate) fn loop_range_header_is_sole_owner_change(
    new_body: &str,
    old_body: Option<&str>,
    owner_start_line: usize,
    changed_line: usize,
    old_header_line: &str,
    new_header_line: &str,
    owner_file_changed_lines: Option<&[usize]>,
) -> bool {
    let header_line = owner_start_line + changed_line;
    if let Some(changed) = owner_file_changed_lines {
        let unique: std::collections::BTreeSet<usize> = changed.iter().copied().collect();
        if unique.len() != 1 || unique.iter().next().copied() != Some(header_line) {
            return false;
        }
    }
    let Some(old_body) = old_body else {
        return owner_file_changed_lines.is_some_and(|changed| {
            let unique: std::collections::BTreeSet<usize> = changed.iter().copied().collect();
            unique.len() == 1 && unique.iter().next().copied() == Some(header_line)
        });
    };
    let new_lines: Vec<&str> = new_body.lines().collect();
    let old_lines: Vec<&str> = old_body.lines().collect();
    if new_lines.len() != old_lines.len() {
        return false;
    }
    new_lines
        .iter()
        .zip(old_lines.iter())
        .enumerate()
        .all(|(index, (new_line, old_line))| {
            if index == changed_line {
                new_line.trim() == new_header_line.trim()
                    && old_line.trim() == old_header_line.trim()
            } else {
                new_line == old_line
            }
        })
}

/// Folds the `for` range on `changed_line` after substituting `for_line` into
/// `owner_body`.
pub(crate) fn fold_range_line_for_argument(
    owner_body: &str,
    changed_line: usize,
    for_line: &str,
    bound: &LoopRangeBound,
    argument: i128,
) -> Option<RangeFold> {
    let mut lines: Vec<String> = owner_body.lines().map(str::to_string).collect();
    *lines.get_mut(changed_line)? = for_line.to_string();
    let replaced = lines.join("\n");
    let parse = super::parse_clean_source_file(&replaced)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let for_expr = function
        .syntax()
        .descendants()
        .filter_map(ast::ForExpr::cast)
        .find(|for_expr| {
            let start = usize::from(for_expr.syntax().text_range().start());
            replaced
                .get(..start)
                .is_some_and(|before| before.matches('\n').count() == changed_line)
        })?;
    let ast::Expr::RangeExpr(range) = for_expr.iterable()? else {
        return None;
    };
    fold_range_expr(&range, bound, argument)
}

fn fold_range_expr(
    range: &ast::RangeExpr,
    bound: &LoopRangeBound,
    argument: i128,
) -> Option<RangeFold> {
    let inclusive = matches!(range.op_kind()?, ast::RangeOp::Inclusive);
    let start = bound_endpoint(range.start(), &bound.parameter, argument)?;
    let end = bound_endpoint(range.end(), &bound.parameter, argument)?;
    let (trip_count, sum) = match bound.update {
        RangeBoundUpdate::LoopVariable => arithmetic_range_sum(start, end, inclusive)?,
        RangeBoundUpdate::Constant(literal) => {
            let trip_count = arithmetic_range_sum(start, end, inclusive)?.0;
            let trip_i128 = i128::try_from(trip_count).ok()?;
            let fold = literal.checked_mul(trip_i128)?;
            (trip_count, fold)
        }
    };
    let fold = if bound.subtracts {
        sum.checked_neg()?
    } else {
        sum
    };
    Some(RangeFold { trip_count, fold })
}

/// Trip count and arithmetic-series sum for `start..end` or `start..=end` without
/// materializing the walk.
fn arithmetic_range_sum(start: i128, end: i128, inclusive: bool) -> Option<(usize, i128)> {
    if inclusive {
        if start > end {
            return Some((0, 0));
        }
        let last = end;
        let trip = last.checked_sub(start)?.checked_add(1)?;
        let trip_count = usize::try_from(trip).ok()?;
        let sum = arithmetic_series_sum(start, last, trip)?;
        return Some((trip_count, sum));
    }
    if start >= end {
        return Some((0, 0));
    }
    let last = end.checked_sub(1)?;
    let trip = end.checked_sub(start)?;
    let trip_count = usize::try_from(trip).ok()?;
    let sum = arithmetic_series_sum(start, last, trip)?;
    Some((trip_count, sum))
}

fn arithmetic_series_sum(start: i128, last: i128, trip: i128) -> Option<i128> {
    if trip == 0 {
        return Some(0);
    }
    let sum_terms = start.checked_add(last)?;
    if sum_terms % 2 == 0 {
        sum_terms.checked_div(2)?.checked_mul(trip)
    } else if trip % 2 == 0 {
        sum_terms.checked_mul(trip.checked_div(2)?)
    } else {
        sum_terms.checked_mul(trip)?.checked_div(2)
    }
}

fn bound_endpoint(expr: Option<ast::Expr>, parameter: &str, argument: i128) -> Option<i128> {
    let expr = expr?;
    if let Some(name) = path_ident(&expr) {
        if name == parameter {
            return (argument >= 0).then_some(argument);
        }
        return None;
    }
    let ast::Expr::Literal(literal) = expr else {
        return None;
    };
    let ast::LiteralKind::IntNumber(number) = literal.kind() else {
        return None;
    };
    integer_literal_value(number.text())
}

fn range_parameter(function: &ast::Fn, range: &ast::RangeExpr) -> Option<String> {
    let mut parameter = None;
    for endpoint in [range.start(), range.end()] {
        let Some(expr) = endpoint else {
            continue;
        };
        if let Some(name) = path_ident(&expr) {
            if parameter.is_some() && parameter.as_deref() != Some(name.as_str()) {
                return None;
            }
            parameter = Some(name);
        } else if !matches!(
            expr,
            ast::Expr::Literal(literal)
                if matches!(literal.kind(), ast::LiteralKind::IntNumber(_))
        ) {
            return None;
        }
    }
    let name = parameter?;
    let matched = function.param_list()?.params().find(|param| {
        param
            .pat()
            .and_then(|pat| match pat {
                ast::Pat::IdentPat(ident) => ident.name(),
                _ => None,
            })
            .is_some_and(|ident| ident.text() == name)
    })?;
    parameter_is_builtin_integer_named(&matched, &name).then_some(name)
}

fn parameter_is_builtin_integer_named(param: &ast::Param, name: &str) -> bool {
    let Some(ast::Pat::IdentPat(pattern)) = param.pat() else {
        return false;
    };
    if pattern.name().is_none_or(|ident| ident.text() != name) {
        return false;
    }
    let Some(ty) = param.ty() else {
        return false;
    };
    let ty: String = ty
        .syntax()
        .text()
        .to_string()
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    matches!(
        ty.as_str(),
        "i8" | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
    )
}

fn accumulator_update_subtracts(update: &ast::BinExpr) -> Option<bool> {
    if update.op_token().is_some_and(|op| op.text() == "-=") {
        return Some(true);
    }
    let rhs = update.rhs()?;
    let inner_subtracts = ast::BinExpr::cast(rhs.syntax().clone())
        .and_then(|inner| inner.op_token())
        .is_some_and(|op| op.text() == "-");
    Some(update.op_token().is_some_and(|op| op.text() == "=") && inner_subtracts)
}

/// Shared body-shape constraints for accumulator and range-bound owners.
fn loop_accumulator_shape_body_clean(
    function: &ast::Fn,
    for_syntax: &ra_ap_syntax::SyntaxNode,
) -> bool {
    if function.async_token().is_some() {
        return false;
    }
    for node in function.syntax().descendants() {
        if matches!(
            node.kind(),
            SyntaxKind::AWAIT_EXPR
                | SyntaxKind::RETURN_EXPR
                | SyntaxKind::BREAK_EXPR
                | SyntaxKind::CONTINUE_EXPR
                | SyntaxKind::TRY_EXPR
                | SyntaxKind::MACRO_CALL
                | SyntaxKind::CLOSURE_EXPR
                | SyntaxKind::LOOP_EXPR
                | SyntaxKind::WHILE_EXPR
                | SyntaxKind::IF_EXPR
                | SyntaxKind::MATCH_EXPR
        ) {
            return false;
        }
        if node.kind() == SyntaxKind::FOR_EXPR && node != *for_syntax {
            return false;
        }
        if node.kind() == SyntaxKind::BLOCK_EXPR
            && node.parent().map(|parent| parent.kind()) != Some(SyntaxKind::FN)
            && node.parent().map(|parent| parent.kind()) != Some(SyntaxKind::FOR_EXPR)
        {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests;

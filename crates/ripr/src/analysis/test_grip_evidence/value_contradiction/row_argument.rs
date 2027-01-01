//! #20229: the value a constant-row table gives an owner argument that is
//! one step away from the bare column name.
//!
//! `for x in [0, 1] { assert_eq!(cut(x), 0); }` already folds once per row
//! (#19523). Two neighbours ran the same rows and were not read, so the
//! equal-value fold gave up and the assertion kept its credit:
//!
//! - the call sits inside `for _ in [0, 1, 2] { .. }` in the loop body, a
//!   loop that binds nothing and runs at least once for every row;
//! - the argument is integer arithmetic on the column (`cut(x % 2)`).
//!
//! A third neighbour names a local instead of the column: the argument is a
//! plain name, or one tuple field of it, bound by an immutable `let` in an
//! enclosing block (`let x = 1;` shadowing the loop's `x`, `let p = (x, 9);`
//! read as `p.0`). [`through_local`] replaces it with what the `let` holds.
//!
//! The reading only adds rows the fold can evaluate. A fold that finds the
//! versions apart at any row keeps the credit as before, and anything this
//! module does not read in full leaves the argument as it was.

use ra_ap_syntax::ast::{HasArgList, HasGenericArgs};
use ra_ap_syntax::{AstNode, SyntaxKind, ast};

/// One argument text per table row for `argument`, when it is the column
/// name itself under a repeat loop, or arithmetic on one column.
///
/// The arithmetic form holds one name, once, among plain decimal integers,
/// parentheses and `+ - * / %`; each row's cell must be a plain decimal
/// integer too, and replaces the name in parentheses. Nothing else can
/// change the value between the row and the call: the column reader admits
/// the name only as the loop's binding and this one use.
pub(super) fn column(body: &str, argument: &str) -> Option<Vec<String>> {
    let argument = argument.trim();
    let parse = crate::analysis::syntax::parse_clean_source_file_memoized(&format!(
        "fn f() {{ g({argument}); }}"
    ))?;
    let call = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::CallExpr::cast)?;
    let mut arguments = call.arg_list()?.args();
    let (Some(expression), None) = (arguments.next(), arguments.next()) else {
        return None;
    };
    let mut names = Vec::new();
    if !is_arithmetic(&expression, &mut names) {
        return None;
    }
    let [name] = names.as_slice() else {
        return None;
    };
    if body.contains("use") {
        let parse = crate::analysis::syntax::parse_clean_source_file_memoized(body)?;
        let function = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        if imports_a_name(&function) {
            return None;
        }
    }
    let cells = crate::analysis::syntax::repeated_table_column(
        body,
        name.syntax().text().to_string().as_str(),
    )?;
    if !cells.iter().all(|cell| is_plain_decimal(cell)) {
        return None;
    }
    let start = usize::from(expression.syntax().text_range().start());
    let range = name.syntax().text_range();
    let (from, to) = (
        usize::from(range.start()).checked_sub(start)?,
        usize::from(range.end()).checked_sub(start)?,
    );
    let text = expression.syntax().text().to_string();
    let (before, after) = (text.get(..from)?, text.get(to..)?);
    Some(
        cells
            .iter()
            .map(|cell| format!("{before}({cell}){after}"))
            .collect(),
    )
}

/// `argument`, a plain name or one tuple field of it (`p.0`), replaced by
/// the integer literal or the single name its `let` holds.
///
/// The test function `body` must spell the name once outside its bindings,
/// as this argument. The binding in force there is a `let` with a plain
/// immutable pattern, no attribute and no `else`, that is a statement of a
/// block still open at the use, and no binding of the name is written after
/// it: an earlier one (the loop's own `for x`) is shadowed, and a later one
/// (an inner `let`, a closure parameter, a match arm) could supply the
/// value instead. A macro that spells the name beside a binding form may
/// bind it out of the parser's sight, so it refuses the reading.
pub(super) fn through_local(body: &str, argument: &str) -> Option<String> {
    let (name, field) = match argument.trim().split_once('.') {
        None => (argument.trim(), None),
        Some((name, field)) => (name.trim(), Some(field.trim())),
    };
    let field = match field {
        None => None,
        Some(field) if is_plain_decimal(field) => Some(field.parse::<usize>().ok()?),
        Some(_) => return None,
    };
    let is_name =
        name.bytes().next().is_some_and(|first| {
            (first.is_ascii_alphabetic() || !first.is_ascii()) || first == b'_'
        }) && name
            .bytes()
            .all(|byte| (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_');
    if !is_name || !body.contains(name) || !body.contains("let") {
        return None;
    }
    let parse = crate::analysis::syntax::parse_clean_source_file_memoized(body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    if imports_a_name(&function) {
        return None;
    }
    let spelled: Vec<_> = function
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.text().trim_start_matches("r#") == name)
        .collect();
    if spelled.iter().any(|token| token.text().starts_with("r#")) {
        return None;
    }
    let (bindings, uses): (Vec<_>, Vec<_>) = spelled.iter().partition(|token| {
        token
            .parent()
            .is_some_and(|parent| ast::Name::can_cast(parent.kind()))
    });
    let [used] = uses.as_slice() else {
        return None;
    };
    let hidden_binding = function
        .syntax()
        .descendants()
        .filter_map(ast::TokenTree::cast)
        .any(|tree| {
            let tokens: Vec<String> = tree
                .syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .map(|token| token.text().to_string())
                .collect();
            tokens.iter().any(|token| token == name)
                && tokens
                    .iter()
                    .any(|token| matches!(token.as_str(), "|" | "let" | "for" | "fn" | "=>"))
        });
    if hidden_binding {
        return None;
    }
    // The last binding written is the one in force; it must come before the
    // use, which leaves every other binding earlier still.
    let last = bindings
        .iter()
        .max_by_key(|token| token.text_range().start())?;
    let pattern = ast::IdentPat::cast(last.parent()?.parent()?)?;
    if pattern.mut_token().is_some()
        || pattern.ref_token().is_some()
        || pattern.at_token().is_some()
    {
        return None;
    }
    let binding = ast::LetStmt::cast(pattern.syntax().parent()?)?;
    if binding.let_else().is_some()
        || binding.syntax().text_range().end() > used.text_range().start()
    {
        return None;
    }
    let block = binding.syntax().parent()?;
    if !ast::StmtList::can_cast(block.kind())
        || !used.parent_ancestors().any(|ancestor| ancestor == block)
    {
        return None;
    }
    // `(#[cfg(any())] 0, 6)` has one field fewer than it spells, so a
    // field index counted in the text would name the wrong cell.
    if binding
        .syntax()
        .descendants()
        .any(|node| ast::Attr::can_cast(node.kind()))
    {
        return None;
    }
    let held = match (binding.initializer()?, field) {
        (held, None) => held,
        (ast::Expr::TupleExpr(tuple), Some(field)) => tuple.fields().nth(field)?,
        _ => return None,
    };
    match &held {
        ast::Expr::Literal(literal)
            if literal.token().kind() == SyntaxKind::INT_NUMBER
                && is_plain_decimal(literal.token().text()) =>
        {
            Some(literal.token().text().to_string())
        }
        ast::Expr::PathExpr(_) => {
            let mut names = Vec::new();
            (is_arithmetic(&held, &mut names)).then(|| held.syntax().text().to_string())
        }
        _ => None,
    }
}

/// Whether the test function holds a `use` item. An item imported in a
/// block is in scope for the whole block and comes before a `let` or a loop
/// binding of an outer block, so `{ use k::x; cut(x) }` beside a loop over
/// `x` passes `k::x`. The readings here follow bindings only, so any import
/// inside the function refuses them. The keyword is looked for as a token,
/// since an import written inside a macro's arguments is not a parsed item.
fn imports_a_name(function: &ast::Fn) -> bool {
    function
        .syntax()
        .descendants_with_tokens()
        .any(|element| element.kind() == SyntaxKind::USE_KW)
}

/// Whether `expression` is built only from single-name paths (pushed to
/// `names`), plain decimal integer literals, parentheses and the five
/// arithmetic operators.
fn is_arithmetic(expression: &ast::Expr, names: &mut Vec<ast::PathExpr>) -> bool {
    match expression {
        ast::Expr::ParenExpr(paren) => paren
            .expr()
            .is_some_and(|inner| is_arithmetic(&inner, names)),
        ast::Expr::Literal(literal) => {
            literal.token().kind() == SyntaxKind::INT_NUMBER
                && is_plain_decimal(literal.token().text())
        }
        ast::Expr::PathExpr(path) => {
            let single = path.path().is_some_and(|path| {
                path.qualifier().is_none()
                    && path.segment().is_some_and(|segment| {
                        segment.generic_arg_list().is_none()
                            && segment.name_ref().is_some_and(|name| {
                                !name.text().starts_with("r#") && name.text() != "self"
                            })
                    })
            });
            if single {
                names.push(path.clone());
            }
            single
        }
        ast::Expr::BinExpr(binary) => {
            matches!(
                binary.op_kind(),
                Some(ast::BinaryOp::ArithOp(
                    ast::ArithOp::Add
                        | ast::ArithOp::Sub
                        | ast::ArithOp::Mul
                        | ast::ArithOp::Div
                        | ast::ArithOp::Rem
                ))
            ) && binary.lhs().is_some_and(|side| is_arithmetic(&side, names))
                && binary.rhs().is_some_and(|side| is_arithmetic(&side, names))
        }
        _ => false,
    }
}

/// Digits only, without a leading zero form, a suffix or a separator.
fn is_plain_decimal(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 18
        && text.bytes().all(|byte| byte.is_ascii_digit())
        && (text == "0" || !text.starts_with('0'))
}

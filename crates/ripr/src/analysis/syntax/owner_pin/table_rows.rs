//! The literal rows a `for` loop of a test runs over (RIPR-SPEC-0197 rule 8).

use super::parse_clean_source_file;
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasArgList, HasGenericArgs, HasLoopBody, HasName},
};

/// The array `table` iterates when `rows_hold` accepts it: written in the
/// loop head or bound once in the statement list that holds the loop and
/// named nowhere else in the test. The rows may be written `[..]`, `&[..]`
/// or `vec![..]` and read with `.iter()` or `.into_iter()` (#21476); those
/// forms are read only where [`checks_every_row_plainly`] holds.
///
/// The rows of a `vec!` are read from its text, so their positions are not
/// positions in the test.
pub(super) fn row_array(
    table: &ast::ForExpr,
    function: &ast::Fn,
    rows_hold: impl Fn(&ast::ArrayExpr) -> bool,
) -> Option<ast::ArrayExpr> {
    let iterable = every_element(shared(table.iterable()?)?)?;
    let rows = match &iterable {
        ast::Expr::PathExpr(path) => {
            let name = path
                .path()
                .filter(|path| path.qualifier().is_none())
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref())
                .map(|name| name.text().to_string())?;
            bound_rows(table, function, &name)?
        }
        written => written_rows(written)?,
    };
    // An array in the loop head or in a `let`, read without a method.
    let head = table.iterable()?;
    let array = !matches!(head, ast::Expr::MethodCallExpr(_))
        && rows.syntax().parent().is_some_and(|holder| {
            ast::LetStmt::can_cast(holder.kind())
                || holder.ancestors().any(|node| node == *head.syntax())
                || holder == *table.syntax()
        });
    (rows_hold(&rows) && (array || checks_every_row_plainly(table)?)).then_some(rows)
}

/// Whether the loop hands every row, as it is written, to its checks: it
/// sits in no other loop, its pattern names the row or its fields, its body
/// can neither leave early nor branch, and a row name is only ever passed
/// whole (`f(a)`, `f(*a)`), by field (`f(row.0)`) or taken apart by a `let`,
/// never converted (`f(g(a))`), so the readers of the rows see what the
/// checks see.
fn checks_every_row_plainly(table: &ast::ForExpr) -> Option<bool> {
    let nested = table.syntax().ancestors().skip(1).any(|node| {
        ast::ForExpr::can_cast(node.kind())
            || ast::WhileExpr::can_cast(node.kind())
            || ast::LoopExpr::can_cast(node.kind())
            || ast::ClosureExpr::can_cast(node.kind())
    });
    let row = match table.pat()? {
        ast::Pat::RefPat(row) => row.pat()?,
        row => row,
    };
    let fields: Vec<ast::Pat> = match row {
        ast::Pat::TuplePat(row) => row.fields().collect(),
        row => vec![row],
    };
    let mut names = Vec::new();
    for field in fields {
        match field {
            ast::Pat::IdentPat(field) if field.pat().is_none() => {
                names.push(field.name()?.text().to_string());
            }
            ast::Pat::WildcardPat(_) => {}
            _ => return Some(false),
        }
    }
    let tokens: Vec<_> = table
        .loop_body()?
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect();
    let mut depth = 0usize;
    for (at, token) in tokens.iter().enumerate() {
        match token.text() {
            "(" => depth += 1,
            ")" => depth = depth.checked_sub(1)?,
            "break" | "continue" | "return" | "if" | "match" | "while" | "loop" | "for" | "|"
            | "||" | "&&" | "?" => return Some(false),
            // The check's own parentheses and those of one call hold a name, or
            // a field of the row it names; a `let` takes the row apart.
            text if names.iter().any(|name| name == text) => {
                let next = |ahead: usize| tokens.get(at + ahead).map(|token| token.text());
                let is_read = match next(1) {
                    Some("," | ")") => matches!(depth, 1 | 2),
                    Some(".") => next(2).is_some_and(|field| {
                        field.starts_with(|first: char| first.is_ascii_digit())
                    }),
                    Some(";") => depth == 0,
                    _ => false,
                };
                if !is_read {
                    return Some(false);
                }
            }
            _ => {}
        }
    }
    Some(!nested)
}

/// `expression` without parentheses and the `&` of a shared borrow around it.
fn shared(mut expression: ast::Expr) -> Option<ast::Expr> {
    loop {
        expression = match &expression {
            ast::Expr::RefExpr(reference) => {
                if reference.mut_token().is_some() || reference.raw_token().is_some() {
                    return None;
                }
                reference.expr()?
            }
            ast::Expr::ParenExpr(inner) => inner.expr()?,
            _ => return Some(expression),
        };
    }
}

/// The receiver of a plain `.iter()` or `.into_iter()`, which yield every
/// element in order, or `expression` itself where no method is called.
fn every_element(expression: ast::Expr) -> Option<ast::Expr> {
    let ast::Expr::MethodCallExpr(call) = &expression else {
        return Some(expression);
    };
    let plain = matches!(call.name_ref()?.text(), "iter" | "into_iter")
        && call.generic_arg_list().is_none()
        && call.arg_list()?.args().next().is_none();
    if plain {
        shared(call.receiver()?)
    } else {
        None
    }
}

/// The rows `expression` writes: an array, or the items of a `vec![..]`.
/// `vec!` is matched by name, as in a row's own cells: a workspace rebinding
/// of it is refused by the trusted-macro check every admitted test passes.
fn written_rows(expression: &ast::Expr) -> Option<ast::ArrayExpr> {
    match expression {
        ast::Expr::ArrayExpr(rows) => Some(rows.clone()),
        ast::Expr::MacroExpr(expression) => {
            let call = expression.macro_call()?;
            if call.path()?.syntax().text() != "vec" {
                return None;
            }
            let items = call.token_tree()?.syntax().text().to_string();
            let items = items.get(1..items.len().checked_sub(1)?)?;
            parse_clean_source_file(&format!("const ROWS: () = [{items}\n];"))?
                .tree()
                .syntax()
                .descendants()
                .find_map(ast::ArrayExpr::cast)
        }
        _ => None,
    }
}

/// The rows bound to `name` by a plain `let`, a `const` or a `static` of the
/// statement list that holds the loop.
fn bound_rows(table: &ast::ForExpr, function: &ast::Fn, name: &str) -> Option<ast::ArrayExpr> {
    let scope = table
        .syntax()
        .ancestors()
        .find(|node| ast::StmtList::can_cast(node.kind()))?;
    // The binding and the loop's iterable are the name's only two tokens:
    // no shadowing, mutation, alias or second use can change the rows.
    if name.starts_with("r#")
        || function
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| token.text().trim_start_matches("r#") == name)
            .count()
            != 2
    {
        return None;
    }
    let value = scope
        .children()
        .filter(|binding| {
            !binding
                .children()
                .any(|node| ast::Attr::can_cast(node.kind()))
        })
        .find_map(|binding| {
            if let Some(item) = ast::Const::cast(binding.clone()) {
                return named(&item, name).then(|| item.body())?;
            }
            if let Some(item) = ast::Static::cast(binding.clone()) {
                let fixed = item.mut_token().is_none() && named(&item, name);
                return fixed.then(|| item.body())?;
            }
            let binding = ast::LetStmt::cast(binding)?;
            let plain = binding.syntax().text_range().end() <= table.syntax().text_range().start()
                && binding.let_else().is_none()
                && matches!(
                    binding.pat(),
                    Some(ast::Pat::IdentPat(pattern))
                        if pattern.mut_token().is_none()
                            && pattern.ref_token().is_none()
                            && pattern.at_token().is_none()
                            && named(&pattern, name)
                );
            plain.then(|| binding.initializer())?
        })?;
    written_rows(&shared(value)?)
}

fn named(item: &impl HasName, name: &str) -> bool {
    item.name().is_some_and(|bound| bound.text() == name)
}

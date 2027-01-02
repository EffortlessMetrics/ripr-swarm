//! Which part of a table's row a name of the loop stands for, and how many
//! rows a loop that may stop early runs (#23002, RIPR-SPEC-0186).
//!
//! `for row in [(0, 0)] { let (a, want) = row; assert_eq!(f(a), want); }`
//! passes field 0 of each row, as `for (a, want) in [(0, 0)]` does.

use super::RowTable;
use ra_ap_syntax::{
    AstNode, SyntaxNode,
    ast::{self, HasAttrs, HasLoopBody, HasName},
};

/// `let` bindings followed from a name to its loop's pattern.
const MAX_STEPS: usize = 8;

/// One step into a tuple: the field, and the number of fields the pattern
/// that takes it apart names.
#[derive(Clone, Copy)]
pub(super) struct Step {
    field: usize,
    arity: Option<usize>,
}

/// The table and the part of its row that a name stands for.
pub(super) struct RowPart {
    pub(super) table: RowTable,
    /// The identifier pattern of the loop the part is read from.
    pub(super) pattern: SyntaxNode,
    /// Every name on the way from the asked name to the loop.
    pub(super) names: Vec<String>,
    path: Vec<Step>,
}

/// `row.0.1` as its name and the fields read from it.
pub(super) fn split_access(access: &str) -> Option<(&str, Vec<Step>)> {
    let mut parts = access.split('.').map(str::trim);
    let name = parts.next()?;
    let fields = parts
        .map(|field| {
            let field = field.parse().ok()?;
            Some(Step { field, arity: None })
        })
        .collect::<Option<Vec<_>>>()?;
    Some((name, fields))
}

/// Whether `text` is a name, or fields of a tuple a name holds (`row.0`).
pub(crate) fn is_row_access(text: &str) -> bool {
    split_access(text).is_some_and(|(name, _)| {
        !name.starts_with(|first: char| first.is_ascii_digit())
            && !name.is_empty()
            && name
                .chars()
                .all(|letter| letter.is_alphanumeric() || letter == '_')
    })
}

/// The part of a row that `access` stands for in `function`.
pub(super) fn row_part(function: &ast::Fn, access: &str) -> Option<RowPart> {
    let (name, fields) = split_access(access)?;
    let mut names = Vec::new();
    let (table, pattern, mut path) = follow(function, name, None, &mut names)?;
    path.extend(fields);
    Some(RowPart {
        table,
        pattern,
        names,
        path,
    })
}

type Source = (RowTable, SyntaxNode, Vec<Step>);

/// Follows `name` to the pattern of its loop. `before` is the `let` whose
/// initializer reads the name: a binding made there is not yet in force.
fn follow(
    function: &ast::Fn,
    name: &str,
    before: Option<&SyntaxNode>,
    names: &mut Vec<String>,
) -> Option<Source> {
    if names.len() > MAX_STEPS {
        return None;
    }
    let bindings: Vec<SyntaxNode> = function
        .syntax()
        .descendants()
        .filter(|node| node != function.syntax())
        .filter_map(|node| ast::AnyHasName::cast(node).and_then(|named| named.name()))
        .filter(|bound| bound.text() == name)
        .filter_map(|bound| bound.syntax().parent())
        .collect();
    let binding = match (bindings.as_slice(), before) {
        ([only], None) => only,
        ([only], Some(reader)) if !only.ancestors().any(|node| node == *reader) => only,
        // `let a = *a;` in the loop: the later binding holds what the loop's
        // own binding does, so it does not matter which one a use reads.
        ([first, second], None) => {
            let (table, pattern, path) = source_of(function, second, names)?;
            let own = part_of(first)?;
            let same = first == &pattern
                && own.path.len() == path.len()
                && own
                    .path
                    .iter()
                    .zip(&path)
                    .all(|(one, other)| one.field == other.field);
            names.push(name.to_string());
            return same.then_some((table, pattern, path));
        }
        ([first, second], Some(reader)) if second.ancestors().any(|node| node == *reader) => first,
        _ => return None,
    };
    let source = source_of(function, binding, names)?;
    names.push(name.to_string());
    Some(source)
}

/// Where the identifier pattern `binding` takes its value from: its loop, or
/// the `let` of the loop's own body that takes a row or a part of one.
fn source_of(function: &ast::Fn, binding: &SyntaxNode, names: &mut Vec<String>) -> Option<Source> {
    let part = part_of(binding)?;
    let holder = match part.table {
        Ok(table) => return Some((table, binding.clone(), part.path)),
        Err(holder) => holder,
    };
    if holder.let_else().is_some() || holder.attrs().next().is_some() {
        return None;
    }
    let mut path = part.path;
    let mut held = holder.initializer()?;
    // The parts of `(*a, *want)` are named by the pattern beside it.
    let mut fields = Vec::new();
    loop {
        held = match &held {
            ast::Expr::ParenExpr(inner) => inner.expr()?,
            ast::Expr::RefExpr(inner) if inner.mut_token().is_none() => inner.expr()?,
            ast::Expr::PrefixExpr(inner) if inner.op_kind() == Some(ast::UnaryOp::Deref) => {
                inner.expr()?
            }
            ast::Expr::FieldExpr(field) => {
                fields.push(Step {
                    field: field.name_ref()?.text().parse().ok()?,
                    arity: None,
                });
                field.expr()?
            }
            ast::Expr::TupleExpr(tuple) if fields.is_empty() && !path.is_empty() => {
                tuple.fields().nth(path.remove(0).field)?
            }
            _ => break,
        };
    }
    fields.reverse();
    let ast::Expr::PathExpr(read) = &held else {
        return None;
    };
    let read = read.path()?;
    if read.qualifier().is_some() {
        return None;
    }
    let read = read.segment()?.name_ref()?.text().to_string();
    let (table, pattern, mut whole) = follow(function, &read, Some(holder.syntax()), names)?;
    // The `let` runs once for each row, before the statements after it.
    let body = table.body()?;
    let ast::Expr::BlockExpr(body) = body else {
        return None;
    };
    if holder.syntax().parent()? != *body.stmt_list()?.syntax() {
        return None;
    }
    whole.extend(fields);
    whole.extend(path);
    Some((table, pattern, whole))
}

struct PatternPart {
    /// The loop that holds the pattern, or the `let`.
    table: Result<RowTable, ast::LetStmt>,
    path: Vec<Step>,
}

/// The place of the identifier pattern `binding` in the pattern that holds it.
fn part_of(binding: &SyntaxNode) -> Option<PatternPart> {
    let pattern = ast::IdentPat::cast(binding.clone())?;
    if pattern.mut_token().is_some()
        || pattern.ref_token().is_some()
        || pattern.at_token().is_some()
    {
        return None;
    }
    let mut path = Vec::new();
    let mut inner = binding.clone();
    loop {
        let outer = inner.parent()?;
        if let Some(table) = RowTable::of(&outer) {
            path.reverse();
            return Some(PatternPart {
                table: Ok(table),
                path,
            });
        }
        if let Some(holder) = ast::LetStmt::cast(outer.clone()) {
            path.reverse();
            return Some(PatternPart {
                table: Err(holder),
                path,
            });
        }
        if let Some(tuple) = ast::TuplePat::cast(outer.clone()) {
            let fields: Vec<_> = tuple.fields().collect();
            if fields
                .iter()
                .any(|field| matches!(field, ast::Pat::RestPat(_)))
            {
                return None;
            }
            path.push(Step {
                field: fields.iter().position(|field| *field.syntax() == inner)?,
                arity: Some(fields.len()),
            });
        } else if !(ast::ParenPat::can_cast(outer.kind()) || ast::RefPat::can_cast(outer.kind())) {
            return None;
        }
        inner = outer;
    }
}

impl RowPart {
    /// The text `row` holds at this part.
    pub(super) fn cell(&self, row: &ast::Expr) -> Option<String> {
        part_text(row, &self.path)
    }

    pub(super) fn is_whole(&self) -> bool {
        self.path.is_empty()
    }
}

/// The text of field `at` of `row`, or of the whole row.
pub(super) fn field_text(row: &ast::Expr, at: Option<usize>) -> Option<String> {
    let step = at.map(|field| Step { field, arity: None });
    part_text(row, step.as_slice())
}

fn part_text(row: &ast::Expr, path: &[Step]) -> Option<String> {
    let mut held = row.clone();
    for step in path {
        while let ast::Expr::RefExpr(_) | ast::Expr::ParenExpr(_) = &held {
            held = match &held {
                ast::Expr::RefExpr(inner) if inner.mut_token().is_none() => inner.expr()?,
                ast::Expr::ParenExpr(inner) => inner.expr()?,
                _ => return None,
            };
        }
        let ast::Expr::TupleExpr(tuple) = &held else {
            return None;
        };
        let cells: Vec<_> = tuple.fields().collect();
        if step.arity.is_some_and(|arity| arity != cells.len()) {
            return None;
        }
        held = cells.get(step.field)?.clone();
    }
    Some(held.syntax().text().to_string())
}

/// A last statement that leaves the loop.
pub(super) struct EarlyStop {
    /// The statement's range, left out of the early-exit scan.
    pub(super) range: ra_ap_syntax::TextRange,
    /// The part of the row and the integer it must equal for the loop to stop
    /// there; `None` when the first row always ends the loop.
    at: Option<(Vec<Step>, i128)>,
}

impl EarlyStop {
    /// How many of `rows` run, or `None` when that cannot be told.
    pub(super) fn rows_run(&self, rows: &[ast::Expr]) -> Option<usize> {
        let Some((path, stop)) = &self.at else {
            return Some(1);
        };
        for (at, row) in rows.iter().enumerate() {
            if integer(&part_text(row, path)?)? == *stop {
                return Some(at + 1);
            }
        }
        Some(rows.len())
    }
}

/// The stop a `for` loop's body ends with: `break;`, `return;`, or
/// `if a == 0 { break; }` over a part of the row.
pub(super) fn early_stop(function: &ast::Fn, table: &RowTable) -> Option<EarlyStop> {
    let RowTable::For(table) = table else {
        return None;
    };
    let list = table.loop_body()?.stmt_list()?;
    let (range, last) = closing(&list)?;
    if leaves(&last) {
        return Some(EarlyStop { range, at: None });
    }
    let ast::Expr::IfExpr(branch) = last else {
        return None;
    };
    let then = branch.then_branch()?.stmt_list()?;
    let (_, only) = closing(&then)?;
    if branch.else_branch().is_some()
        || then.statements().count() + usize::from(then.tail_expr().is_some()) != 1
        || !leaves(&only)
    {
        return None;
    }
    let ast::Expr::BinExpr(condition) = branch.condition()? else {
        return None;
    };
    if !matches!(
        condition.op_kind()?,
        ast::BinaryOp::CmpOp(ast::CmpOp::Eq { negated: false })
    ) {
        return None;
    }
    let stop = integer(&condition.rhs()?.syntax().text().to_string())?;
    let read = condition.lhs()?.syntax().text().to_string();
    let read = read.trim_start_matches('*').trim();
    let part = is_row_access(read).then(|| row_part(function, read))??;
    let same = matches!(&part.table, RowTable::For(other) if other == table);
    same.then_some(EarlyStop {
        range,
        at: Some((part.path, stop)),
    })
}

/// The last expression of `list` and its range, without attributes.
fn closing(list: &ast::StmtList) -> Option<(ra_ap_syntax::TextRange, ast::Expr)> {
    let (node, last) = match list.tail_expr() {
        Some(tail) => (tail.syntax().clone(), tail),
        None => match list.statements().last()? {
            ast::Stmt::ExprStmt(last) => (last.syntax().clone(), last.expr()?),
            _ => return None,
        },
    };
    let plain = !node
        .descendants()
        .any(|node| ast::Attr::can_cast(node.kind()));
    plain.then(|| (node.text_range(), last))
}

fn leaves(expression: &ast::Expr) -> bool {
    match expression {
        ast::Expr::BreakExpr(leave) => leave.lifetime().is_none() && leave.expr().is_none(),
        ast::Expr::ReturnExpr(leave) => leave.expr().is_none(),
        _ => false,
    }
}

fn integer(text: &str) -> Option<i128> {
    let text = text.trim();
    let digits = text.strip_prefix('-').unwrap_or(text);
    (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| text.parse().ok())?
}

//! Lines `black` or a `ruff` style rule rewrote and nothing else (#23485).
//!
//! The parser already drops what a formatter changes (quotes, commas,
//! parentheses, line breaks, adjacent strings). `Normal` adds the style rules
//! whose two forms mean the same for every value: `not x in y` and `x not in
//! y`, `return None` and `return`, an `else` after a branch that leaves, two
//! nested `if` and one with `and`, a `pass` beside other statements, `u"a"`.
//! [`modern`] adds what `pyupgrade` rewrites.

use super::super::restyled_lines::{RestyledLines, Statement, restyled_lines};
use super::module_parse::parse_module_shared;
use modern::modern;
use rustpython_parser::ast::{self, Expr, Fold, Mod, Ranged, Stmt};
use rustpython_parser::text_size::TextRange;
use std::convert::Infallible;
use std::path::Path;

/// The restyled lines of both versions, or none when one of them cannot be
/// read.
pub(super) fn python_restyled_lines(path: &Path, new: &str, old: &str) -> RestyledLines {
    let read = |source: &str| {
        let parsed = parse_module_shared(path, source).ok()?;
        let Mod::Module(module) = parsed.as_ref() else {
            return None;
        };
        let mut statements = fold(&mut Normal, modern(source, module.body.clone()));
        tidy(&mut statements);
        Some(nodes(&statements))
    };
    let (Some(new_nodes), Some(old_nodes)) = (read(new), read(old)) else {
        return RestyledLines::default();
    };
    restyled_lines((&new_nodes, new), (&old_nodes, old))
}

mod modern;

struct Node {
    span: (usize, usize),
    /// The tree without its positions.
    tree: Stmt<()>,
    lists: Vec<Vec<Stmt>>,
}

fn nodes(statements: &[Stmt]) -> Vec<Node> {
    statements
        .iter()
        .map(|statement| Node {
            span: span(statement),
            tree: fold(&mut Bare, statement.clone()),
            lists: lists(statement).into_iter().cloned().collect(),
        })
        .collect()
}

impl Statement for Node {
    fn same(&self, other: &Self) -> bool {
        self.tree == other.tree
    }

    fn span(&self) -> (usize, usize) {
        self.span
    }

    fn definition(&self) -> Option<(&'static str, String)> {
        match &self.tree {
            Stmt::FunctionDef(definition) => Some(("def", definition.name.to_string())),
            Stmt::AsyncFunctionDef(definition) => Some(("def", definition.name.to_string())),
            Stmt::ClassDef(definition) => Some(("class", definition.name.to_string())),
            _ => None,
        }
    }

    fn lists(&self) -> Vec<Vec<Self>> {
        self.lists.iter().map(|list| nodes(list)).collect()
    }
}

/// A decorated definition starts at its first decorator.
fn span(statement: &Stmt) -> (usize, usize) {
    let decorators = match statement {
        Stmt::FunctionDef(definition) => &definition.decorator_list[..],
        Stmt::AsyncFunctionDef(definition) => &definition.decorator_list[..],
        Stmt::ClassDef(definition) => &definition.decorator_list[..],
        _ => &[],
    };
    let start = decorators
        .iter()
        .map(|decorator| decorator.start())
        .chain([statement.start()])
        .min()
        .unwrap_or(statement.start());
    (start.to_usize(), statement.end().to_usize())
}

/// The statement lists a compound statement holds.
macro_rules! statement_lists {
    ($name:ident, $statement:ty, $list:ty, $iter:ident $(, $part:tt)?) => {
        fn $name(statement: $statement) -> Vec<$list> {
            match statement {
                Stmt::FunctionDef(s) => vec![& $($part)? s.body],
                Stmt::AsyncFunctionDef(s) => vec![& $($part)? s.body],
                Stmt::ClassDef(s) => vec![& $($part)? s.body],
                Stmt::For(s) => vec![& $($part)? s.body, & $($part)? s.orelse],
                Stmt::AsyncFor(s) => vec![& $($part)? s.body, & $($part)? s.orelse],
                Stmt::While(s) => vec![& $($part)? s.body, & $($part)? s.orelse],
                Stmt::If(s) => vec![& $($part)? s.body, & $($part)? s.orelse],
                Stmt::With(s) => vec![& $($part)? s.body],
                Stmt::AsyncWith(s) => vec![& $($part)? s.body],
                Stmt::Match(s) => s.cases.$iter().map(|case| & $($part)? case.body).collect(),
                Stmt::Try(s) => {
                    let mut lists = vec![& $($part)? s.body];
                    lists.extend(s.handlers.$iter().map(|handler| {
                        let ast::ExceptHandler::ExceptHandler(handler) = handler;
                        & $($part)? handler.body
                    }));
                    lists.extend([& $($part)? s.orelse, & $($part)? s.finalbody]);
                    lists
                }
                Stmt::TryStar(s) => {
                    let mut lists = vec![& $($part)? s.body];
                    lists.extend(s.handlers.$iter().map(|handler| {
                        let ast::ExceptHandler::ExceptHandler(handler) = handler;
                        & $($part)? handler.body
                    }));
                    lists.extend([& $($part)? s.orelse, & $($part)? s.finalbody]);
                    lists
                }
                _ => Vec::new(),
            }
        }
    };
}
statement_lists!(lists, &Stmt, &Vec<Stmt>, iter);
statement_lists!(lists_mut, &mut Stmt, &mut Vec<Stmt>, iter_mut, mut);

fn fold<X, F>(folder: &mut F, node: X) -> X::Mapped
where
    F: Fold<TextRange, Error = Infallible>,
    X: ast::fold::Foldable<TextRange, F::TargetU>,
{
    match folder.fold(node) {
        Ok(mapped) => mapped,
        Err(never) => match never {},
    }
}

/// Drops the positions.
struct Bare;

impl Fold<TextRange> for Bare {
    type TargetU = ();
    type Error = Infallible;
    type UserContext = ();

    fn will_map_user(&mut self, _user: &TextRange) {}

    fn map_user(&mut self, _user: TextRange, (): ()) -> Result<(), Infallible> {
        Ok(())
    }
}

/// One spelling for the ways to write the same.
struct Normal;

impl Fold<TextRange> for Normal {
    type TargetU = TextRange;
    type Error = Infallible;
    type UserContext = ();

    fn will_map_user(&mut self, _user: &TextRange) {}

    fn map_user(&mut self, user: TextRange, (): ()) -> Result<TextRange, Infallible> {
        Ok(user)
    }

    fn fold_expr(&mut self, expr: Expr) -> Result<Expr, Infallible> {
        Ok(match ast::fold::fold_expr(self, expr)? {
            Expr::Constant(mut constant) => {
                constant.kind = None;
                Expr::Constant(constant)
            }
            Expr::UnaryOp(negated) if negated.op == ast::UnaryOp::Not => denied(negated),
            expr => expr,
        })
    }

    fn fold_stmt(&mut self, statement: Stmt) -> Result<Stmt, Infallible> {
        let mut statement = ast::fold::fold_stmt(self, statement)?;
        for list in lists_mut(&mut statement) {
            tidy(list);
        }
        if let Stmt::Return(returned) = &mut statement
            && returned.value.as_deref().is_some_and(is_none)
        {
            returned.value = None;
        }
        Ok(join_nested_if(statement))
    }
}

/// `not x in y` is `x not in y`, and `not x is y` is `x is not y`.
fn denied(negated: ast::ExprUnaryOp) -> Expr {
    if let Expr::Compare(compare) = negated.operand.as_ref()
        && let [operator] = compare.ops.as_slice()
        && let Some(opposite) = match operator {
            ast::CmpOp::In => Some(ast::CmpOp::NotIn),
            ast::CmpOp::Is => Some(ast::CmpOp::IsNot),
            _ => None,
        }
    {
        let mut compare = compare.clone();
        compare.ops = vec![opposite];
        compare.range = negated.range;
        return Expr::Compare(compare);
    }
    Expr::UnaryOp(negated)
}

fn is_none(expr: &Expr) -> bool {
    matches!(expr, Expr::Constant(constant) if constant.value.is_none())
}

/// `if a:` around nothing but `if b:` is `if a and b:`.
fn join_nested_if(statement: Stmt) -> Stmt {
    let Stmt::If(mut outer) = statement else {
        return statement;
    };
    if outer.orelse.is_empty()
        && let [Stmt::If(inner)] = outer.body.as_slice()
        && inner.orelse.is_empty()
    {
        let inner = inner.clone();
        let mut values = operands(*outer.test);
        values.extend(operands(*inner.test));
        outer.test = Box::new(Expr::BoolOp(ast::ExprBoolOp {
            range: outer.range,
            op: ast::BoolOp::And,
            values,
        }));
        outer.body = inner.body;
    }
    Stmt::If(outer)
}

fn operands(test: Expr) -> Vec<Expr> {
    match test {
        Expr::BoolOp(chain) if chain.op == ast::BoolOp::And => chain.values,
        test => vec![test],
    }
}

/// A list without a `pass` that stands beside other statements, and with the
/// `else` of an `if` that leaves written after it.
fn tidy(list: &mut Vec<Stmt>) {
    if list.iter().any(|statement| !statement.is_pass_stmt()) {
        list.retain(|statement| !statement.is_pass_stmt());
    }
    let mut at = 0;
    while at < list.len() {
        if let Stmt::If(branch) = &mut list[at]
            && !branch.orelse.is_empty()
            && branch.body.last().is_some_and(leaves)
        {
            let after = std::mem::take(&mut branch.orelse);
            list.splice(at + 1..at + 1, after);
        }
        at += 1;
    }
}

fn leaves(statement: &Stmt) -> bool {
    matches!(
        statement,
        Stmt::Return(_) | Stmt::Raise(_) | Stmt::Break(_) | Stmt::Continue(_)
    )
}

#[cfg(test)]
mod tests;

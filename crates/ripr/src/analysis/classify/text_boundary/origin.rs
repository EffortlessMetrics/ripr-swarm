//! Which character of which text parameter a compared operand reads.
//!
//! The walk follows a value forward only through steps it knows: a borrow, a
//! view of the same text (`as_bytes`), an iterator over it, one element of
//! it, and the patterns that bind that element. Every binding of a name must
//! lead to the same parameter. Any other step (a helper call, `len()`,
//! `map`, arithmetic, a field) ends the walk with no origin.

use crate::analysis::rust_index::FunctionSummary;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxNode,
    ast::{self, HasArgList, HasName},
};

/// Where in the text the compared character sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Position {
    /// A loop, a closure or a moving index picks it.
    Any,
    Byte(usize),
    Char(usize),
    Last,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    /// The whole parameter, as text or bytes.
    Text,
    /// An iterator over the whole text that nothing has advanced yet.
    Chars,
    Bytes,
    /// Some part of the text, or an iterator that may have moved.
    Part,
    /// An iterator over `(index, element)`, and one such pair.
    Pairs,
    Pair,
    Element(Position),
}

/// A view and the parameter it comes from. The parameter is `None` while a
/// name is being read through its own rebinding (`rest = &rest[1..]`).
type Origin = (Option<String>, View);

pub(super) fn text_origin(owner: &FunctionSummary, operand: &str) -> Option<(String, Position)> {
    let operand = super::parse_expression(operand)?;
    let parse = parse_clean_source_file_memoized(owner.body.as_str())?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let body = function.body()?.syntax().clone();
    let walk = Walk {
        texts: text_parameters(&function),
        names: function
            .param_list()?
            .params()
            .filter_map(|parameter| parameter.pat())
            .flat_map(|pat| bound_names(pat.syntax()))
            .collect(),
        repeats: body.descendants().any(|node| {
            ast::ForExpr::can_cast(node.kind())
                || ast::WhileExpr::can_cast(node.kind())
                || ast::LoopExpr::can_cast(node.kind())
        }),
        body,
    };
    match walk.expression(&operand, &mut Vec::new())? {
        (Some(parameter), View::Element(position)) => Some((parameter, position)),
        _ => None,
    }
}

struct Walk {
    texts: Vec<String>,
    /// Every name the signature binds.
    names: Vec<String>,
    /// Whether the body loops, so an advancing iterator or an index variable
    /// can visit more than one place.
    repeats: bool,
    body: SyntaxNode,
}

impl Walk {
    fn expression(&self, expr: &ast::Expr, open: &mut Vec<String>) -> Option<Origin> {
        match expr {
            ast::Expr::PathExpr(path) => self.name(&single_name(path)?, open),
            ast::Expr::ParenExpr(inner) => self.expression(&inner.expr()?, open),
            ast::Expr::TryExpr(inner) => self.expression(&inner.expr()?, open),
            ast::Expr::RefExpr(inner) if inner.mut_token().is_none() => {
                self.expression(&inner.expr()?, open)
            }
            ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(ast::UnaryOp::Deref) => {
                self.expression(&prefix.expr()?, open)
            }
            ast::Expr::CastExpr(cast) => {
                let ty = cast.ty()?.syntax().text().to_string();
                matches!(ty.as_str(), "u8" | "char")
                    .then(|| self.expression(&cast.expr()?, open))?
            }
            ast::Expr::BlockExpr(block) => {
                let list = block.stmt_list()?;
                list.statements()
                    .next()
                    .is_none()
                    .then(|| self.expression(&list.tail_expr()?, open))?
            }
            ast::Expr::FieldExpr(field) => {
                let (parameter, view) = self.expression(&field.expr()?, open)?;
                (view == View::Pair && field.name_ref()?.text() == "1")
                    .then_some((parameter, View::Element(Position::Any)))
            }
            ast::Expr::MatchExpr(selected) => {
                let origin = self.expression(&selected.expr()?, open)?;
                let mut found = None;
                for arm in selected.match_arm_list()?.arms() {
                    let value = arm.expr()?;
                    if leaves(&value) {
                        continue;
                    }
                    let ast::Expr::PathExpr(path) = &value else {
                        return None;
                    };
                    found = Some(projected(&arm.pat()?, &single_name(path)?, origin.clone())?);
                }
                found
            }
            ast::Expr::IndexExpr(index) => {
                let origin = self.expression(&index.base()?, open)?;
                self.element_at(origin, &index.index()?)
            }
            ast::Expr::MethodCallExpr(call) => self.method(call, open),
            _ => None,
        }
    }

    fn method(&self, call: &ast::MethodCallExpr, open: &mut Vec<String>) -> Option<Origin> {
        let (parameter, view) = self.expression(&call.receiver()?, open)?;
        let mut arguments = call.arg_list()?.args();
        let argument = arguments.next();
        let method = call.name_ref()?.text().to_string();
        let advanced = |at_start: Position| match view {
            View::Chars if at_start == Position::Byte(0) => Some(View::Element(Position::Char(0))),
            View::Text | View::Chars | View::Bytes => Some(View::Element(at_start)),
            View::Part if self.repeats => Some(View::Element(Position::Any)),
            View::Pairs if self.repeats => Some(View::Pair),
            _ => None,
        };
        let view = match (method.as_str(), &argument) {
            (
                "as_ref" | "as_str" | "as_slice" | "as_bytes" | "to_string" | "to_owned" | "to_vec"
                | "into_bytes" | "clone" | "copied" | "cloned" | "by_ref" | "unwrap" | "peekable"
                | "fuse",
                None,
            )
            | ("expect", Some(_)) => match (method.as_str(), view) {
                ("as_bytes" | "into_bytes", View::Element(_)) => View::Part,
                _ => view,
            },
            ("chars", None) => match view {
                View::Text => View::Chars,
                View::Part | View::Element(_) => View::Part,
                _ => return None,
            },
            ("bytes" | "iter" | "into_iter", None) => match view {
                View::Text => View::Bytes,
                View::Part | View::Element(_) => View::Part,
                View::Chars | View::Bytes | View::Pairs => view,
                View::Pair => return None,
            },
            ("char_indices" | "enumerate", None) => match view {
                View::Pair | View::Pairs => return None,
                _ => View::Pairs,
            },
            ("next" | "first" | "peek", None) => advanced(Position::Byte(0))?,
            ("last" | "next_back", None) => advanced(Position::Last)?,
            ("get" | "get_unchecked" | "nth", Some(index)) => {
                return self.element_at((parameter, view), index);
            }
            (
                "trim" | "trim_start" | "trim_end" | "trim_ascii" | "lines" | "split_whitespace"
                | "rev",
                None,
            )
            | (
                "trim_matches" | "trim_start_matches" | "trim_end_matches" | "strip_prefix"
                | "strip_suffix" | "split" | "rsplit" | "split_terminator" | "skip" | "take"
                | "step_by" | "filter" | "take_while" | "skip_while",
                Some(_),
            ) => match view {
                View::Pair => return None,
                View::Pairs => View::Pairs,
                _ => View::Part,
            },
            _ => return None,
        };
        Some((parameter, view))
    }

    /// The element of `origin` at `index`.
    fn element_at(&self, (parameter, view): Origin, index: &ast::Expr) -> Option<Origin> {
        let whole = matches!(view, View::Text | View::Chars | View::Bytes);
        let element = match index {
            ast::Expr::RangeExpr(_) if whole || view == View::Part => View::Part,
            ast::Expr::Literal(literal) if whole => {
                let ast::LiteralKind::IntNumber(number) = literal.kind() else {
                    return None;
                };
                let at = usize::try_from(number.value().ok()?).ok()?;
                View::Element(if view == View::Chars {
                    Position::Char(at)
                } else {
                    Position::Byte(at)
                })
            }
            // `b[i]` visits more than one place only in a loop, and never
            // when the caller picks `i`.
            ast::Expr::PathExpr(path)
                if self.repeats
                    && (whole || view == View::Part)
                    && !self.names.contains(&single_name(path)?) =>
            {
                View::Element(Position::Any)
            }
            _ => return None,
        };
        Some((parameter, element))
    }

    /// What `name` holds: the parameter itself, or what every binding and
    /// assignment of it in the body gives.
    fn name(&self, name: &str, open: &mut Vec<String>) -> Option<Origin> {
        if open.iter().any(|reading| reading == name) {
            return Some((None, View::Part));
        }
        open.push(name.to_string());
        let mut found = self
            .texts
            .iter()
            .any(|text| text == name)
            .then(|| (Some(name.to_string()), View::Text));
        let foreign_parameter = found.is_none() && self.names.iter().any(|bound| bound == name);
        let bindings = self.bindings(name, open);
        open.pop();
        if foreign_parameter {
            return None;
        }
        for (parameter, view) in bindings? {
            found = Some(match found {
                None => (parameter, view),
                Some((known, held)) => {
                    let parameter = match (known, parameter) {
                        (Some(known), Some(other)) if known != other => return None,
                        (known, other) => known.or(other),
                    };
                    let view = match (held, view) {
                        (held, view) if held == view => held,
                        (View::Element(_), View::Element(_)) => View::Element(Position::Any),
                        (View::Element(_), _) | (_, View::Element(_)) => return None,
                        (View::Pair | View::Pairs, _) | (_, View::Pair | View::Pairs) => {
                            return None;
                        }
                        _ => View::Part,
                    };
                    (parameter, view)
                }
            });
        }
        // A named iterator may have moved before it is read again.
        found.map(|(parameter, view)| match view {
            View::Chars | View::Bytes => (parameter, View::Part),
            _ => (parameter, view),
        })
    }

    fn bindings(&self, name: &str, open: &mut Vec<String>) -> Option<Vec<Origin>> {
        let mut found = Vec::new();
        for node in self.body.descendants() {
            if let Some(pattern) = ast::IdentPat::cast(node.clone()) {
                if pattern.name().is_some_and(|bound| bound.text() == name) {
                    found.push(self.binding(&pattern, name, open)?);
                }
            } else if let Some(assignment) = ast::BinExpr::cast(node.clone()) {
                let Some(ast::BinaryOp::Assignment { op }) = assignment.op_kind() else {
                    continue;
                };
                if !names_only(assignment.lhs(), name) {
                    continue;
                }
                if op.is_some() {
                    return None;
                }
                found.push(self.expression(&assignment.rhs()?, open)?);
            } else if let Some(reference) = ast::RefExpr::cast(node)
                && reference.mut_token().is_some()
                && names_only(reference.expr(), name)
            {
                return None;
            }
        }
        Some(found)
    }

    /// What the binding `pattern` of `name` holds.
    fn binding(
        &self,
        pattern: &ast::IdentPat,
        name: &str,
        open: &mut Vec<String>,
    ) -> Option<Origin> {
        let mut outer = ast::Pat::IdentPat(pattern.clone());
        while let Some(parent) = outer.syntax().parent().and_then(ast::Pat::cast) {
            outer = parent;
        }
        let holder = outer.syntax().parent()?;
        let origin = if let Some(statement) = ast::LetStmt::cast(holder.clone()) {
            self.expression(&statement.initializer()?, open)?
        } else if let Some(condition) = ast::LetExpr::cast(holder.clone()) {
            self.expression(&condition.expr()?, open)?
        } else if let Some(repeated) = ast::ForExpr::cast(holder.clone()) {
            element(self.expression(&repeated.iterable()?, open)?)
        } else if let Some(arm) = ast::MatchArm::cast(holder.clone()) {
            let selected = arm.syntax().ancestors().find_map(ast::MatchExpr::cast)?;
            self.expression(&selected.expr()?, open)?
        } else {
            let closure = ast::Param::cast(holder)?
                .syntax()
                .parent()?
                .parent()
                .and_then(ast::ClosureExpr::cast)?;
            if closure.param_list()?.params().count() != 1 {
                return None;
            }
            let call = closure
                .syntax()
                .parent()
                .and_then(ast::ArgList::cast)?
                .syntax()
                .parent()
                .and_then(ast::MethodCallExpr::cast)?;
            element(self.expression(&call.receiver()?, open)?)
        };
        projected(&outer, name, origin)
    }
}

/// One element of what `origin` iterates over.
fn element((parameter, view): Origin) -> Origin {
    let view = match view {
        View::Text | View::Chars | View::Bytes | View::Part => View::Element(Position::Any),
        View::Pairs => View::Pair,
        View::Pair | View::Element(_) => view,
    };
    (parameter, view)
}

/// What `pattern` binds to `name` when it matches `origin`.
fn projected(pattern: &ast::Pat, name: &str, origin: Origin) -> Option<Origin> {
    match pattern {
        ast::Pat::IdentPat(bound) => (bound.at_token().is_none()
            && bound.name().is_some_and(|bound| bound.text() == name))
        .then_some(origin),
        ast::Pat::RefPat(inner) => projected(&inner.pat()?, name, origin),
        ast::Pat::ParenPat(inner) => projected(&inner.pat()?, name, origin),
        ast::Pat::TupleStructPat(wrapper) => {
            let path = wrapper.path()?.syntax().text().to_string();
            let mut fields = wrapper.fields();
            let field = fields.next()?;
            (matches!(path.as_str(), "Some" | "Ok") && fields.next().is_none())
                .then(|| projected(&field, name, origin))?
        }
        ast::Pat::TuplePat(pair) if origin.1 == View::Pair => {
            let fields = pair.fields().collect::<Vec<_>>();
            let [_, field] = fields.as_slice() else {
                return None;
            };
            projected(field, name, (origin.0, View::Element(Position::Any)))
        }
        _ => None,
    }
}

/// The parameters that are a text: `&str`, `&[u8]`, `String`, `Vec<u8>`.
fn text_parameters(function: &ast::Fn) -> Vec<String> {
    function
        .param_list()
        .into_iter()
        .flat_map(|list| list.params())
        .filter_map(|parameter| {
            let ast::Pat::IdentPat(name) = parameter.pat()? else {
                return None;
            };
            let mut ty = parameter.ty()?;
            while let ast::Type::RefType(reference) = &ty {
                ty = reference.ty()?;
            }
            let ty: String = ty.syntax().text().to_string().split_whitespace().collect();
            matches!(ty.as_str(), "str" | "[u8]" | "String" | "Vec<u8>")
                .then(|| name.name().map(|name| name.text().to_string()))?
        })
        .collect()
}

fn bound_names(node: &SyntaxNode) -> Vec<String> {
    node.descendants()
        .filter_map(ast::IdentPat::cast)
        .filter_map(|pattern| Some(pattern.name()?.text().to_string()))
        .collect()
}

fn single_name(path: &ast::PathExpr) -> Option<String> {
    Some(path.path()?.as_single_name_ref()?.text().to_string())
}

fn names_only(expr: Option<ast::Expr>, name: &str) -> bool {
    matches!(expr, Some(ast::Expr::PathExpr(path)) if single_name(&path).as_deref() == Some(name))
}

/// An arm that gives no value.
fn leaves(expr: &ast::Expr) -> bool {
    matches!(
        expr,
        ast::Expr::ReturnExpr(_) | ast::Expr::BreakExpr(_) | ast::Expr::ContinueExpr(_)
    )
}

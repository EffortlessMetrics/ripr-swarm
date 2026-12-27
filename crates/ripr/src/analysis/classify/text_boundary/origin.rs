//! Which character of which text parameter a compared operand reads.
//!
//! The walk follows a value back only through steps it knows: a borrow, a
//! view of the same text (`as_bytes`), an iterator over it, one element of
//! it, and the patterns that bind that element. A name is read in its own
//! scope, and a `mut` name counts only when every use of it is a known read
//! or a plain `name = value` that leads to the same parameter. Any other step
//! (a helper call, `len()`, `map`, arithmetic, a field, a macro that names
//! the value) ends the walk with no origin.

use crate::analysis::rust_index::FunctionSummary;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode, TextRange,
    ast::{self, HasArgList, HasLoopBody, HasName, RangeItem},
};
use std::cell::Cell;
use std::collections::HashMap;

/// How many names one walk reads. Rebindings can multiply the paths, and an
/// owner that needs more is not worth the time.
const NAME_READS: usize = 64;

/// Macros that only read what they name.
const READING_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "eprintln",
    "format",
    "matches",
    "panic",
    "print",
    "println",
    "unreachable",
    "vec",
    "write",
    "writeln",
];

/// Methods that leave a `mut` text, iterator or character as it was, or only
/// move an iterator forward.
const READING_METHODS: &[&str] = &[
    "all",
    "any",
    "as_bytes",
    "as_ref",
    "as_slice",
    "as_str",
    "by_ref",
    "bytes",
    "char_indices",
    "chars",
    "clone",
    "cloned",
    "contains",
    "copied",
    "count",
    "ends_with",
    "enumerate",
    "eq",
    "expect",
    "filter",
    "find",
    "first",
    "fuse",
    "get",
    "get_unchecked",
    "into_iter",
    "is_alphabetic",
    "is_alphanumeric",
    "is_ascii",
    "is_ascii_alphabetic",
    "is_ascii_alphanumeric",
    "is_ascii_digit",
    "is_ascii_hexdigit",
    "is_ascii_punctuation",
    "is_ascii_whitespace",
    "is_empty",
    "is_none",
    "is_numeric",
    "is_some",
    "is_whitespace",
    "iter",
    "last",
    "len",
    "lines",
    "next",
    "next_back",
    "nth",
    "peek",
    "peekable",
    "position",
    "rev",
    "skip",
    "skip_while",
    "split",
    "split_whitespace",
    "starts_with",
    "step_by",
    "strip_prefix",
    "strip_suffix",
    "take",
    "take_while",
    "to_digit",
    "to_owned",
    "to_string",
    "to_vec",
    "trim",
    "trim_end",
    "trim_end_matches",
    "trim_matches",
    "trim_start",
    "trim_start_matches",
    "unwrap",
];

/// Where in the text the compared character sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Position {
    /// A loop, a closure or a moving index picks it.
    Any,
    Byte(usize),
    /// A moving index that starts at this byte picks it.
    From(usize),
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

/// The origin of `operand` where `owner` compares it with `literal`.
pub(super) fn text_origin(
    owner: &FunctionSummary,
    operand: &str,
    literal: &str,
) -> Option<(String, Position)> {
    let parse = parse_clean_source_file_memoized(owner.body.as_str())?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let walk = Walk::new(&function)?;
    let mut found = None;
    for side in compared(&walk.body, operand, literal) {
        let (Some(parameter), View::Element(position)) = walk.expression(&side, &mut Vec::new())?
        else {
            return None;
        };
        // The same comparison may be written twice; both must agree.
        let origin = (parameter, position);
        if found.get_or_insert_with(|| origin.clone()) != &origin {
            return None;
        }
    }
    found
}

/// Every `operand` side of a comparison with `literal` in `body`.
fn compared(body: &SyntaxNode, operand: &str, literal: &str) -> Vec<ast::Expr> {
    let plain = |text: &str| -> String { text.split_whitespace().collect() };
    let (operand, literal) = (plain(super::bare_operand(operand)), plain(literal));
    let reads = |side: &ast::Expr, wanted: &str| {
        plain(super::bare_operand(&side.syntax().text().to_string())) == wanted
    };
    body.descendants()
        .filter_map(ast::BinExpr::cast)
        .filter(|comparison| matches!(comparison.op_kind(), Some(ast::BinaryOp::CmpOp(_))))
        .filter_map(|comparison| {
            let (left, right) = (comparison.lhs()?, comparison.rhs()?);
            if reads(&left, &operand) && reads(&right, &literal) {
                Some(left)
            } else if reads(&right, &operand) && reads(&left, &literal) {
                Some(right)
            } else {
                None
            }
        })
        .collect()
}

struct Walk {
    texts: Vec<ast::IdentPat>,
    body: SyntaxNode,
    /// Each binding of a name in the signature and the body, with the range
    /// it is visible in.
    bindings: HashMap<String, Vec<(ast::IdentPat, TextRange)>>,
    uses: HashMap<String, Vec<ast::PathExpr>>,
    /// Every name some macro may rebind or change.
    opaque: Vec<String>,
    /// Names a macro that only reads mentions.
    printed: Vec<String>,
    left: Cell<usize>,
}

impl Walk {
    fn new(function: &ast::Fn) -> Option<Self> {
        let body = function.body()?.syntax().clone();
        let mut walk = Walk {
            texts: text_parameters(function),
            bindings: HashMap::new(),
            uses: HashMap::new(),
            opaque: Vec::new(),
            printed: Vec::new(),
            left: Cell::new(NAME_READS),
            body,
        };
        for node in function.syntax().descendants() {
            if let Some(pattern) = ast::IdentPat::cast(node.clone()) {
                // `ref mut` may change what it is bound from.
                if pattern.ref_token().is_some() && pattern.mut_token().is_some() {
                    return None;
                }
                let name = pattern.name()?.text().to_string();
                let scope = scope(&pattern)?;
                walk.bindings
                    .entry(name)
                    .or_default()
                    .push((pattern, scope));
            } else if let Some(path) = ast::PathExpr::cast(node.clone()) {
                if let Some(name) = single_name(&path) {
                    walk.uses.entry(name).or_default().push(path);
                }
            } else if node.kind() == SyntaxKind::CONST || node.kind() == SyntaxKind::STATIC {
                let named = node.children().find_map(ast::Name::cast);
                walk.opaque
                    .extend(named.map(|name| name.text().to_string()));
            } else if node.kind() == SyntaxKind::TOKEN_TREE {
                let reads = node
                    .parent()
                    .and_then(ast::MacroCall::cast)
                    .is_some_and(|call| {
                        call.path().is_some_and(|path| {
                            READING_MACROS.contains(&path.syntax().text().to_string().as_str())
                        })
                    });
                let nested = node
                    .parent()
                    .is_some_and(|parent| parent.kind() == node.kind());
                if !nested {
                    let names = node
                        .descendants_with_tokens()
                        .filter_map(|element| element.into_token())
                        .filter(|token| token.kind() == SyntaxKind::IDENT)
                        .map(|token| token.text().to_string());
                    if reads {
                        walk.printed.extend(names);
                    } else {
                        walk.opaque.extend(names);
                    }
                }
            }
        }
        Some(walk)
    }

    /// The binding `path` names: the last one written before it whose scope
    /// holds it.
    fn binding_of(&self, path: &ast::PathExpr) -> Option<&ast::IdentPat> {
        let at = path.syntax().text_range();
        self.bindings
            .get(&single_name(path)?)?
            .iter()
            .filter(|(_, scope)| scope.contains_range(at))
            .map(|(pattern, _)| pattern)
            .max_by_key(|pattern| pattern.syntax().text_range().start())
    }

    fn expression(&self, expr: &ast::Expr, open: &mut Vec<ast::IdentPat>) -> Option<Origin> {
        match expr {
            ast::Expr::PathExpr(path) => self.name(path, open),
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

    fn method(&self, call: &ast::MethodCallExpr, open: &mut Vec<ast::IdentPat>) -> Option<Origin> {
        let receiver = call.receiver()?;
        let (parameter, view) = self.expression(&receiver, open)?;
        let mut arguments = call.arg_list()?.args();
        let argument = arguments.next();
        let method = call.name_ref()?.text().to_string();
        let advanced = |at_start: Position| match view {
            View::Chars if at_start == Position::Byte(0) => Some(View::Element(Position::Char(0))),
            View::Text | View::Chars | View::Bytes => Some(View::Element(at_start)),
            View::Part if self.advances(&receiver) => Some(View::Element(Position::Any)),
            View::Pairs if self.advances(&receiver) => Some(View::Pair),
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
            // Only the outer blanks, or no character, are lost. `skip`,
            // `take` or `strip_prefix` may drop the very character.
            ("trim" | "trim_start" | "trim_end" | "lines" | "split_whitespace" | "rev", None) => {
                match view {
                    View::Pair => return None,
                    View::Pairs => View::Pairs,
                    _ => View::Part,
                }
            }
            _ => return None,
        };
        Some((parameter, view))
    }

    /// The element of `origin` at `index`.
    fn element_at(&self, (parameter, view): Origin, index: &ast::Expr) -> Option<Origin> {
        let whole = matches!(view, View::Text | View::Chars | View::Bytes);
        let element = match index {
            // A slice may leave the very character out. Only `[..]` keeps all
            // of it, and `rest = &rest[1..]` in a loop is a cursor that
            // moves on.
            ast::Expr::RangeExpr(range)
                if (whole || view == View::Part)
                    && range.end().is_none()
                    && (range.start().is_none()
                        || (parameter.is_none()
                            && loops_around(range.syntax()).next().is_some())) =>
            {
                View::Part
            }
            ast::Expr::Literal(_) if whole => {
                let at = number(index)?;
                View::Element(if view == View::Chars {
                    Position::Char(at)
                } else {
                    Position::Byte(at)
                })
            }
            ast::Expr::PathExpr(path) if whole || view == View::Part => {
                match (self.first_index(path)?, whole) {
                    (0, _) => View::Element(Position::Any),
                    (first, true) => View::Element(Position::From(first)),
                    _ => return None,
                }
            }
            _ => return None,
        };
        Some((parameter, element))
    }

    /// Whether `receiver` is a `mut` name bound outside a loop that reads it
    /// again and again, so each read may give another character.
    fn advances(&self, receiver: &ast::Expr) -> bool {
        let ast::Expr::PathExpr(path) = receiver else {
            return false;
        };
        self.binding_of(path).is_some_and(|binding| {
            binding.mut_token().is_some()
                && loops_around(path.syntax()).any(|body| !holds(&body, binding.syntax()))
        })
    }

    /// The first value of the index `path`, when it moves up from there to an
    /// end that is no fixed number: `for i in 1..n`, or `i += 1` in a loop
    /// around the read.
    fn first_index(&self, path: &ast::PathExpr) -> Option<usize> {
        let binding = self.binding_of(path)?;
        let (outer, holder) = whole_pattern(binding)?;
        if outer.syntax() != binding.syntax() {
            return None;
        }
        if let Some(repeated) = ast::ForExpr::cast(holder.clone()) {
            let ast::Expr::RangeExpr(range) = repeated.iterable()? else {
                return None;
            };
            let bounded = matches!(range.end(), Some(ast::Expr::Literal(_)));
            return (!bounded).then(|| number(&range.start()?))?;
        }
        let first = number(&ast::LetStmt::cast(holder)?.initializer()?)?;
        let name = single_name(path)?;
        loops_around(path.syntax())
            .filter(|body| !holds(body, binding.syntax()))
            .any(|body| {
                self.uses.get(&name).into_iter().flatten().any(|other| {
                    holds(&body, other.syntax())
                        && self.binding_of(other) == Some(binding)
                        && matches!(assignment_of(other), Some((Some(ast::ArithOp::Add), _)))
                })
            })
            .then_some(first)
    }

    /// What the name `path` holds: the parameter itself, or what its binding
    /// and every assignment of it give.
    fn name(&self, path: &ast::PathExpr, open: &mut Vec<ast::IdentPat>) -> Option<Origin> {
        self.left.set(self.left.get().checked_sub(1)?);
        let name = single_name(path)?;
        let binding = self.binding_of(path)?.clone();
        if self.opaque.contains(&name) {
            return None;
        }
        if open.contains(&binding) {
            return Some((None, View::Part));
        }
        let changes = binding.mut_token().is_some();
        let mut origins = Vec::new();
        open.push(binding.clone());
        origins.push(if self.texts.contains(&binding) {
            Some((Some(name.clone()), View::Text))
        } else {
            self.bound(&binding, &name, open)
        });
        if changes {
            if self.printed.contains(&name) {
                return None;
            }
            for other in self.uses.get(&name).into_iter().flatten() {
                if self.binding_of(other) != Some(&binding) {
                    continue;
                }
                match assignment_of(other) {
                    Some((None, value)) => origins.push(self.expression(&value, open)),
                    Some((Some(_), _)) => return None,
                    None if only_read(other) => {}
                    None => return None,
                }
            }
        }
        open.pop();
        let mut found: Option<Origin> = None;
        for origin in origins {
            let (parameter, view) = origin?;
            found = Some(match found {
                None => (parameter, view),
                Some((known, held)) => {
                    let parameter = match (known, parameter) {
                        (Some(known), Some(other)) if known != other => return None,
                        (known, other) => known.or(other),
                    };
                    (parameter, joined(held, view)?)
                }
            });
        }
        // A named iterator may have moved before it is read again.
        found.map(|(parameter, view)| match view {
            View::Chars | View::Bytes if changes => (parameter, View::Part),
            _ => (parameter, view),
        })
    }

    /// What the binding `pattern` of `name` holds when it is made.
    fn bound(
        &self,
        pattern: &ast::IdentPat,
        name: &str,
        open: &mut Vec<ast::IdentPat>,
    ) -> Option<Origin> {
        let (outer, holder) = whole_pattern(pattern)?;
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

fn number(expr: &ast::Expr) -> Option<usize> {
    let ast::Expr::Literal(literal) = expr else {
        return None;
    };
    let ast::LiteralKind::IntNumber(number) = literal.kind() else {
        return None;
    };
    usize::try_from(number.value().ok()?).ok()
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

/// The view of a name that holds either one.
fn joined(held: View, view: View) -> Option<View> {
    match (held, view) {
        (held, view) if held == view => Some(held),
        (View::Element(held), View::Element(view)) => {
            (held == Position::Any || view == Position::Any).then_some(View::Element(Position::Any))
        }
        (View::Element(_) | View::Pair | View::Pairs, _)
        | (_, View::Element(_) | View::Pair | View::Pairs) => None,
        _ => Some(View::Part),
    }
}

/// The range `pattern`'s name is visible in.
fn scope(pattern: &ast::IdentPat) -> Option<TextRange> {
    let (_, holder) = whole_pattern(pattern)?;
    let after = |end: TextRange| {
        let start = holder.text_range().end();
        (start <= end.end()).then(|| TextRange::new(start, end.end()))
    };
    if ast::LetStmt::can_cast(holder.kind()) {
        return after(holder.parent()?.text_range());
    }
    if ast::LetExpr::can_cast(holder.kind()) {
        let user = holder.ancestors().find(|node| {
            ast::IfExpr::can_cast(node.kind())
                || ast::WhileExpr::can_cast(node.kind())
                || ast::MatchArm::can_cast(node.kind())
        })?;
        return after(match ast::IfExpr::cast(user.clone()) {
            Some(chosen) => chosen.then_branch()?.syntax().text_range(),
            None => user.text_range(),
        });
    }
    if let Some(repeated) = ast::ForExpr::cast(holder.clone()) {
        return Some(repeated.loop_body()?.syntax().text_range());
    }
    if ast::Param::can_cast(holder.kind()) {
        return Some(holder.parent()?.parent()?.text_range());
    }
    Some(holder.text_range())
}

/// The whole pattern `pattern` is part of, and what holds that pattern.
fn whole_pattern(pattern: &ast::IdentPat) -> Option<(ast::Pat, SyntaxNode)> {
    let mut outer = ast::Pat::IdentPat(pattern.clone());
    loop {
        let parent = outer.syntax().parent()?;
        // `Point { x: c }` puts a field between the two patterns.
        let next = parent
            .ancestors()
            .take_while(|node| {
                ast::Pat::can_cast(node.kind())
                    || ast::RecordPatField::can_cast(node.kind())
                    || ast::RecordPatFieldList::can_cast(node.kind())
            })
            .find_map(ast::Pat::cast);
        match next {
            Some(next) => outer = next,
            None => return Some((outer, parent)),
        }
    }
}

fn holds(outer: &SyntaxNode, inner: &SyntaxNode) -> bool {
    outer.text_range().contains_range(inner.text_range())
}

/// The repeated part of every loop around `node`.
fn loops_around(node: &SyntaxNode) -> impl Iterator<Item = SyntaxNode> + '_ {
    node.ancestors().filter_map(move |outer| {
        if let Some(repeated) = ast::ForExpr::cast(outer.clone()) {
            let body = repeated.loop_body()?.syntax().clone();
            return holds(&body, node).then_some(body);
        }
        (ast::WhileExpr::can_cast(outer.kind()) || ast::LoopExpr::can_cast(outer.kind()))
            .then_some(outer)
    })
}

/// The operator and the value of `path = value` or `path += value`.
fn assignment_of(path: &ast::PathExpr) -> Option<(Option<ast::ArithOp>, ast::Expr)> {
    let assignment = path.syntax().parent().and_then(ast::BinExpr::cast)?;
    let Some(ast::BinaryOp::Assignment { op }) = assignment.op_kind() else {
        return None;
    };
    (assignment.lhs()?.syntax() == path.syntax()).then(|| Some((op, assignment.rhs()?)))?
}

/// Whether this use of a `mut` name leaves the value as it was, apart from
/// an iterator moving forward.
fn only_read(path: &ast::PathExpr) -> bool {
    let mut place = path.syntax().clone();
    let mut is_place = true;
    while let Some(parent) = place.parent() {
        if ast::Stmt::can_cast(parent.kind()) || ast::StmtList::can_cast(parent.kind()) {
            break;
        }
        if let Some(assignment) = ast::BinExpr::cast(parent.clone()) {
            // `b[0] = x`, `(a, b) = (b, a)`, `*b = x`.
            if matches!(assignment.op_kind(), Some(ast::BinaryOp::Assignment { .. }))
                && assignment
                    .lhs()
                    .is_some_and(|lhs| holds(lhs.syntax(), &place))
            {
                return false;
            }
            is_place = false;
        } else if let Some(index) = ast::IndexExpr::cast(parent.clone()) {
            // `out[i] = x` only reads `i`.
            if index
                .index()
                .is_some_and(|index| holds(index.syntax(), &place))
            {
                return true;
            }
        } else if let Some(call) = ast::MethodCallExpr::cast(parent.clone()) {
            if is_place && !call.name_ref().is_some_and(|name| reads(name.text())) {
                return false;
            }
            is_place = false;
        } else if let Some(reference) = ast::RefExpr::cast(parent.clone()) {
            if is_place && reference.mut_token().is_some() {
                return false;
            }
            is_place = false;
        } else if ast::ArgList::can_cast(parent.kind()) {
            return true;
        } else if !(ast::ParenExpr::can_cast(parent.kind())
            || ast::FieldExpr::can_cast(parent.kind())
            || ast::PrefixExpr::can_cast(parent.kind())
            || ast::TupleExpr::can_cast(parent.kind())
            || ast::ArrayExpr::can_cast(parent.kind()))
        {
            break;
        }
        place = parent;
    }
    true
}

fn reads(method: &str) -> bool {
    READING_METHODS.contains(&method)
}

/// The parameters that are a text: `&str`, `&[u8]`, `String`, `Vec<u8>`.
fn text_parameters(function: &ast::Fn) -> Vec<ast::IdentPat> {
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
                if reference.mut_token().is_some() {
                    return None;
                }
                ty = reference.ty()?;
            }
            let ty: String = ty.syntax().text().to_string().split_whitespace().collect();
            matches!(ty.as_str(), "str" | "[u8]" | "String" | "Vec<u8>").then_some(name)
        })
        .collect()
}

fn single_name(path: &ast::PathExpr) -> Option<String> {
    Some(path.path()?.as_single_name_ref()?.text().to_string())
}

/// An arm that gives no value.
fn leaves(expr: &ast::Expr) -> bool {
    matches!(
        expr,
        ast::Expr::ReturnExpr(_) | ast::Expr::BreakExpr(_) | ast::Expr::ContinueExpr(_)
    )
}

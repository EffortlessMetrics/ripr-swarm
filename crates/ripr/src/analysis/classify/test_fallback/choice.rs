//! What a changed condition chooses between, for [`super`].
//!
//! `if n > 10 { return Some(5); } None` gives `5` or the test's fallback, so
//! `assert_eq!(find(10).unwrap_or(0), 0)` fails on the version that takes the
//! other side. Only values that are literals, unit variants or a plain
//! parameter the call fills with a literal are compared. Anything else gives
//! no answer.

use super::super::context::ProbeContext;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use crate::domain::ProbeFamily;
use ra_ap_syntax::ast::{self, HasArgList, HasLoopBody, HasName};
use ra_ap_syntax::{AstNode, SyntaxNode, TextRange};

/// Macros that build a value and never leave the function.
const VALUE_MACROS: &[&str] = &["format", "matches", "vec"];

/// The results on each side of the one changed condition of a function.
pub(in crate::analysis) struct ChoiceOutcomes {
    owner: String,
    parameters: Vec<Option<String>>,
    taken: Vec<Outcome>,
    skipped: Vec<Outcome>,
}

#[derive(Debug, PartialEq)]
enum Outcome {
    Success(ast::Expr),
    Failure(Option<ast::Expr>),
}

/// A value whose equality with another can be read from the text.
#[derive(Clone, Debug, PartialEq)]
enum Known {
    Int(i128),
    Bool(bool),
    Text(String),
    Variant(String, String),
}

/// What the operand compares for one outcome.
enum Compared {
    Fallback,
    Value(Known),
}

impl ChoiceOutcomes {
    pub(in crate::analysis) fn of(context: &ProbeContext<'_>) -> Option<Self> {
        if context.probe.family != ProbeFamily::Predicate || context.probe.before.is_none() {
            return None;
        }
        let owner = context.owner_fn?;
        let at = context.probe.location.line.checked_sub(owner.start_line)?;
        Self::read(&owner.body, at)
    }

    /// The outcomes of the condition on line `at` of the function `text`.
    fn read(text: &str, at: usize) -> Option<Self> {
        let parse = parse_clean_source_file_memoized(text)?;
        let function = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        let body = function.body()?;
        if hides_an_exit(body.syntax()) {
            return None;
        }
        let branch = body
            .syntax()
            .descendants()
            .filter_map(ast::IfExpr::cast)
            .filter(|branch| {
                branch
                    .condition()
                    .is_some_and(|condition| covers_line(text, condition.syntax(), at))
            })
            .last()?;
        if branch
            .condition()?
            .syntax()
            .descendants()
            .any(|node| ast::LetExpr::can_cast(node.kind()))
        {
            return None;
        }
        let then = branch.then_branch()?;
        let mut exits = Vec::new();
        for returned in body
            .syntax()
            .descendants()
            .filter_map(ast::ReturnExpr::cast)
        {
            exits.push(returned.expr()?);
        }
        results(&ast::Expr::BlockExpr(body.clone()), &mut exits);
        let inside = |range: TextRange| then.syntax().text_range().contains_range(range);
        let start = branch.syntax().text_range().start();
        let (mut taken, mut skipped) = (Vec::new(), Vec::new());
        for exit in exits {
            let range = exit.syntax().text_range();
            if inside(range) {
                taken.push(outcome(exit)?);
            } else if range.start() > start {
                skipped.push(outcome(exit)?);
            }
        }
        (leaves(&then, &body) && !taken.is_empty() && !skipped.is_empty()).then(|| Self {
            owner: function
                .name()
                .map(|name| name.text().trim_start_matches("r#").to_string())
                .unwrap_or_default(),
            parameters: parameters(&function),
            taken,
            skipped,
        })
    }

    /// Whether `value`, a call of the owner read with the fallback `own`,
    /// never compares the same value on both sides of the condition.
    pub(super) fn separates(&self, value: &ast::Expr, own: &ast::Expr) -> bool {
        self.compared_values_differ(value, own).unwrap_or(false)
    }

    fn compared_values_differ(&self, value: &ast::Expr, own: &ast::Expr) -> Option<bool> {
        let ast::Expr::MethodCallExpr(unwrap) = value else {
            return None;
        };
        let own = known(own)?;
        let (taken, skipped) = (
            self.compared(&self.taken, &unwrap.receiver()?)?,
            self.compared(&self.skipped, &unwrap.receiver()?)?,
        );
        Some(taken.iter().all(|taken| {
            skipped.iter().all(|skipped| match (taken, skipped) {
                (Compared::Fallback, Compared::Fallback) => false,
                (Compared::Value(value), Compared::Fallback)
                | (Compared::Fallback, Compared::Value(value)) => value.differs(&own),
                (Compared::Value(taken), Compared::Value(skipped)) => taken.differs(skipped),
            })
        }))
    }

    /// The value behind `receiver.unwrap_or(..)` for each of `outcomes`.
    fn compared(&self, outcomes: &[Outcome], receiver: &ast::Expr) -> Option<Vec<Compared>> {
        let mut call = receiver.clone();
        let mut mapped = None;
        let mut reads_error = false;
        if let Some((inner, closure)) = method(&call, "map") {
            mapped = Some(closure?);
            call = inner;
        }
        if let Some((inner, None)) = method(&call, "err") {
            reads_error = true;
            call = inner;
        } else if let Some((inner, None)) = method(&call, "ok") {
            call = inner;
        }
        let arguments = self.arguments(&call)?;
        outcomes
            .iter()
            .map(|outcome| {
                let value = match (outcome, reads_error) {
                    (Outcome::Success(value), false) | (Outcome::Failure(Some(value)), true) => {
                        value
                    }
                    _ => return Some(Compared::Fallback),
                };
                let value = known(value).or_else(|| self.argument(value, &arguments))?;
                Some(Compared::Value(match &mapped {
                    Some(closure) => apply(closure, value)?,
                    None => value,
                }))
            })
            .collect()
    }

    /// The arguments of `call` when it is one call of the owner.
    fn arguments(&self, call: &ast::Expr) -> Option<Vec<ast::Expr>> {
        let (name, list) = match call {
            ast::Expr::CallExpr(call) => {
                let ast::Expr::PathExpr(callee) = call.expr()? else {
                    return None;
                };
                (callee.path()?.segment()?.name_ref()?, call.arg_list()?)
            }
            ast::Expr::MethodCallExpr(call) => (call.name_ref()?, call.arg_list()?),
            _ => return None,
        };
        (name.text().trim_start_matches("r#") == self.owner).then(|| list.args().collect())
    }

    /// The literal the call passes for a result that is a plain parameter.
    fn argument(&self, value: &ast::Expr, arguments: &[ast::Expr]) -> Option<Known> {
        let name = value.syntax().text().to_string();
        let mut at = self
            .parameters
            .iter()
            .enumerate()
            .filter(|(_, parameter)| parameter.as_deref() == Some(name.as_str()));
        let ((at, _), None) = (at.next()?, at.next()) else {
            return None;
        };
        (arguments.len() == self.parameters.len()).then(|| known(arguments.get(at)?))?
    }
}

impl Known {
    /// Whether the two are different values of one type.
    fn differs(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Int(one), Self::Int(two)) => one != two,
            (Self::Bool(one), Self::Bool(two)) => one != two,
            (Self::Text(one), Self::Text(two)) => one != two,
            (Self::Variant(of, one), Self::Variant(other, two)) => of == other && one != two,
            _ => false,
        }
    }
}

/// Whether some exit of the function is one [`ChoiceOutcomes::read`] would
/// miss, or a value may change between the condition and the exit.
fn hides_an_exit(body: &SyntaxNode) -> bool {
    body.descendants().any(|node| {
        ast::TryExpr::can_cast(node.kind())
            || ast::ClosureExpr::can_cast(node.kind())
            || ast::Item::can_cast(node.kind()) && !ast::MacroCall::can_cast(node.kind())
            || ast::Attr::can_cast(node.kind())
            || ast::BreakExpr::can_cast(node.kind())
            || ast::LoopExpr::cast(node.clone()).is_some_and(|looped| looped.loop_body().is_some())
            || ast::WhileExpr::can_cast(node.kind())
            || ast::ForExpr::can_cast(node.kind())
            || ast::BlockExpr::cast(node.clone()).is_some_and(|block| block.modifier().is_some())
            || ast::MacroCall::cast(node).is_some_and(|call| {
                call.path()
                    .and_then(|path| path.segment()?.name_ref())
                    .is_none_or(|name| !VALUE_MACROS.contains(&name.text().trim()))
            })
    })
}

fn covers_line(text: &str, node: &SyntaxNode, at: usize) -> bool {
    let line = |offset: usize| {
        text.get(..offset)
            .map(|before| before.matches('\n').count())
    };
    let range = node.text_range();
    line(range.start().into()).is_some_and(|first| first <= at)
        && line(range.end().into()).is_some_and(|last| last >= at)
}

/// The expressions `value` may evaluate to, through blocks, `if` and `match`.
fn results(value: &ast::Expr, found: &mut Vec<ast::Expr>) {
    match value {
        ast::Expr::BlockExpr(block) => {
            if let Some(tail) = block.stmt_list().and_then(|list| list.tail_expr()) {
                results(&tail, found);
            }
        }
        ast::Expr::IfExpr(branch) => {
            if let Some(then) = branch.then_branch() {
                results(&ast::Expr::BlockExpr(then), found);
            }
            match branch.else_branch() {
                Some(ast::ElseBranch::Block(other)) => {
                    results(&ast::Expr::BlockExpr(other), found);
                }
                Some(ast::ElseBranch::IfExpr(other)) => {
                    results(&ast::Expr::IfExpr(other), found);
                }
                None => {}
            }
        }
        ast::Expr::MatchExpr(choice) => {
            for arm in choice
                .match_arm_list()
                .into_iter()
                .flat_map(|arms| arms.arms())
            {
                if let Some(value) = arm.expr() {
                    results(&value, found);
                }
            }
        }
        // Counted with the other `return` expressions.
        ast::Expr::ReturnExpr(_) => {}
        value => found.push(value.clone()),
    }
}

/// Whether running `then` always ends the function `body`.
fn leaves(then: &ast::BlockExpr, body: &ast::BlockExpr) -> bool {
    let Some(list) = then.stmt_list() else {
        return false;
    };
    let last = list.tail_expr().or_else(|| match list.statements().last() {
        Some(ast::Stmt::ExprStmt(last)) => last.expr(),
        _ => None,
    });
    if matches!(last, Some(ast::Expr::ReturnExpr(_))) {
        return true;
    }
    let mut ends = Vec::new();
    results(&ast::Expr::BlockExpr(body.clone()), &mut ends);
    list.tail_expr().is_some_and(|tail| {
        let mut own = Vec::new();
        results(&tail, &mut own);
        !own.is_empty() && own.iter().all(|value| ends.contains(value))
    })
}

fn outcome(value: ast::Expr) -> Option<Outcome> {
    match &value {
        ast::Expr::PathExpr(path) if path.syntax().text() == "None" => Some(Outcome::Failure(None)),
        ast::Expr::CallExpr(call) => {
            let callee = call.expr()?.syntax().text().to_string();
            let mut arguments = call.arg_list()?.args();
            let (payload, None) = (arguments.next()?, arguments.next()) else {
                return None;
            };
            match callee.as_str() {
                "Some" | "Ok" => Some(Outcome::Success(payload)),
                "Err" => Some(Outcome::Failure(Some(payload))),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Each parameter but `self`, by name when nothing in the body can change it.
fn parameters(function: &ast::Fn) -> Vec<Option<String>> {
    let names: Vec<String> = function
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter_map(|pattern| Some(pattern.name()?.text().to_string()))
        .collect();
    function
        .param_list()
        .into_iter()
        .flat_map(|list| list.params())
        .map(|parameter| {
            let Some(ast::Pat::IdentPat(pattern)) = parameter.pat() else {
                return None;
            };
            let name = pattern.name()?.text().to_string();
            (pattern.mut_token().is_none()
                && pattern.ref_token().is_none()
                && names.iter().filter(|other| **other == name).count() == 1)
                .then_some(name)
        })
        .collect()
}

/// `receiver` and the one closure of `receiver.name(|v| ..)`, or `receiver`
/// of `receiver.name()`.
fn method(value: &ast::Expr, name: &str) -> Option<(ast::Expr, Option<ast::ClosureExpr>)> {
    let ast::Expr::MethodCallExpr(call) = value else {
        return None;
    };
    if call.name_ref()?.text().trim() != name {
        return None;
    }
    let mut arguments = call.arg_list()?.args();
    let closure = match (arguments.next(), arguments.next()) {
        (None, _) => None,
        (Some(ast::Expr::ClosureExpr(closure)), None) => Some(closure),
        _ => return None,
    };
    Some((call.receiver()?, closure))
}

/// `value` after a closure such as `|v| v + 1`.
fn apply(closure: &ast::ClosureExpr, value: Known) -> Option<Known> {
    let mut parameters = closure.param_list()?.params();
    let (parameter, None) = (parameters.next()?, parameters.next()) else {
        return None;
    };
    let name = parameter.pat()?.syntax().text().to_string();
    let read = |side: ast::Expr| {
        if side.syntax().text() == name.as_str() {
            return Some(value.clone());
        }
        known(&side)
    };
    let body = closure.body()?;
    let ast::Expr::BinExpr(pair) = &body else {
        return read(body);
    };
    let (Known::Int(left), Known::Int(right)) = (read(pair.lhs()?)?, read(pair.rhs()?)?) else {
        return None;
    };
    let ast::BinaryOp::ArithOp(op) = pair.op_kind()? else {
        return None;
    };
    match op {
        ast::ArithOp::Add => left.checked_add(right),
        ast::ArithOp::Sub => left.checked_sub(right),
        ast::ArithOp::Mul => left.checked_mul(right),
        _ => None,
    }
    .map(Known::Int)
}

fn known(value: &ast::Expr) -> Option<Known> {
    match value {
        ast::Expr::Literal(literal) => match literal.kind() {
            ast::LiteralKind::IntNumber(number) => {
                Some(Known::Int(i128::try_from(number.value().ok()?).ok()?))
            }
            ast::LiteralKind::Bool(value) => Some(Known::Bool(value)),
            ast::LiteralKind::String(text) => Some(Known::Text(text.value().ok()?.into_owned())),
            _ => None,
        },
        ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(ast::UnaryOp::Neg) => {
            match known(&prefix.expr()?)? {
                Known::Int(value) => Some(Known::Int(-value)),
                _ => None,
            }
        }
        ast::Expr::PathExpr(path) => {
            let path = path.path()?;
            let name = path.segment()?.name_ref()?.text().to_string();
            // An associated constant is written in capitals and may equal
            // another one.
            let is_variant = name.starts_with(|first: char| first.is_uppercase())
                && name.contains(|character: char| character.is_lowercase());
            is_variant.then(|| {
                Some(Known::Variant(
                    path.qualifier()?.syntax().text().to_string(),
                    name,
                ))
            })?
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;

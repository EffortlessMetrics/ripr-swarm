//! #20307: the owner's value on each version when it returns something the
//! integer fold does not hold: a string, a vector, an `Option` or a `Result`.
//!
//! `assert_eq!(tiers(10).len(), 2)` passes on both versions of `if n >= 10 {
//! vec!["bulk", "free-ship"] } else { vec!["std", "paid-ship"] }`: the changed
//! comparison picks another branch, and both branches have two elements. To
//! see that, both returned values have to be read, so the body is run on the
//! call's arguments: `let NAME = EXPR;` statements, `if` statements that
//! return, writes to a local (`out = 2;`, `out += 5;`, `out.push(n);`), and a
//! tail whose taken branch is a value the evaluation reads. Any other
//! statement, and any name the body does not bind, leaves the owner's value
//! unread.

use super::{
    BTreeMap, Operand, Reading, Scalar, Scope, Version, integer, literal_value,
    parse_clean_source_file_memoized, parse_operand, shared_type,
};
use ra_ap_syntax::{
    AstNode, ast,
    ast::{BinaryOp, HasArgList, HasGenericArgs, HasName},
};
use std::collections::BTreeSet;

/// The owner on each version.
pub(super) enum BodyOwner {
    /// Its body, which is run.
    Run {
        current: Body,
        baseline: Body,
        /// The changed expression on each version, when both parse alone.
        edit: Option<(ast::Expr, ast::Expr)>,
    },
    /// What it returns, which the caller worked out.
    Known { current: Operand, baseline: Operand },
}

pub(super) struct Body {
    parameters: Vec<(String, Declared)>,
    returned: Declared,
    block: ast::BlockExpr,
}

/// A type as its values are held: the integer type of a number inside it, and
/// the value `unwrap_or_default` gives for an `Option` that is `None`.
#[derive(Clone, Debug)]
enum Declared {
    Scalar(Scalar),
    Text,
    Maybe(Box<Declared>),
    Outcome(Box<Declared>),
    List(Box<Declared>),
    Other,
}

/// How a block ends for the arguments it is run on.
enum Exit {
    Returned(Operand),
    Tail(Operand),
    /// It ends without a value.
    Through,
}

impl BodyOwner {
    /// `edit` is the baseline and the current text of the changed expression,
    /// which only [`Self::condition_differs`] reads.
    pub(super) fn read(current: &str, baseline: &str, edit: Option<(&str, &str)>) -> Option<Self> {
        Some(Self::Run {
            current: Body::read(current)?,
            baseline: Body::read(baseline)?,
            edit: edit.and_then(|(before, after)| parse_operand(before).zip(parse_operand(after))),
        })
    }

    pub(super) fn known(current: Operand, baseline: Operand) -> Self {
        Self::Known { current, baseline }
    }

    /// What `version` returns, when that is known without running it.
    pub(super) fn known_at(&self, version: Version) -> Option<Operand> {
        match (self, version) {
            (Self::Known { current, .. }, Version::Current) => Some(current.clone()),
            (Self::Known { baseline, .. }, Version::Baseline) => Some(baseline.clone()),
            (Self::Run { .. }, _) => None,
        }
    }

    /// Whether the changed expression is a condition over the parameters that
    /// answers differently on the two versions for `arguments`.
    pub(super) fn condition_differs(&self, reading: &Reading<'_>, arguments: Vec<Operand>) -> bool {
        let Self::Run { current, edit, .. } = self else {
            return false;
        };
        let Some((names, (before, after))) = current.bind(arguments).zip(edit.as_ref()) else {
            return false;
        };
        let answer = |condition: &ast::Expr| match reading.eval(
            condition,
            Version::Current,
            Scope::Owner(&names),
            0,
        ) {
            Some(Operand::Bool(answer)) => Some(answer),
            _ => None,
        };
        answer(before)
            .zip(answer(after))
            .is_some_and(|(before, after)| before != after)
    }

    /// The value `version` returns for `arguments`.
    pub(super) fn at(
        &self,
        reading: &Reading<'_>,
        version: Version,
        arguments: Vec<Operand>,
    ) -> Option<Operand> {
        let body = match (self, version) {
            (Self::Run { current, .. }, Version::Current) => current,
            (Self::Run { baseline, .. }, Version::Baseline) => baseline,
            (Self::Known { .. }, _) => return self.known_at(version),
        };
        let mut names = body.bind(arguments)?;
        match run(reading, version, &body.block, &mut names)? {
            Exit::Returned(value) | Exit::Tail(value) => body.returned.hold(value),
            Exit::Through => None,
        }
    }
}

impl Body {
    /// Each parameter with the argument it holds.
    fn bind(&self, arguments: Vec<Operand>) -> Option<BTreeMap<String, Operand>> {
        if arguments.len() != self.parameters.len() {
            return None;
        }
        let mut names = BTreeMap::new();
        for ((name, declared), argument) in self.parameters.iter().zip(arguments) {
            // Only a scalar or a text parameter is certain to hold the
            // argument's value as the call spells it.
            if !matches!(declared, Declared::Scalar(_) | Declared::Text) {
                return None;
            }
            names.insert(name.clone(), declared.hold(argument)?);
        }
        Some(names)
    }

    fn read(function_text: &str) -> Option<Self> {
        // An attribute in the body can remove a statement or a branch.
        if function_text.contains("#[") || function_text.contains("#![") {
            return None;
        }
        let parse = parse_clean_source_file_memoized(function_text)?;
        let function = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        let list = function.param_list()?;
        if list.self_param().is_some() || function.async_token().is_some() {
            return None;
        }
        let parameters = list
            .params()
            .map(|param| {
                let Some(ast::Pat::IdentPat(pattern)) = param.pat() else {
                    return None;
                };
                if pattern.mut_token().is_some() {
                    return None;
                }
                let name = plain_binding(&pattern)?;
                Some((name, Declared::read(&param.ty()?)))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            parameters,
            returned: Declared::read(&function.ret_type()?.ty()?),
            block: function.body()?,
        })
    }
}

/// The name a plain pattern binds, `mut` or not.
fn plain_binding(pattern: &ast::IdentPat) -> Option<String> {
    if pattern.ref_token().is_some() || pattern.pat().is_some() {
        return None;
    }
    Some(pattern.name()?.text().to_string())
}

impl Declared {
    fn read(ty: &ast::Type) -> Self {
        let text = ty.syntax().text().to_string();
        if let Some(scalar) = Scalar::named(&text) {
            return Self::Scalar(scalar);
        }
        match ty {
            ast::Type::RefType(reference) if reference.mut_token().is_none() => {
                match reference.ty() {
                    Some(inner) if inner.syntax().text() == "str" => Self::Text,
                    _ => Self::Other,
                }
            }
            ast::Type::PathType(path) => {
                let Some(segment) = path.path().and_then(|path| path.segment()) else {
                    return Self::Other;
                };
                let name = segment.name_ref().map(|name| name.text().to_string());
                let payload = || {
                    let argument = segment.generic_arg_list()?.generic_args().next()?;
                    let ast::GenericArg::TypeArg(argument) = argument else {
                        return None;
                    };
                    Some(Box::new(Self::read(&argument.ty()?)))
                };
                match (name.as_deref(), payload()) {
                    (Some("String"), None) => Self::Text,
                    (Some("Option"), Some(payload)) => Self::Maybe(payload),
                    (Some("Result"), Some(payload)) => Self::Outcome(payload),
                    (Some("Vec"), Some(payload)) => Self::List(payload),
                    _ => Self::Other,
                }
            }
            _ => Self::Other,
        }
    }

    /// `value` as this type holds it. `None` when a number does not fit.
    fn hold(&self, value: Operand) -> Option<Operand> {
        Some(match (self, value) {
            (Self::Scalar(Scalar::Int(ty)), Operand::Int { value, ty: given }) => {
                integer(value, shared_type(given, Some(ty))?)?
            }
            (Self::Scalar(Scalar::Bool), value @ Operand::Bool(_))
            | (Self::Text, value @ Operand::Text(_)) => value,
            (Self::Scalar(_) | Self::Text, _) => return None,
            (Self::Maybe(payload), Operand::Maybe(None)) => match payload.default_value() {
                Some(default) => Operand::Empty(Box::new(default)),
                None => Operand::Maybe(None),
            },
            (Self::Maybe(payload), Operand::Maybe(Some(value))) => {
                Operand::Maybe(Some(Box::new(payload.hold(*value)?)))
            }
            (Self::Outcome(payload), Operand::Outcome(Ok(value))) => {
                Operand::Outcome(Ok(Box::new(payload.hold(*value)?)))
            }
            (Self::List(element), Operand::Vector(values)) => Operand::Vector(
                values
                    .into_iter()
                    .map(|value| element.hold(value))
                    .collect::<Option<_>>()?,
            ),
            (_, value) => value,
        })
    }

    fn default_value(&self) -> Option<Operand> {
        match self {
            Self::Scalar(Scalar::Int(ty)) => integer(0, Some(ty)),
            Self::Scalar(Scalar::Bool) => Some(Operand::Bool(false)),
            Self::Text => Some(Operand::Text(String::new())),
            Self::List(_) => Some(Operand::Vector(Vec::new())),
            Self::Maybe(_) | Self::Outcome(_) | Self::Other => None,
        }
    }
}

/// Run a block inside the one that holds `outer`: what it writes to a local of
/// that block stays, and what it binds itself does not.
fn run_inside(
    reading: &Reading<'_>,
    version: Version,
    block: &ast::BlockExpr,
    outer: &mut BTreeMap<String, Operand>,
) -> Option<Exit> {
    let bound = block
        .stmt_list()?
        .statements()
        .filter_map(|statement| match statement {
            ast::Stmt::LetStmt(binding) => match binding.pat()? {
                ast::Pat::IdentPat(pattern) => plain_binding(&pattern),
                _ => None,
            },
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    // A write before the name is bound again would be lost here.
    if bound.iter().any(|name| outer.contains_key(name)) {
        return None;
    }
    let mut names = outer.clone();
    let exit = run(reading, version, block, &mut names)?;
    names.retain(|name, _| outer.contains_key(name));
    *outer = names;
    Some(exit)
}

/// Run a block on the values in `names`.
fn run(
    reading: &Reading<'_>,
    version: Version,
    block: &ast::BlockExpr,
    names: &mut BTreeMap<String, Operand>,
) -> Option<Exit> {
    if block.modifier().is_some() {
        return None;
    }
    let statements = block.stmt_list()?;
    for statement in statements.statements() {
        match statement {
            ast::Stmt::LetStmt(binding) => {
                let ast::Pat::IdentPat(pattern) = binding.pat()? else {
                    return None;
                };
                if binding.let_else().is_some() {
                    return None;
                }
                let value =
                    reading.eval(&binding.initializer()?, version, Scope::Owner(names), 0)?;
                let value = match binding.ty() {
                    Some(ty) => Declared::read(&ty).hold(value)?,
                    None => value,
                };
                names.insert(plain_binding(&pattern)?, value);
            }
            ast::Stmt::ExprStmt(statement) => {
                match end(reading, version, &statement.expr()?, names)? {
                    exit @ Exit::Returned(_) => return Some(exit),
                    Exit::Tail(_) | Exit::Through => {}
                }
            }
            ast::Stmt::Item(_) => return None,
        }
    }
    match statements.tail_expr() {
        Some(tail) => end(reading, version, &tail, names),
        None => Some(Exit::Through),
    }
}

/// How one statement or tail expression ends.
fn end(
    reading: &Reading<'_>,
    version: Version,
    expr: &ast::Expr,
    names: &mut BTreeMap<String, Operand>,
) -> Option<Exit> {
    if let Some((name, value)) = written(reading, version, expr, names) {
        names.insert(name, value?);
        return Some(Exit::Through);
    }
    let eval = |expr: &ast::Expr| reading.eval(expr, version, Scope::Owner(names), 0);
    match expr {
        ast::Expr::ReturnExpr(returned) => Some(Exit::Returned(eval(&returned.expr()?)?)),
        ast::Expr::BlockExpr(block) => run_inside(reading, version, block, names),
        ast::Expr::IfExpr(branch) => {
            let Operand::Bool(taken) = eval(&branch.condition()?)? else {
                return None;
            };
            if taken {
                return run_inside(reading, version, &branch.then_branch()?, names);
            }
            match branch.else_branch() {
                None => Some(Exit::Through),
                Some(ast::ElseBranch::Block(block)) => run_inside(reading, version, &block, names),
                Some(ast::ElseBranch::IfExpr(nested)) => {
                    end(reading, version, &ast::Expr::IfExpr(nested), names)
                }
            }
        }
        other => eval(other).map(Exit::Tail),
    }
}

/// The local that the statement `expr` writes, with its value afterwards:
/// `out = 2`, `out += 5`, `out.push(n)`, `out.push_str("b")`. The inner `None`
/// when that value is not read; the outer when `expr` is no such write.
fn written(
    reading: &Reading<'_>,
    version: Version,
    expr: &ast::Expr,
    names: &BTreeMap<String, Operand>,
) -> Option<(String, Option<Operand>)> {
    let eval = |expr: Option<ast::Expr>| reading.eval(&expr?, version, Scope::Owner(names), 0);
    let local = |expr: Option<ast::Expr>| {
        let ast::Expr::PathExpr(path) = expr? else {
            return None;
        };
        let name = path.path()?.as_single_name_ref()?.text().to_string();
        let held = names.get(&name)?.clone();
        Some((name, held))
    };
    match expr {
        ast::Expr::BinExpr(assignment) => {
            let BinaryOp::Assignment { op } = assignment.op_kind()? else {
                return None;
            };
            let (name, held) = local(assignment.lhs())?;
            let value = eval(assignment.rhs()).and_then(|value| match (op, held, value) {
                (None, Operand::Int { ty, .. }, Operand::Int { value, ty: given }) => {
                    integer(value, shared_type(ty, given)?)
                }
                (None, _, value) => Some(value),
                (Some(ast::ArithOp::Add), Operand::Text(text), Operand::Text(more)) => {
                    Some(Operand::Text(text + &more))
                }
                (Some(op), held, value) => reading.binary(BinaryOp::ArithOp(op), held, value),
            });
            Some((name, value))
        }
        ast::Expr::MethodCallExpr(call) => {
            let method = call.name_ref()?.text().to_string();
            if !matches!(method.as_str(), "push" | "push_str") {
                return None;
            }
            let (name, held) = local(call.receiver())?;
            let mut arguments = call.arg_list()?.args();
            let value = match (arguments.next(), arguments.next()) {
                (Some(argument), None) => eval(Some(argument)),
                _ => None,
            };
            let value = match (method.as_str(), held, value) {
                ("push", Operand::Vector(mut values), Some(value)) => {
                    values.push(value);
                    Some(Operand::Vector(values))
                }
                (_, Operand::Text(text), Some(Operand::Text(more))) => {
                    Some(Operand::Text(text + &more))
                }
                _ => None,
            };
            Some((name, value))
        }
        _ => None,
    }
}

/// The value of an expression only a returned value, or a test of one, spells:
/// `None`, `Error::Empty`, `'a'`, `&"a"`, `vec!["a", "b"]`. The outer `None`
/// when `expr` is not one of these.
pub(super) fn standard_value(
    expr: &ast::Expr,
    eval: &dyn Fn(Option<ast::Expr>) -> Option<Operand>,
) -> Option<Option<Operand>> {
    match expr {
        ast::Expr::RefExpr(reference) if reference.mut_token().is_none() => {
            Some(eval(reference.expr()))
        }
        ast::Expr::PathExpr(path) => {
            let text = path.syntax().text().to_string();
            if text == "None" {
                Some(Some(Operand::Maybe(None)))
            } else if text.contains("::") && !text.contains('<') {
                // A constant or a unit variant: one value wherever it is
                // spelled the same way.
                Some(Some(Operand::Path(text)))
            } else {
                None
            }
        }
        ast::Expr::Literal(literal) => match literal.kind() {
            ast::LiteralKind::Char(value) => {
                Some(value.value().ok().map(|value| Operand::Text(value.into())))
            }
            _ => Some(literal_value(literal)),
        },
        ast::Expr::MacroExpr(invocation) => {
            let call = invocation.macro_call()?;
            if call.path()?.syntax().text() != "vec" {
                return None;
            }
            let elements =
                parse_operand(&bracketed(&call.token_tree()?.syntax().text().to_string())?)?;
            Some(match eval(Some(elements)) {
                Some(Operand::List(values)) => Some(Operand::Vector(values)),
                _ => None,
            })
        }
        _ => None,
    }
}

/// `(a, b)`, `{a, b}` and `[a, b]` as an array expression.
fn bracketed(tokens: &str) -> Option<String> {
    let inner = tokens.trim().get(1..tokens.trim().len().checked_sub(1)?)?;
    Some(format!("[{inner}]"))
}

/// `Ok(a)`, `Err(e)`, `String::new()`, `String::from("a")` and `Vec::new()`.
pub(super) fn standard_constructor(path: &str, arguments: &[Operand]) -> Option<Operand> {
    match (path, arguments) {
        ("Ok", [payload]) => Some(Operand::Outcome(Ok(Box::new(payload.clone())))),
        ("Err", [payload]) => Some(Operand::Outcome(Err(Box::new(payload.clone())))),
        ("String::new", []) => Some(Operand::Text(String::new())),
        ("String::from", [text @ Operand::Text(_)]) => Some(text.clone()),
        ("Vec::new", []) => Some(Operand::Vector(Vec::new())),
        _ => None,
    }
}

/// `|| 5`, the fallback of `unwrap_or_else`: a closure that reads nothing.
pub(super) fn constant_closure(expr: &ast::Expr) -> Option<ast::Expr> {
    let ast::Expr::ClosureExpr(closure) = expr else {
        return None;
    };
    if closure.param_list()?.params().next().is_some() || closure.async_token().is_some() {
        return None;
    }
    closure
        .body()
        .filter(|body| matches!(body, ast::Expr::Literal(_)))
}

/// An inherent method of a string, a vector, an `Option` or a `Result`.
pub(super) fn container_method(
    name: &str,
    receiver: &Operand,
    arguments: &[Operand],
) -> Option<Operand> {
    let count = |of: usize| integer(i128::try_from(of).ok()?, Some("usize"));
    let maybe = |value: Option<&Operand>| Operand::Maybe(value.cloned().map(Box::new));
    match (name, receiver, arguments) {
        ("to_string" | "to_owned" | "as_str", Operand::Text(_), []) => Some(receiver.clone()),
        // Case mapping of other text follows the Unicode tables of the
        // toolchain that runs the test.
        ("to_lowercase" | "to_ascii_lowercase", Operand::Text(text), []) if text.is_ascii() => {
            Some(Operand::Text(text.to_ascii_lowercase()))
        }
        ("to_uppercase" | "to_ascii_uppercase", Operand::Text(text), []) if text.is_ascii() => {
            Some(Operand::Text(text.to_ascii_uppercase()))
        }
        ("chars", Operand::Text(text), []) => Some(Operand::Vector(
            text.chars()
                .map(|letter| Operand::Text(letter.into()))
                .collect(),
        )),
        ("contains", Operand::Text(text), [Operand::Text(part)]) => {
            Some(Operand::Bool(text.contains(part.as_str())))
        }
        ("starts_with", Operand::Text(text), [Operand::Text(part)]) => {
            Some(Operand::Bool(text.starts_with(part.as_str())))
        }
        ("ends_with", Operand::Text(text), [Operand::Text(part)]) => {
            Some(Operand::Bool(text.ends_with(part.as_str())))
        }
        ("len", Operand::Vector(values) | Operand::List(values), [])
        | ("count", Operand::Vector(values), []) => count(values.len()),
        ("is_empty", Operand::Vector(values) | Operand::List(values), []) => {
            Some(Operand::Bool(values.is_empty()))
        }
        (
            "iter" | "into_iter" | "to_vec" | "as_slice",
            Operand::Vector(values) | Operand::List(values),
            [],
        ) => Some(Operand::Vector(values.clone())),
        ("first", Operand::Vector(values) | Operand::List(values), []) => {
            Some(maybe(values.first()))
        }
        ("last", Operand::Vector(values) | Operand::List(values), []) => Some(maybe(values.last())),
        ("is_some", Operand::Empty(_), []) => Some(Operand::Bool(false)),
        ("is_none", Operand::Empty(_), []) => Some(Operand::Bool(true)),
        ("unwrap_or_default", Operand::Empty(default), []) => Some(default.as_ref().clone()),
        (
            "unwrap_or_default" | "unwrap_or" | "unwrap_or_else" | "expect",
            Operand::Maybe(Some(value)),
            _,
        )
        | (
            "unwrap_or_default" | "unwrap_or" | "unwrap_or_else" | "expect" | "unwrap",
            Operand::Outcome(Ok(value)),
            _,
        ) => Some(value.as_ref().clone()),
        (
            "unwrap_or" | "unwrap_or_else",
            Operand::Maybe(None) | Operand::Empty(_) | Operand::Outcome(Err(_)),
            [fallback],
        ) => Some(fallback.clone()),
        ("or", Operand::Maybe(Some(_)), [_]) => Some(receiver.clone()),
        ("or", Operand::Maybe(None) | Operand::Empty(_), [other]) => Some(other.clone()),
        ("is_ok", Operand::Outcome(value), []) => Some(Operand::Bool(value.is_ok())),
        ("is_err", Operand::Outcome(value), []) => Some(Operand::Bool(value.is_err())),
        ("ok", Operand::Outcome(value), []) => Some(maybe(value.as_deref().ok())),
        ("unwrap_err", Operand::Outcome(Err(value)), []) => Some(value.as_ref().clone()),
        _ => None,
    }
}

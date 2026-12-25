//! #20307: the owner's value on each version when it returns something the
//! integer fold does not hold: a string, a vector, an `Option`, a `Result` or
//! a struct.
//!
//! `assert_eq!(tiers(10).len(), 2)` passes on both versions of `if n >= 10 {
//! vec!["bulk", "free-ship"] } else { vec!["std", "paid-ship"] }`: the changed
//! comparison picks another branch, and both branches have two elements. To
//! see that, both returned values have to be read, so the body is run on the
//! call's arguments: `let NAME = EXPR;` statements, `if` statements that
//! return, a `match` on literals, and a tail whose taken branch is a value
//! the evaluation reads.
//! Any other statement, and any name the body does not bind, leaves the
//! owner's value unread.

use super::agreement::{Seeds, combinations};
use super::{
    BTreeMap, Operand, Reading, Scalar, Scope, Version, integer, literal_value,
    parse_clean_source_file_memoized, parse_operand, shared_type,
};
use ra_ap_syntax::{AstNode, ast, ast::HasGenericArgs, ast::HasName};

/// The owner's body on each version.
pub(super) struct BodyOwner {
    current: Body,
    baseline: Body,
}

struct Body {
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
    pub(super) fn read(current: &str, baseline: &str) -> Option<Self> {
        Some(Self {
            current: Body::read(current)?,
            baseline: Body::read(baseline)?,
        })
    }

    /// The value `version` returns for `arguments`.
    pub(super) fn at(
        &self,
        reading: &Reading<'_>,
        version: Version,
        arguments: Vec<Operand>,
    ) -> Option<Operand> {
        let body = match version {
            Version::Current => &self.current,
            Version::Baseline => &self.baseline,
        };
        if arguments.len() != body.parameters.len() {
            return None;
        }
        let mut names = BTreeMap::new();
        for ((name, declared), argument) in body.parameters.iter().zip(arguments) {
            // Only a scalar or a text parameter is certain to hold the
            // argument's value as the call spells it.
            if !matches!(declared, Declared::Scalar(_) | Declared::Text) {
                return None;
            }
            names.insert(name.clone(), declared.hold(argument)?);
        }
        match run(reading, version, &body.block, names)? {
            Exit::Returned(value) | Exit::Tail(value) => body.returned.hold(value),
            Exit::Through => None,
        }
    }
}

impl BodyOwner {
    /// Whether the versions take the same parameters and some input gives them
    /// two values. The inputs are the numbers and texts `seeds` spells, and
    /// their neighbors.
    pub(super) fn separates(&self, reading: &Reading<'_>, seeds: &Seeds) -> bool {
        let choices: Option<Vec<Vec<Operand>>> = self
            .current
            .parameters
            .iter()
            .map(|(_, declared)| Some(declared.samples(seeds)).filter(|of| !of.is_empty()))
            .collect();
        choices.is_some_and(|choices| {
            combinations(&choices).any(|arguments| {
                self.at(reading, Version::Current, arguments.clone())
                    .zip(self.at(reading, Version::Baseline, arguments))
                    .is_some_and(|(changed, unchanged)| !changed.same(&unchanged))
            })
        })
    }
}

impl Body {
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

/// The name an immutable plain pattern binds.
fn plain_binding(pattern: &ast::IdentPat) -> Option<String> {
    if pattern.ref_token().is_some() || pattern.mut_token().is_some() || pattern.pat().is_some() {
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

    /// Values of this type to try an owner on.
    fn samples(&self, seeds: &Seeds) -> Vec<Operand> {
        match self {
            Self::Scalar(Scalar::Int(_)) => seeds
                .numbers
                .iter()
                .filter_map(|value| self.hold(integer(*value, None)?))
                .collect(),
            Self::Scalar(Scalar::Bool) => vec![Operand::Bool(false), Operand::Bool(true)],
            Self::Text => seeds.texts.iter().cloned().map(Operand::Text).collect(),
            Self::Maybe(_) | Self::Outcome(_) | Self::List(_) | Self::Other => Vec::new(),
        }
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

/// Run a block on the values in `names`.
fn run(
    reading: &Reading<'_>,
    version: Version,
    block: &ast::BlockExpr,
    mut names: BTreeMap<String, Operand>,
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
                    reading.eval(&binding.initializer()?, version, Scope::Owner(&names), 0)?;
                let value = match binding.ty() {
                    Some(ty) => Declared::read(&ty).hold(value)?,
                    None => value,
                };
                names.insert(plain_binding(&pattern)?, value);
            }
            ast::Stmt::ExprStmt(statement) => {
                match end(reading, version, &statement.expr()?, &names)? {
                    exit @ Exit::Returned(_) => return Some(exit),
                    Exit::Tail(_) | Exit::Through => {}
                }
            }
            ast::Stmt::Item(_) => return None,
        }
    }
    match statements.tail_expr() {
        Some(tail) => end(reading, version, &tail, &names),
        None => Some(Exit::Through),
    }
}

/// How one statement or tail expression ends.
fn end(
    reading: &Reading<'_>,
    version: Version,
    expr: &ast::Expr,
    names: &BTreeMap<String, Operand>,
) -> Option<Exit> {
    let eval = |expr: &ast::Expr| reading.eval(expr, version, Scope::Owner(names), 0);
    match expr {
        ast::Expr::ReturnExpr(returned) => Some(Exit::Returned(eval(&returned.expr()?)?)),
        ast::Expr::BlockExpr(block) => run(reading, version, block, names.clone()),
        ast::Expr::IfExpr(branch) => {
            let Operand::Bool(taken) = eval(&branch.condition()?)? else {
                return None;
            };
            if taken {
                return run(reading, version, &branch.then_branch()?, names.clone());
            }
            match branch.else_branch() {
                None => Some(Exit::Through),
                Some(ast::ElseBranch::Block(block)) => run(reading, version, &block, names.clone()),
                Some(ast::ElseBranch::IfExpr(nested)) => {
                    end(reading, version, &ast::Expr::IfExpr(nested), names)
                }
            }
        }
        ast::Expr::MatchExpr(choice) => {
            let value = eval(&choice.expr()?)?;
            for arm in choice.match_arm_list()?.arms() {
                if arm.guard().is_some() {
                    return None;
                }
                if pattern_takes(&arm.pat()?, &value)? {
                    return end(reading, version, &arm.expr()?, names);
                }
            }
            None
        }
        other => eval(other).map(Exit::Tail),
    }
}

/// Whether a pattern of literals, `|` and `_` takes `value`. `None` for any
/// other pattern: a name binds, or is a constant.
fn pattern_takes(pattern: &ast::Pat, value: &Operand) -> Option<bool> {
    match pattern {
        ast::Pat::WildcardPat(_) => Some(true),
        ast::Pat::LiteralPat(pattern) => {
            let literal = literal_value(&pattern.literal()?)?;
            pattern.minus_token().is_none().then(|| literal.same(value))
        }
        ast::Pat::OrPat(choices) => {
            for choice in choices.pats() {
                if pattern_takes(&choice, value)? {
                    return Some(true);
                }
            }
            Some(false)
        }
        _ => None,
    }
}

/// The value of an expression only a returned value, or a test of one, spells:
/// `None`, `Error::Empty`, `'a'`, `&"a"`, `vec!["a", "b"]`, `Size { w: 1 }`. The outer `None`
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
        // #20934: `Version { major, minor: 4 }`. `..base` takes fields the
        // literal does not spell, and `Self` is a different type in each `impl`.
        ast::Expr::RecordExpr(record) => {
            let name = record.path()?.syntax().text().to_string();
            let list = record.record_expr_field_list()?;
            if name == "Self" || list.dotdot_token().is_some() {
                return Some(None);
            }
            let fields = list
                .fields()
                .map(|field| {
                    let name = field.field_name()?.text().to_string();
                    Some((name, eval(field.expr())?))
                })
                .collect::<Option<BTreeMap<_, _>>>();
            Some(fields.map(|fields| Operand::Record(name, fields)))
        }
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
        ("len" | "count", Operand::Vector(values), []) => count(values.len()),
        ("is_empty", Operand::Vector(values), []) => Some(Operand::Bool(values.is_empty())),
        ("iter" | "into_iter" | "to_vec" | "as_slice", Operand::Vector(_), []) => {
            Some(receiver.clone())
        }
        ("first", Operand::Vector(values), []) => Some(maybe(values.first())),
        ("last", Operand::Vector(values), []) => Some(maybe(values.last())),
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

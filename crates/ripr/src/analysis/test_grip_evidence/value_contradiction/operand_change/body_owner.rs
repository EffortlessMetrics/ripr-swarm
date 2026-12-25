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
use super::float::Width;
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

/// One function's body, with what it declares.
pub(super) struct Body {
    is_method: bool,
    parameters: Vec<(String, Declared)>,
    returned: Declared,
    block: ast::BlockExpr,
}

/// A type as its values are held: the integer type of a number inside it, and
/// the value `unwrap_or_default` gives for an `Option` that is `None`.
#[derive(Clone, Debug)]
pub(super) enum Declared {
    Scalar(Scalar),
    Float(Width),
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
        receiver: Option<Operand>,
        arguments: Vec<Operand>,
    ) -> Option<Operand> {
        match version {
            Version::Current => &self.current,
            Version::Baseline => &self.baseline,
        }
        .at(reading, version, receiver, arguments)
    }
}

impl BodyOwner {
    /// Whether the versions take the same parameters and some input gives them
    /// two values. The inputs are the numbers and texts `seeds` spells, and
    /// their neighbors.
    pub(super) fn separates(&self, reading: &Reading<'_>, seeds: &Seeds) -> bool {
        // A method's receiver is tried like a first argument.
        let receivers = self
            .current
            .is_method
            .then(|| reading.receiver.as_ref().map(|of| of.samples(seeds)));
        let parameters = self
            .current
            .parameters
            .iter()
            .map(|(_, declared)| Some(declared.samples(seeds)));
        let choices: Option<Vec<Vec<Operand>>> = receivers
            .into_iter()
            .chain(parameters)
            .map(|of| of.filter(|of| !of.is_empty()))
            .collect();
        choices.is_some_and(|choices| {
            combinations(&choices).any(|mut arguments| {
                let receiver = self.current.is_method.then(|| arguments.remove(0));
                self.at(
                    reading,
                    Version::Current,
                    receiver.clone(),
                    arguments.clone(),
                )
                .zip(self.at(reading, Version::Baseline, receiver, arguments))
                .is_some_and(|(changed, unchanged)| !changed.same(&unchanged))
            })
        })
    }
}

impl Body {
    /// The value the body returns, run on `receiver` and `arguments`.
    pub(super) fn at(
        &self,
        reading: &Reading<'_>,
        version: Version,
        receiver: Option<Operand>,
        arguments: Vec<Operand>,
    ) -> Option<Operand> {
        if arguments.len() != self.parameters.len() || receiver.is_some() != self.is_method {
            return None;
        }
        let mut names = BTreeMap::new();
        names.extend(receiver.map(|receiver| (String::from("self"), receiver)));
        for ((name, declared), argument) in self.parameters.iter().zip(arguments) {
            // Only these are certain to hold the argument's value as the call
            // spells it.
            if !declared.is_typed() {
                return None;
            }
            names.insert(name.clone(), declared.hold(argument)?);
        }
        match run(reading, version, &self.block, names)? {
            Exit::Returned(value) | Exit::Tail(value) => self.returned.hold(value),
            Exit::Through => None,
        }
    }

    pub(super) fn read(function_text: &str) -> Option<Self> {
        let parse = parse_clean_source_file_memoized(function_text)?;
        let function = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        // An attribute in the body can remove a statement or a branch.
        if function
            .syntax()
            .descendants()
            .filter_map(ast::Attr::cast)
            .any(|attribute| attribute.syntax().parent().as_ref() != Some(function.syntax()))
        {
            return None;
        }
        let list = function.param_list()?;
        let receiver = list.self_param();
        if receiver
            .as_ref()
            .is_some_and(|receiver| receiver.mut_token().is_some() || receiver.ty().is_some())
            || function.async_token().is_some()
        {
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
            is_method: receiver.is_some(),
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
    /// Whether a value of this type is certain to be the one its literal
    /// spells: a number or a text, or a list of them.
    pub(super) fn is_typed(&self) -> bool {
        match self {
            Self::Scalar(_) | Self::Float(_) | Self::Text => true,
            Self::List(element) => {
                matches!(**element, Self::Scalar(_) | Self::Float(_) | Self::Text)
            }
            Self::Maybe(_) | Self::Outcome(_) | Self::Other => false,
        }
    }

    pub(super) fn read(ty: &ast::Type) -> Self {
        let text = ty.syntax().text().to_string();
        if let Some(scalar) = Scalar::named(&text) {
            return Self::Scalar(scalar);
        }
        if let Some(width) = Width::named(&text) {
            return Self::Float(width);
        }
        match ty {
            ast::Type::RefType(reference) if reference.mut_token().is_none() => {
                match reference.ty() {
                    Some(inner) if inner.syntax().text() == "str" => Self::Text,
                    Some(ast::Type::SliceType(slice)) => match slice.ty() {
                        Some(element) => Self::List(Box::new(Self::read(&element))),
                        None => Self::Other,
                    },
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
    pub(super) fn hold(&self, value: Operand) -> Option<Operand> {
        Some(match (self, value) {
            (Self::Scalar(Scalar::Int(ty)), Operand::Int { value, ty: given }) => {
                integer(value, shared_type(given, Some(ty))?)?
            }
            (Self::Scalar(Scalar::Bool), value @ Operand::Bool(_))
            | (Self::Text, value @ Operand::Text(_)) => value,
            (Self::Float(width), Operand::Float(value)) => Operand::Float(value.held(*width)?),
            (Self::Scalar(_) | Self::Float(_) | Self::Text, _) => return None,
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
            (Self::List(element), Operand::Vector(values) | Operand::List(values)) => {
                Operand::Vector(
                    values
                        .into_iter()
                        .map(|value| element.hold(value))
                        .collect::<Option<_>>()?,
                )
            }
            (_, value) => value,
        })
    }

    /// Values of this type to try an owner on.
    pub(super) fn samples(&self, seeds: &Seeds) -> Vec<Operand> {
        match self {
            Self::Scalar(Scalar::Int(_)) => seeds
                .numbers
                .iter()
                .filter_map(|value| self.hold(integer(*value, None)?))
                .collect(),
            Self::Scalar(Scalar::Bool) => vec![Operand::Bool(false), Operand::Bool(true)],
            Self::Float(width) => seeds.floats(*width),
            Self::Text => seeds.texts.iter().cloned().map(Operand::Text).collect(),
            Self::List(element) => {
                let elements = element.samples(seeds);
                let runs = (1..=3).flat_map(|length| elements.windows(length));
                std::iter::once(Vec::new())
                    .chain(runs.map(<[Operand]>::to_vec))
                    .map(Operand::Vector)
                    .collect()
            }
            Self::Maybe(_) | Self::Outcome(_) | Self::Other => Vec::new(),
        }
    }

    fn default_value(&self) -> Option<Operand> {
        match self {
            Self::Scalar(Scalar::Int(ty)) => integer(0, Some(ty)),
            Self::Scalar(Scalar::Bool) => Some(Operand::Bool(false)),
            Self::Text => Some(Operand::Text(String::new())),
            Self::List(_) => Some(Operand::Vector(Vec::new())),
            Self::Float(_) | Self::Maybe(_) | Self::Outcome(_) | Self::Other => None,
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
            if call.path()?.syntax().text() == "format" {
                let arguments = call.token_tree()?.syntax().text().to_string();
                return Some(formatted(&arguments, eval));
            }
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

/// The text of `format!("v{} {name}", n + 2)`. Only `{}` and `{name}` are read:
/// a width, a precision and `{:?}` leave the text unread.
fn formatted(tokens: &str, eval: &dyn Fn(Option<ast::Expr>) -> Option<Operand>) -> Option<Operand> {
    let ast::Expr::ArrayExpr(array) = parse_operand(&bracketed(tokens)?)? else {
        return None;
    };
    let ast::ArrayExprKind::ElementList(mut arguments) = array.kind() else {
        return None;
    };
    let Some(ast::Expr::Literal(template)) = arguments.next() else {
        return None;
    };
    let ast::LiteralKind::String(template) = template.kind() else {
        return None;
    };
    let template = template.value().ok()?.into_owned();
    let mut text = String::new();
    let mut rest = template.as_str();
    while let Some(at) = rest.find(['{', '}']) {
        text.push_str(rest.get(..at)?);
        rest = rest.get(at..)?;
        if let Some(after) = rest.strip_prefix("{{") {
            text.push('{');
            rest = after;
        } else if let Some(after) = rest.strip_prefix("}}") {
            text.push('}');
            rest = after;
        } else {
            let (name, after) = rest.strip_prefix('{')?.split_once('}')?;
            let value = if name.is_empty() {
                arguments.next()
            } else {
                parse_operand(name).filter(|name| super::plain_name(name).is_some())
            };
            text.push_str(&displayed(&eval(value)?)?);
            rest = after;
        }
    }
    text.push_str(rest);
    arguments.next().is_none().then_some(Operand::Text(text))
}

/// What `{}` prints for a value.
fn displayed(value: &Operand) -> Option<String> {
    match value {
        Operand::Int { value, .. } => Some(value.to_string()),
        Operand::Bool(value) => Some(value.to_string()),
        Operand::Float(value) => value.display(),
        Operand::Text(text) => Some(text.clone()),
        _ => None,
    }
}

/// `Meters(4)` or `Shape::Circle(4)`: a call of a name spelled as a type or a
/// variant builds a value of its arguments.
pub(super) fn tuple_struct(call: &ast::CallExpr, arguments: Vec<Operand>) -> Option<Operand> {
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    let path = callee.syntax().text().to_string();
    let name = path.rsplit("::").next()?;
    if arguments.is_empty()
        || path.contains('<')
        || name == "Self"
        || !name.starts_with(|first: char| first.is_ascii_uppercase())
    {
        return None;
    }
    let fields = arguments
        .into_iter()
        .enumerate()
        .map(|(position, value)| (position.to_string(), value))
        .collect();
    Some(Operand::Record(path, fields))
}

/// A closure of one named argument, `|n| n + 2`, in the scope it is written in.
pub(super) struct OneArgument<'a> {
    name: String,
    body: ast::Expr,
    names: &'a BTreeMap<String, Operand>,
}

impl<'a> OneArgument<'a> {
    pub(super) fn read(
        closure: &ast::ClosureExpr,
        names: &'a BTreeMap<String, Operand>,
    ) -> Option<Self> {
        let mut parameters = closure.param_list()?.params();
        let (Some(parameter), None) = (parameters.next(), parameters.next()) else {
            return None;
        };
        if closure.async_token().is_some() {
            return None;
        }
        let mut pattern = parameter.pat()?;
        // `|&n|` names the value behind the reference.
        if let ast::Pat::RefPat(reference) = &pattern {
            pattern = reference.pat()?;
        }
        let ast::Pat::IdentPat(pattern) = pattern else {
            return None;
        };
        Some(Self {
            name: plain_binding(&pattern)?,
            body: closure.body()?,
            names,
        })
    }

    /// `receiver.map(..)`, `.filter(..)`, `.any(..)` or `.all(..)`.
    pub(super) fn each(
        &self,
        method: &str,
        receiver: &Operand,
        eval: &dyn Fn(&ast::Expr, &BTreeMap<String, Operand>) -> Option<Operand>,
    ) -> Option<Operand> {
        let at = |value: &Operand| {
            let mut names = self.names.clone();
            names.insert(self.name.clone(), value.clone());
            eval(&self.body, &names)
        };
        let holds = |value: &Operand| match at(value)? {
            Operand::Bool(holds) => Some(holds),
            _ => None,
        };
        match (method, receiver) {
            ("map", Operand::Maybe(Some(value))) => {
                Some(Operand::Maybe(Some(Box::new(at(value)?))))
            }
            ("map", Operand::Maybe(None) | Operand::Empty(_)) => Some(Operand::Maybe(None)),
            ("map", Operand::Vector(values)) => values
                .iter()
                .map(at)
                .collect::<Option<_>>()
                .map(Operand::Vector),
            ("filter" | "any" | "all", Operand::Vector(values)) => {
                let kept = values.iter().map(holds).collect::<Option<Vec<_>>>()?;
                Some(match method {
                    "any" => Operand::Bool(kept.contains(&true)),
                    "all" => Operand::Bool(!kept.contains(&false)),
                    _ => Operand::Vector(
                        values
                            .iter()
                            .zip(kept)
                            .filter(|(_, kept)| *kept)
                            .map(|(value, _)| value.clone())
                            .collect(),
                    ),
                })
            }
            _ => None,
        }
    }
}

/// The sum or the product of integers. A total out of range, on the way or at
/// the end, panics or wraps, so it is not read.
fn total(name: &str, values: &[Operand]) -> Option<Operand> {
    let mut value: i128 = if name == "sum" { 0 } else { 1 };
    let mut ty = None;
    for element in values {
        let Operand::Int {
            value: next,
            ty: of,
        } = element
        else {
            return None;
        };
        // Without a type, only values that never shrink the total are certain
        // to stay in range when the total does.
        if *next < 0 || *next == 0 && name == "product" {
            return None;
        }
        ty = shared_type(ty, *of)?;
        value = if name == "sum" {
            value.checked_add(*next)?
        } else {
            value.checked_mul(*next)?
        };
    }
    integer(value, ty)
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
        ("trim" | "trim_start" | "trim_end", Operand::Text(text), []) if text.is_ascii() => {
            Some(Operand::Text(String::from(match name {
                "trim" => text.trim(),
                "trim_start" => text.trim_start(),
                _ => text.trim_end(),
            })))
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
        ("sum" | "product", Operand::Vector(values), []) => total(name, values),
        // A tuple has no such method, so the list is an array.
        ("iter" | "into_iter" | "to_vec", Operand::List(values), []) => {
            Some(Operand::Vector(values.clone()))
        }
        ("rev", Operand::Vector(values), []) => {
            Some(Operand::Vector(values.iter().rev().cloned().collect()))
        }
        ("skip" | "take", Operand::Vector(values), [Operand::Int { value, .. }]) => {
            let at = usize::try_from(*value).ok()?.min(values.len());
            let (taken, skipped) = values.split_at_checked(at)?;
            let kept = if name == "take" { taken } else { skipped };
            Some(Operand::Vector(kept.to_vec()))
        }
        ("copied" | "cloned", Operand::Maybe(_) | Operand::Empty(_), [])
        | ("copied" | "cloned" | "collect", Operand::Vector(_), []) => Some(receiver.clone()),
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

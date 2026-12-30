//! #21004: an owner whose whole new body is one constant.
//!
//! `fn count(s: &str) -> usize { 0 }` returns 0 for every call, so
//! `assert_eq!(count("b"), 0)` holds on the new version whatever the input is.
//! It tells the versions apart only if the old version returns something else
//! there. This reader withholds the pin unless that is read: the old body is
//! another constant, or both versions are evaluated at the call and differ.
//! The same constant can also decide `assert!(owner(..).is_some())`: when it
//! makes the assertion fail, the test notices the change (#21084).
//! `0.0` and a default (`Default::default()`, read through the declared return
//! type) are constants too (#21207).
//! An expected value that is not read as the constant keeps today's reading.

mod old_at_call;

use self::old_at_call::OldBody;
use super::{is_plain_or_std_macro, outer_assertion_condition};
use crate::analysis::facts::{FunctionContainer, FunctionSummary};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use crate::analysis::test_grip_evidence::PointerReturnChange;
use crate::domain::{Probe, ProbeFamily};
use ra_ap_syntax::{
    AstNode, AstToken,
    ast::{self, HasArgList},
};

/// The value an expression spells without reading any input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Constant {
    Integer(i128),
    /// The bits of a float, with `-0.0` as `0.0`.
    Float(u64),
    Bool(bool),
    Char(char),
    Text(String),
    /// `()`.
    Unit,
    None,
    /// `vec![]`, `Vec::new()`, `[]`.
    EmptyList,
    /// `vec![1, 2]`, `[1, 2]`, with a constant in every place.
    List(Vec<Constant>),
    /// The default of the named type, when ripr does not know its value.
    DefaultOf(String),
    /// `Default::default()` where no type is at hand.
    AnyDefault,
    /// `Some(..)`, `Ok(..)`, `Err(..)`.
    Wrapped(&'static str, Box<Constant>),
}

impl Constant {
    /// Whether this is the default of its own type.
    fn is_default(&self) -> bool {
        match self {
            Self::Integer(value) => *value == 0,
            Self::Float(bits) => *bits == 0,
            Self::Bool(value) => !value,
            Self::Char(value) => *value == '\0',
            Self::Text(text) => text.is_empty(),
            Self::Unit | Self::None | Self::EmptyList | Self::DefaultOf(_) | Self::AnyDefault => {
                true
            }
            Self::Wrapped(..) | Self::List(_) => false,
        }
    }

    /// Whether the spelling leaves the value open.
    fn is_open(&self) -> bool {
        match self {
            Self::DefaultOf(_) | Self::AnyDefault => true,
            Self::Wrapped(_, inner) => inner.is_open(),
            Self::List(items) => items.iter().any(Self::is_open),
            _ => false,
        }
    }

    /// Whether both spell one value of one type. `type Id = u64` makes the
    /// default of `Id` equal to `0`.
    fn same_as(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Wrapped(side, inner), Self::Wrapped(other_side, other_inner)) => {
                side == other_side && inner.same_as(other_inner)
            }
            (Self::List(items), Self::List(others)) => {
                items.len() == others.len()
                    && items
                        .iter()
                        .zip(others)
                        .all(|(item, other)| item.same_as(other))
            }
            _ if self.is_open() || other.is_open() => self.is_default() && other.is_default(),
            _ => self == other,
        }
    }

    /// Whether the two values are known to differ.
    fn differs_from(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Wrapped(side, inner), Self::Wrapped(other_side, other_inner)) => {
                side != other_side || inner.differs_from(other_inner)
            }
            (Self::Wrapped(..), Self::None) | (Self::None, Self::Wrapped(..)) => true,
            (Self::List(items), Self::List(others)) => {
                items.len() != others.len()
                    || items
                        .iter()
                        .zip(others)
                        .any(|(item, other)| item.differs_from(other))
            }
            (Self::List(_), Self::EmptyList) | (Self::EmptyList, Self::List(_)) => true,
            _ => !self.is_open() && !other.is_open() && self != other,
        }
    }
}

/// The constant an owner returns, and what its old body is known to return.
#[derive(Clone, Debug)]
pub(super) struct ConstantBody {
    new: Constant,
    /// The one line that changed in the owner is this body line, so the old
    /// body is known.
    old_is_known: bool,
    /// The old body, when it is one constant too.
    old: Option<Constant>,
    /// The old body always built another side: `Err(..)` where `Ok(())` is
    /// returned now.
    old_is_another_side: bool,
    /// The old body as one expression over the parameters.
    old_body: Option<OldBody>,
}

impl ConstantBody {
    /// `changed_lines` are the new-side lines the diff adds or removes in the
    /// owner's file, `None` when the diff is not at hand.
    pub(super) fn read(
        definition: &str,
        before: Option<&str>,
        owner_lines: std::ops::RangeInclusive<usize>,
        changed_lines: Option<&[usize]>,
    ) -> Option<Self> {
        let new = body_constant(definition)?;
        // One added and one removed line: nothing else of the old body is gone.
        let old_is_known = changed_lines.is_none_or(|lines| {
            lines
                .iter()
                .filter(|line| owner_lines.contains(*line))
                .count()
                <= 2
        });
        let old = before.filter(|_| old_is_known).and_then(|before| {
            expression(before)
                .and_then(|before| constant(&before, returned_type(definition).as_deref()))
                .or_else(|| body_constant(before))
        });
        let old_is_another_side = before
            .filter(|_| old_is_known)
            .and_then(built_side)
            .zip(side(&new))
            .is_some_and(|(old, new)| old != new);
        let old_body = before
            .filter(|_| old_is_known)
            .and_then(|before| OldBody::read(definition, before));
        Some(Self {
            new,
            old_is_known,
            old,
            old_is_another_side,
            old_body,
        })
    }

    /// Whether the old body is another constant, or the other side of an
    /// `Option` or `Result`, so every call tells the versions apart.
    pub(super) fn old_is_another_constant(&self) -> bool {
        self.old_is_another_side
            || self
                .old
                .as_ref()
                .is_some_and(|old| old.differs_from(&self.new))
    }

    /// Whether `!owner(..).method()` or `owner(..).method()` is false on the new
    /// version, so an `assert!` of it fails. `None` when the constant does not
    /// decide it. `returned` is the owner's declared return type: an
    /// `"x".into()` may build a type with an `is_empty` of its own.
    fn side_check_fails(&self, check: &SideCheck, returned: &str) -> Option<bool> {
        let std_sequence = ["String", "&str", "&'static str", "Cow<", "Vec<", "&["]
            .iter()
            .any(|known| returned.starts_with(known));
        let holds = match (check.method.as_str(), &self.new) {
            ("is_some", Constant::Wrapped("Some", _)) | ("is_none", Constant::None) => true,
            ("is_some", Constant::None) | ("is_none", Constant::Wrapped("Some", _)) => false,
            ("is_ok", Constant::Wrapped(side @ ("Ok" | "Err"), _)) => *side == "Ok",
            ("is_err", Constant::Wrapped(side @ ("Ok" | "Err"), _)) => *side == "Err",
            ("is_empty", Constant::Text(text)) if std_sequence => text.is_empty(),
            ("is_empty", Constant::EmptyList) if std_sequence => true,
            _ => return None,
        };
        Some(holds == check.negated)
    }

    /// The owner call in `assert!(owner(..).is_some())` and its kind, when the
    /// constant makes the assertion fail.
    pub(super) fn failing_side_check(
        &self,
        assertion: &str,
        definition_returns: Option<&str>,
        index: &RustIndex,
    ) -> Option<String> {
        let check = SideCheck::read(assertion)?;
        // A trait of the workspace, or a workspace type under a std name, may
        // give the value a method of this name.
        let rebound = index
            .functions()
            .iter()
            .filter(|function| function.name == check.method)
            .any(|function| match &function.item.container {
                FunctionContainer::Free => false,
                FunctionContainer::Inherent { self_ty } => {
                    let name = self_ty.split('<').next().unwrap_or_default().trim();
                    ["Option", "Result", "String", "Cow", "Vec"].contains(&name)
                }
                _ => true,
            });
        (!rebound && self.side_check_fails(&check, definition_returns?)?).then_some(check.receiver)
    }

    /// Whether a comparison of the owner call `operand`, `unwrapped` or whole,
    /// with `expected` holds on the new version while nothing shows that
    /// it fails on the old one.
    pub(super) fn hides_change(
        &self,
        operand: Option<&str>,
        unwrapped: bool,
        expected: &str,
        change: Option<&PointerReturnChange>,
    ) -> bool {
        let Some(expected) = expression_constant(expected) else {
            return false;
        };
        let returned = match &self.new {
            Constant::Wrapped("Some" | "Ok", inner) if unwrapped => inner,
            whole => whole,
        };
        if !returned.same_as(&expected) {
            return false;
        }
        let old_differs = self.old_is_another_constant()
            || (self.old_is_known
                && change
                    .zip(operand)
                    .is_some_and(|(change, call)| change.versions_differ_at_call(call)))
            || self
                .old_body
                .as_ref()
                .zip(operand)
                .and_then(|(old, call)| old.at(call))
                .is_some_and(|old| old.differs_from(&self.new));
        !old_differs
    }
}

/// `assert!(call(..).is_some())`, plain or negated.
pub(in crate::analysis::classify) struct SideCheck {
    receiver: String,
    method: String,
    negated: bool,
}

impl SideCheck {
    pub(in crate::analysis::classify) fn read(assertion: &str) -> Option<Self> {
        if !is_plain_or_std_macro(assertion, "assert") {
            return None;
        }
        let condition = outer_assertion_condition(assertion)?;
        let condition = condition.trim();
        let (negated, condition) = match condition.strip_prefix('!') {
            Some(rest) => (true, rest.trim_start()),
            None => (false, condition),
        };
        let (receiver, method) = condition.strip_suffix("()")?.rsplit_once('.')?;
        let (receiver, method) = (receiver.trim_end(), method.trim());
        (receiver.ends_with(')')
            && ["is_some", "is_none", "is_ok", "is_err", "is_empty"].contains(&method))
        .then_some(Self {
            receiver: receiver.to_string(),
            method: method.to_string(),
            negated,
        })
    }
}

/// Whether the deleted call was the value `owner` returned and the whole new
/// body is one constant. Its deletion shows only in the returned value, which
/// the changed body's own finding judges; an assertion that shares a name with
/// the call (`assert_eq!(w.len(), 0)` beside a deleted `self.v.len()`) says
/// nothing about it. A deleted statement (`mail.send(x);`) keeps its observers.
pub(in crate::analysis) fn returned_call_became_a_constant(
    probe: &Probe,
    owner: &FunctionSummary,
) -> bool {
    matches!(probe.family, ProbeFamily::CallDeletion)
        && !probe.expression.trim_end().ends_with(';')
        && body_constant(&owner.body).is_some()
}

/// Whether `expression` is `true` or `false` and is all that `owner` returns.
pub(in crate::analysis::classify) fn is_the_whole_boolean_body(
    expression: &str,
    owner: &FunctionSummary,
) -> bool {
    let value = expression_constant(expression);
    matches!(value, Some(Constant::Bool(_))) && value == body_constant(&owner.body)
}

/// Whether `probe` changes the returned value of an `owner` whose whole body
/// is `true` or `false`.
pub(in crate::analysis) fn changes_whole_boolean_body(
    probe: &Probe,
    owner: &FunctionSummary,
) -> bool {
    probe.family == ProbeFamily::ReturnValue && is_the_whole_boolean_body(&probe.expression, owner)
}

/// The constant that is the whole body of the function `definition`.
fn body_constant(definition: &str) -> Option<Constant> {
    constant(
        &tail_expression(definition)?,
        returned_type(definition).as_deref(),
    )
}

/// The declared return type of the function `definition`.
fn returned_type(definition: &str) -> Option<String> {
    let function = parse_clean_source_file_memoized(definition)?
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    Some(function.ret_type()?.ty()?.syntax().text().to_string())
}

fn expression(text: &str) -> Option<ast::Expr> {
    let text = text.trim().trim_end_matches(';');
    tail_expression(&format!("fn probe() {{ {text}\n }}"))
}

fn expression_constant(text: &str) -> Option<Constant> {
    constant(&expression(text)?, None)
}

fn side(constant: &Constant) -> Option<&'static str> {
    match constant {
        Constant::None => Some("None"),
        Constant::Wrapped(side, _) => Some(side),
        _ => None,
    }
}

/// The side the one expression `text` builds for every input. `Some(x?)` can
/// return `None` instead, so an exit inside the payload refuses.
fn built_side(text: &str) -> Option<&'static str> {
    let text = text.trim().trim_end_matches(';');
    let tail = tail_expression(&format!("fn probe() {{ {text}\n }}"))?;
    if tail
        .syntax()
        .descendants()
        .any(|node| ast::TryExpr::can_cast(node.kind()) || ast::ReturnExpr::can_cast(node.kind()))
        // `Some(vec![s?])`: a macro's arguments are tokens, not nodes.
        || tail
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .any(|token| matches!(token.text(), "?" | "return"))
    {
        return None;
    }
    let path = match &tail {
        ast::Expr::CallExpr(call) => match call.expr()? {
            ast::Expr::PathExpr(path) => path.path()?,
            _ => return None,
        },
        ast::Expr::PathExpr(path) => path.path()?,
        _ => return None,
    };
    let name = first_plain_segment(&path)?;
    let called = matches!(tail, ast::Expr::CallExpr(_));
    ["None", "Some", "Ok", "Err"]
        .into_iter()
        .find(|side| *side == name && called == (*side != "None"))
}

/// The tail of the first function in `source`, when its body has no statement.
fn tail_expression(source: &str) -> Option<ast::Expr> {
    let parse = parse_clean_source_file_memoized(source)?;
    let body = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?
        .body()?
        .stmt_list()?;
    let tail = body.tail_expr()?;
    body.statements().next().is_none().then_some(tail)
}

/// The constant `expression` spells. `ty` is the type it must have, when known.
fn constant(expression: &ast::Expr, ty: Option<&str>) -> Option<Constant> {
    match expression {
        ast::Expr::ParenExpr(inner) => constant(&inner.expr()?, ty),
        ast::Expr::RefExpr(inner) if inner.mut_token().is_none() => {
            let ty = ty.and_then(|ty| ty.trim().strip_prefix('&'));
            constant(&inner.expr()?, ty)
        }
        ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(ast::UnaryOp::Neg) => {
            match constant(&prefix.expr()?, ty)? {
                Constant::Integer(value) => value.checked_neg().map(Constant::Integer),
                Constant::Float(bits) => Some(float(-f64::from_bits(bits))),
                _ => None,
            }
        }
        ast::Expr::Literal(literal) => literal_constant(literal),
        ast::Expr::TupleExpr(tuple) => tuple.fields().next().is_none().then_some(Constant::Unit),
        ast::Expr::ArrayExpr(array) => array_constant(array),
        ast::Expr::PathExpr(path) => {
            (first_plain_segment(&path.path()?)? == "None").then_some(Constant::None)
        }
        ast::Expr::MacroExpr(expression) => {
            let call = expression.macro_call()?;
            if call.path()?.syntax().text() != "vec" {
                return None;
            }
            let arguments = call.token_tree()?.syntax().text().to_string();
            let elements = arguments.get(1..arguments.len().checked_sub(1)?)?;
            match self::expression(&format!("[{elements}]"))? {
                ast::Expr::ArrayExpr(array) => array_constant(&array),
                _ => None,
            }
        }
        ast::Expr::MethodCallExpr(call) => {
            let name = call.name_ref()?;
            let bare = call.arg_list()?.args().next().is_none();
            let kept = matches!(name.text(), "to_string" | "to_owned" | "into");
            match constant(&call.receiver()?, None)? {
                Constant::Text(text) if bare && kept => Some(Constant::Text(text)),
                _ => None,
            }
        }
        ast::Expr::CallExpr(call) => call_constant(call, ty),
        _ => None,
    }
}

/// `[1, 2]`. The repeat form `[0; 4]` is not read.
fn array_constant(array: &ast::ArrayExpr) -> Option<Constant> {
    if array.semicolon_token().is_some() {
        return None;
    }
    let items = array
        .exprs()
        .map(|item| constant(&item, None))
        .collect::<Option<Vec<_>>>()?;
    Some(if items.is_empty() {
        Constant::EmptyList
    } else {
        Constant::List(items)
    })
}

fn call_constant(call: &ast::CallExpr, ty: Option<&str>) -> Option<Constant> {
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    let callee = path_without_generics(&callee.path()?)?;
    // `std::collections::HashMap::new` is `HashMap::new`.
    let callee = match callee.strip_prefix("std::") {
        Some(rest) => rest.rsplitn(3, "::").take(2).collect::<Vec<_>>(),
        None => vec![callee.as_str()],
    };
    let callee = callee.into_iter().rev().collect::<Vec<_>>().join("::");
    let payload = match callee.as_str() {
        "Some" | "Ok" => ty.and_then(first_type_argument),
        _ => None,
    };
    let mut arguments = call.arg_list()?.args();
    let argument = match (arguments.next(), arguments.next()) {
        (_, Some(_)) => return None,
        (first, None) => first.map(|argument| constant(&argument, payload.as_deref())),
    };
    match (callee.as_str(), argument) {
        ("Default::default", None) => Some(ty.map_or(Constant::AnyDefault, default_of)),
        ("String::new", None) => Some(Constant::Text(String::new())),
        ("Vec::new", None) => Some(Constant::EmptyList),
        (
            "HashMap::new" | "HashSet::new" | "BTreeMap::new" | "BTreeSet::new" | "VecDeque::new"
            | "BinaryHeap::new",
            None,
        ) => Some(default_of(callee.split("::").next()?)),
        ("String::from" | "Cow::Borrowed" | "Cow::Owned" | "Cow::from", Some(Some(inner))) => {
            matches!(inner, Constant::Text(_)).then_some(inner)
        }
        ("Some", Some(Some(inner))) => Some(Constant::Wrapped("Some", Box::new(inner))),
        ("Ok", Some(Some(inner))) => Some(Constant::Wrapped("Ok", Box::new(inner))),
        ("Err", Some(Some(inner))) => Some(Constant::Wrapped("Err", Box::new(inner))),
        (named, None) => named.strip_suffix("::default").map(default_of),
        _ => None,
    }
}

/// `Vec::new` for `Vec::<u8>::new`.
fn path_without_generics(path: &ast::Path) -> Option<String> {
    let name = path.segment()?.name_ref()?.text().to_string();
    match path.qualifier() {
        Some(qualifier) => Some(format!("{}::{name}", path_without_generics(&qualifier)?)),
        None => Some(name),
    }
}

/// The default of the type written `ty`.
fn default_of(ty: &str) -> Constant {
    let ty = ty.trim();
    let name = ty.split('<').next().unwrap_or(ty).trim();
    match name.rsplit("::").next().unwrap_or(name).trim() {
        "u8" | "u16" | "u32" | "u64" | "u128" | "usize" | "i8" | "i16" | "i32" | "i64" | "i128"
        | "isize" => Constant::Integer(0),
        "f32" | "f64" => Constant::Float(0),
        "bool" => Constant::Bool(false),
        "char" => Constant::Char('\0'),
        "String" | "&str" | "&'static str" => Constant::Text(String::new()),
        "()" => Constant::Unit,
        "Option" => Constant::None,
        "Vec" => Constant::EmptyList,
        other => Constant::DefaultOf(other.to_string()),
    }
}

/// `u8` for `Option<u8>`, `Result<u8, E>` and `io::Result<u8>`.
fn first_type_argument(ty: &str) -> Option<String> {
    let (name, arguments) = ty.trim().strip_suffix('>')?.split_once('<')?;
    if !["Option", "Result"].contains(&name.trim().rsplit("::").next()?) {
        return None;
    }
    let mut depth = 0_i32;
    let end = arguments
        .char_indices()
        .find(|(_, character)| {
            match character {
                '<' | '(' | '[' => depth += 1,
                '>' | ')' | ']' => depth -= 1,
                _ => {}
            }
            *character == ',' && depth == 0
        })
        .map_or(arguments.len(), |(at, _)| at);
    Some(arguments[..end].trim().to_string())
}

fn float(value: f64) -> Constant {
    // `0.0 == -0.0`.
    Constant::Float(if value == 0.0 { 0 } else { value.to_bits() })
}

fn literal_constant(literal: &ast::Literal) -> Option<Constant> {
    match literal.kind() {
        ast::LiteralKind::String(text) => Some(Constant::Text(text.value().ok()?.into_owned())),
        ast::LiteralKind::Char(value) => value.value().ok().map(Constant::Char),
        ast::LiteralKind::Byte(value) => value
            .value()
            .ok()
            .map(|value| Constant::Integer(value.into())),
        ast::LiteralKind::Bool(value) => Some(Constant::Bool(value)),
        ast::LiteralKind::IntNumber(number) => {
            // `0f64` is a float.
            if number
                .suffix()
                .is_some_and(|suffix| suffix.starts_with('f'))
            {
                return number.value().ok().map(|value| float(value as f64));
            }
            i128::try_from(number.value().ok()?)
                .ok()
                .map(Constant::Integer)
        }
        ast::LiteralKind::FloatNumber(number) => {
            let text = number.text().replace('_', "");
            let text = number
                .suffix()
                .and_then(|suffix| text.strip_suffix(suffix))
                .unwrap_or(&text);
            text.parse().ok().map(float)
        }
        _ => None,
    }
}

/// The name of a one-segment path, with or without generic arguments
/// (`None`, `None::<u32>`).
fn first_plain_segment(path: &ast::Path) -> Option<String> {
    path.qualifier()
        .is_none()
        .then(|| {
            path.segment()?
                .name_ref()
                .map(|name| name.text().to_string())
        })
        .flatten()
}

//! #21004: an owner whose whole new body is one constant.
//!
//! `fn count(s: &str) -> usize { 0 }` returns 0 for every call, so
//! `assert_eq!(count("b"), 0)` holds on the new version whatever the input is.
//! It tells the versions apart only if the old version returns something else
//! there. This reader withholds the pin unless that is read: the old body is
//! another constant, or both versions are evaluated at the call and differ.
//! The same constant can also decide `assert!(owner(..).is_some())`: when it
//! makes the assertion fail, the test notices the change (#21084).
//! An expected value that is not read as the constant keeps today's reading.

use super::{is_plain_or_std_macro, outer_assertion_condition};
use crate::analysis::facts::{FunctionContainer, FunctionSummary};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use crate::analysis::test_grip_evidence::PointerReturnChange;
use crate::domain::{Probe, ProbeFamily};
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasArgList},
};

/// The value an expression spells without reading any input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Constant {
    Integer(i128),
    /// The bits of the value, with `-0.0` read as `0.0`.
    Float(u64),
    Bool(bool),
    Char(char),
    Text(String),
    /// `()`.
    Unit,
    None,
    /// `vec![]`, `Vec::new()`, `[]`.
    EmptyList,
    /// `Some(..)`, `Ok(..)`, `Err(..)`.
    Wrapped(&'static str, Box<Constant>),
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
        let old = before
            .filter(|_| old_is_known)
            .and_then(|before| expression_constant(before).or_else(|| body_constant(before)));
        let old_is_another_side = before
            .filter(|_| old_is_known)
            .and_then(built_side)
            .zip(side(&new))
            .is_some_and(|(old, new)| old != new);
        Some(Self {
            new,
            old_is_known,
            old,
            old_is_another_side,
        })
    }

    /// Whether the old body is another constant, or the other side of an
    /// `Option` or `Result`, so every call tells the versions apart.
    pub(super) fn old_is_another_constant(&self) -> bool {
        self.old_is_another_side || self.old.as_ref().is_some_and(|old| *old != self.new)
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
        let returned = match &self.new {
            Constant::Wrapped("Some" | "Ok", inner) if unwrapped => inner,
            whole => whole,
        };
        // `Default::default()` takes the type it is compared with.
        let same = if expression(expected).is_some_and(|value| is_untyped_default(&value)) {
            returned.is_a_default()
        } else {
            expression_constant(expected).is_some_and(|expected| *returned == expected)
        };
        if !same {
            return false;
        }
        let old_differs = self.old_is_another_constant()
            || (self.old_is_known
                && change
                    .zip(operand)
                    .is_some_and(|(change, call)| change.versions_differ_at_call(call)));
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

impl Constant {
    fn float(value: f64) -> Self {
        Self::Float((value + 0.0).to_bits())
    }

    /// What `default()` returns for the std type `name`.
    fn default_of(name: &str) -> Option<Self> {
        let compact: String = name.split_whitespace().collect();
        let base = compact
            .trim_start_matches('<')
            .split('<')
            .next()?
            .trim_end_matches([':', '>']);
        Some(match base {
            "u8" | "u16" | "u32" | "u64" | "u128" | "usize" | "i8" | "i16" | "i32" | "i64"
            | "i128" | "isize" => Self::Integer(0),
            "f32" | "f64" => Self::float(0.0),
            "bool" => Self::Bool(false),
            "char" => Self::Char('\0'),
            "String" | "&str" | "&'staticstr" => Self::Text(String::new()),
            "Vec" => Self::EmptyList,
            "Option" => Self::None,
            "()" => Self::Unit,
            _ => return None,
        })
    }

    fn is_a_default(&self) -> bool {
        match self {
            Self::Integer(value) => *value == 0,
            Self::Float(_) => *self == Self::float(0.0),
            Self::Bool(value) => !value,
            Self::Char(value) => *value == '\0',
            Self::Text(text) => text.is_empty(),
            Self::Unit | Self::None | Self::EmptyList => true,
            Self::Wrapped(..) => false,
        }
    }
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
    let tail = tail_expression(definition)?;
    if is_untyped_default(&tail) {
        let function = tail.syntax().ancestors().find_map(ast::Fn::cast)?;
        return Constant::default_of(&function.ret_type()?.ty()?.syntax().text().to_string());
    }
    constant(&tail)
}

/// Whether `value` is `Default::default()`.
fn is_untyped_default(value: &ast::Expr) -> bool {
    matches!(value, ast::Expr::CallExpr(call)
        if call.arg_list().is_some_and(|list| list.args().next().is_none())
            && call.expr().is_some_and(|callee| callee.syntax().text() == "Default::default"))
}

fn expression(text: &str) -> Option<ast::Expr> {
    let text = text.trim().trim_end_matches(';');
    tail_expression(&format!("fn probe() {{ {text}\n }}"))
}

fn expression_constant(text: &str) -> Option<Constant> {
    constant(&expression(text)?)
}

fn side(constant: &Constant) -> Option<&'static str> {
    match constant {
        Constant::None => Some("None"),
        Constant::Wrapped(side, _) => Some(side),
        _ => None,
    }
}

/// The side the one expression `text` builds for every input. `Some(x?)` can
/// return `None` instead, so an exit inside the payload refuses, in a macro's
/// arguments (`Some(vec![x?])`) too.
fn built_side(text: &str) -> Option<&'static str> {
    let tail = expression(text)?;
    if tail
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

fn constant(expression: &ast::Expr) -> Option<Constant> {
    match expression {
        ast::Expr::ParenExpr(inner) => constant(&inner.expr()?),
        ast::Expr::RefExpr(inner) if inner.mut_token().is_none() => constant(&inner.expr()?),
        ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(ast::UnaryOp::Neg) => {
            match constant(&prefix.expr()?)? {
                Constant::Integer(value) => value.checked_neg().map(Constant::Integer),
                Constant::Float(bits) => Some(Constant::float(-f64::from_bits(bits))),
                _ => None,
            }
        }
        ast::Expr::Literal(literal) => literal_constant(literal),
        ast::Expr::TupleExpr(tuple) => tuple.fields().next().is_none().then_some(Constant::Unit),
        ast::Expr::ArrayExpr(array) => array
            .exprs()
            .next()
            .is_none()
            .then_some(Constant::EmptyList),
        ast::Expr::PathExpr(path) => {
            (first_plain_segment(&path.path()?)? == "None").then_some(Constant::None)
        }
        ast::Expr::MacroExpr(expression) => {
            let call = expression.macro_call()?;
            let empty = call
                .token_tree()?
                .syntax()
                .descendants_with_tokens()
                .all(|token| {
                    token.into_token().is_none_or(|token| {
                        token.kind().is_trivia() || matches!(token.text(), "[" | "]" | "(" | ")")
                    })
                });
            (empty && call.path()?.syntax().text() == "vec").then_some(Constant::EmptyList)
        }
        ast::Expr::MethodCallExpr(call) => {
            let name = call.name_ref()?;
            let bare = call.arg_list()?.args().next().is_none();
            let kept = matches!(name.text(), "to_string" | "to_owned" | "into");
            match constant(&call.receiver()?)? {
                Constant::Text(text) if bare && kept => Some(Constant::Text(text)),
                _ => None,
            }
        }
        ast::Expr::CallExpr(call) => call_constant(call),
        _ => None,
    }
}

fn call_constant(call: &ast::CallExpr) -> Option<Constant> {
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    let callee: String = callee
        .syntax()
        .text()
        .to_string()
        .split_whitespace()
        .collect();
    let mut arguments = call.arg_list()?.args();
    let argument = match (arguments.next(), arguments.next()) {
        (_, Some(_)) => return None,
        (first, None) => first.map(|argument| constant(&argument)),
    };
    if argument.is_none()
        && let Some(name) = callee.strip_suffix("::default")
    {
        return Constant::default_of(name);
    }
    match (callee.as_str(), argument) {
        ("String::new", None) => Some(Constant::Text(String::new())),
        ("Vec::new", None) => Some(Constant::EmptyList),
        ("String::from" | "Cow::Borrowed" | "Cow::Owned" | "Cow::from", Some(Some(inner))) => {
            matches!(inner, Constant::Text(_)).then_some(inner)
        }
        ("Some", Some(Some(inner))) => Some(Constant::Wrapped("Some", Box::new(inner))),
        ("Ok", Some(Some(inner))) => Some(Constant::Wrapped("Ok", Box::new(inner))),
        ("Err", Some(Some(inner))) => Some(Constant::Wrapped("Err", Box::new(inner))),
        _ => None,
    }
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
                return number.value_string().parse().ok().map(Constant::float);
            }
            i128::try_from(number.value().ok()?)
                .ok()
                .map(Constant::Integer)
        }
        ast::LiteralKind::FloatNumber(number) => {
            number.value_string().parse().ok().map(Constant::float)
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

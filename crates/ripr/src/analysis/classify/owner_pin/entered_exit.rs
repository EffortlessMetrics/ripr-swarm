//! #21380: a changed exit of an owner whose parameters or exits hold texts.
//!
//! `if x > 100 { return format!("{s}-{x}"); }` with its separator changed is
//! noticed by `assert_eq!(label(101, "ab"), "ab-101")`: the call enters the
//! branch, and the two versions build different texts there. The closed
//! integer subset ([`super::super::owner_value`]) reads owners of one integer
//! type or of `&str` guards only, so this reader runs both versions of a small
//! body on the call's literal arguments and compares what they return.
//!
//! The body is `if` statements and `return`s before a tail, over integer,
//! `bool` and `&str` parameters. A value is a literal, a parameter, checked
//! integer arithmetic, a comparison, `&&`, `||`, `!`, `to_string()` or
//! `to_owned()` of one of these, `String::from(text)`, `String::new()` or
//! `format!` with plain placeholders. Anything else, an overflow included,
//! gives no answer, and no answer credits nothing.

use super::super::owner_value_sink::parse_expression;
use crate::analysis::classify::ChangedRustFiles;
use crate::analysis::facts::{FunctionSummary, RustIndex};
use crate::analysis::syntax::parse_clean_source_file;
use crate::domain::{Probe, ProbeFamily};
use ra_ap_syntax::{
    AstNode,
    ast::{
        self, ArithOp, BinaryOp, CmpOp, HasArgList, HasGenericParams, HasName, LogicOp, UnaryOp,
    },
};
use std::cmp::Ordering;

mod standard_names;

/// Deeper expressions than this are left unread.
const MAX_DEPTH: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Value {
    Int(i128),
    Bool(bool),
    Text(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Type {
    /// The values the integer type holds.
    Int(i128, i128),
    Bool,
    Str,
    String,
}

impl Type {
    fn read(ty: &ast::Type) -> Option<Self> {
        let text: String = ty.syntax().text().to_string().split_whitespace().collect();
        Some(match text.as_str() {
            "bool" => Self::Bool,
            "&str" => Self::Str,
            "String" => Self::String,
            "i8" => Self::Int(i8::MIN.into(), i8::MAX.into()),
            "i16" => Self::Int(i16::MIN.into(), i16::MAX.into()),
            "i32" => Self::Int(i32::MIN.into(), i32::MAX.into()),
            "i64" => Self::Int(i64::MIN.into(), i64::MAX.into()),
            "u8" => Self::Int(0, u8::MAX.into()),
            "u16" => Self::Int(0, u16::MAX.into()),
            "u32" => Self::Int(0, u32::MAX.into()),
            "u64" => Self::Int(0, u64::MAX.into()),
            // The width of `usize` and `isize` is the target's: only what
            // every target holds is read.
            "usize" => Self::Int(0, u16::MAX.into()),
            "isize" => Self::Int(i16::MIN.into(), i16::MAX.into()),
            _ => return None,
        })
    }

    fn holds(self, value: &Value) -> bool {
        match (self, value) {
            (Self::Int(low, high), Value::Int(value)) => (low..=high).contains(value),
            (Self::Bool, Value::Bool(_)) | (Self::Str | Self::String, Value::Text(_)) => true,
            _ => false,
        }
    }
}

/// One version of the owner.
#[derive(Debug)]
struct Body {
    parameters: Vec<(String, Type)>,
    returned: Type,
    /// The one integer type of the parameters and the returned value. An
    /// integer owner with two of them is not read, so every integer in the
    /// body is checked in this one.
    integer: Option<Type>,
    /// Whether no trait from elsewhere can answer `to_string()` or
    /// `to_owned()` first. A `&str` needs no such proof: a rival method on it
    /// does not compile beside the standard one.
    standard_conversions: bool,
    block: ast::BlockExpr,
}

/// Both versions of an owner that differ in one line.
#[derive(Debug)]
pub(in crate::analysis::classify) struct EnteredExit {
    before: Body,
    after: Body,
    /// The changed line's old text as the probe gives it.
    old_line: String,
}

impl EnteredExit {
    /// The changed exit `probe` names, when this reader runs both versions of
    /// `owner` and every name they use keeps its standard meaning there.
    pub(in crate::analysis::classify) fn establish(
        owner: &FunctionSummary,
        probe: &Probe,
        index: &RustIndex,
    ) -> Option<Self> {
        if probe.family != ProbeFamily::ReturnValue || probe.owner.as_ref() != Some(&owner.id) {
            return None;
        }
        let changed_line = probe.location.line.checked_sub(owner.start_line)?;
        let after = owner.body.lines().nth(changed_line)?;
        let (expression, before) = (probe.expression.trim(), probe.before.as_deref()?.trim());
        let written = after.trim().trim_end_matches(';').trim_end();
        if expression.is_empty() || before.is_empty() || written != expression {
            return None;
        }
        let old_line = after.replacen(expression, before, 1);
        let mut change = Self::read(&owner.body, changed_line, &old_line)?;
        let standard = standard_names::only_standard_imports(owner, index);
        change.before.standard_conversions = standard;
        change.after.standard_conversions = standard;
        (change.after.leaves_on(expression)
            && super::plain_guard_owner(owner, index)
            && [owner.body.as_str(), &change.old_line]
                .iter()
                .all(|code| !super::trusted_macro_may_be_rebound_in(code, owner, index))
            && standard_names::keep_their_meaning(owner, index))
        .then_some(change)
    }

    /// Whether `sole_change`, the old text of the owner's one changed line, is
    /// the old line this reader ran.
    fn is_the_sole_change(&self, sole_change: Option<&str>) -> bool {
        sole_change.is_some_and(|old| old.trim() == self.old_line.trim())
    }

    /// Settles the old version against the diff: `sole_change`, the old text of
    /// the owner's one changed line, is the old line this reader ran, and the
    /// names it uses had their standard meaning before the diff too. `changed`
    /// is `None` when the diff has parts ripr does not read.
    pub(super) fn holds_before(
        &mut self,
        sole_change: Option<&str>,
        owner: &FunctionSummary,
        index: &RustIndex,
        changed: Option<&ChangedRustFiles>,
    ) -> bool {
        if !self.is_the_sole_change(sole_change) {
            return false;
        }
        let Some(standard) =
            changed.and_then(|changed| standard_names::old_side(owner, index, changed))
        else {
            return false;
        };
        self.before.standard_conversions &= standard;
        true
    }

    fn read(definition: &str, changed_line: usize, old_line: &str) -> Option<Self> {
        if old_line.trim().is_empty() || old_line.contains('\n') {
            return None;
        }
        let mut lines: Vec<&str> = definition.lines().collect();
        *lines.get_mut(changed_line)? = old_line.trim_end();
        let change = Self {
            before: Body::read(&lines.join("\n"))?,
            after: Body::read(definition)?,
            old_line: old_line.to_string(),
        };
        (change.before.parameters == change.after.parameters
            && change.before.returned == change.after.returned)
            .then_some(change)
    }

    /// Whether both versions run on the literal arguments of `call` and return
    /// different values, and `expected` is one of them: the comparison then
    /// passes on one version and fails on the other.
    pub(super) fn pin_discriminates(&self, name: &str, call: &str, expected: &str) -> bool {
        let read = || {
            let arguments = literal_arguments(call, name)?;
            let expected = literal_text(&parse_expression(expected)?)?;
            Some((
                self.before.run(&arguments)?,
                self.after.run(&arguments)?,
                expected,
            ))
        };
        read().is_some_and(|(before, after, expected)| {
            before != after && (expected == before || expected == after)
        })
    }
}

impl Body {
    fn read(definition: &str) -> Option<Self> {
        // An attribute can remove a statement or a branch.
        if definition.contains("#[") || definition.contains("#!") {
            return None;
        }
        let parse = parse_clean_source_file(definition)?;
        let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
        let list = function.param_list()?;
        if list.self_param().is_some()
            || function.generic_param_list().is_some()
            || function.where_clause().is_some()
            || function.async_token().is_some()
        {
            return None;
        }
        let parameters = list
            .params()
            .map(|parameter| {
                let ast::Pat::IdentPat(pattern) = parameter.pat()? else {
                    return None;
                };
                let plain = pattern.ref_token().is_none()
                    && pattern.mut_token().is_none()
                    && pattern.pat().is_none();
                let name = pattern.name().filter(|_| plain)?.text().to_string();
                Some((name, Type::read(&parameter.ty()?)?))
            })
            .collect::<Option<Vec<_>>>()?;
        let returned = Type::read(&function.ret_type()?.ty()?)?;
        let mut integers: Vec<Type> = parameters
            .iter()
            .map(|(_, ty)| *ty)
            .chain([returned])
            .filter(|ty| matches!(ty, Type::Int(..)))
            .collect();
        integers.dedup();
        if integers.len() > 1 {
            return None;
        }
        Some(Self {
            parameters,
            returned,
            integer: integers.first().copied(),
            standard_conversions: false,
            block: function.body()?,
        })
    }

    /// Whether `expression`, a whole line of the body, is what an exit hands
    /// back: a `return`, or the last expression of the body or of a branch of
    /// the `if` that ends it.
    fn leaves_on(&self, expression: &str) -> bool {
        fn tail_is(block: &ast::BlockExpr, expression: &str) -> bool {
            match block.stmt_list().and_then(|list| list.tail_expr()) {
                Some(ast::Expr::IfExpr(branch)) => if_is(&branch, expression),
                Some(tail) => tail.syntax().text() == expression,
                None => false,
            }
        }
        fn if_is(branch: &ast::IfExpr, expression: &str) -> bool {
            branch
                .then_branch()
                .is_some_and(|block| tail_is(&block, expression))
                || match branch.else_branch() {
                    Some(ast::ElseBranch::Block(block)) => tail_is(&block, expression),
                    Some(ast::ElseBranch::IfExpr(nested)) => if_is(&nested, expression),
                    None => false,
                }
        }
        if expression.starts_with("return ") {
            return self
                .block
                .syntax()
                .descendants()
                .filter_map(ast::ReturnExpr::cast)
                .any(|returned| returned.syntax().text() == expression);
        }
        tail_is(&self.block, expression)
    }

    fn run(&self, arguments: &[Value]) -> Option<Value> {
        if arguments.len() != self.parameters.len()
            || !self
                .parameters
                .iter()
                .zip(arguments)
                .all(|((_, ty), value)| ty.holds(value))
        {
            return None;
        }
        let run = Run {
            body: self,
            arguments,
        };
        match run.block(&self.block, 0)? {
            Exit::Value(value) | Exit::Returned(value) => {
                self.returned.holds(&value).then_some(value)
            }
            Exit::Through => None,
        }
    }
}

enum Exit {
    Value(Value),
    Returned(Value),
    Through,
}

struct Run<'a> {
    body: &'a Body,
    arguments: &'a [Value],
}

impl Run<'_> {
    fn block(&self, block: &ast::BlockExpr, depth: usize) -> Option<Exit> {
        if block.modifier().is_some() || depth > MAX_DEPTH {
            return None;
        }
        let list = block.stmt_list()?;
        for statement in list.statements() {
            // A `let` or an item can give a name another meaning.
            let ast::Stmt::ExprStmt(statement) = statement else {
                return None;
            };
            match self.exit(&statement.expr()?, depth + 1)? {
                returned @ Exit::Returned(_) => return Some(returned),
                Exit::Value(_) => return None,
                Exit::Through => {}
            }
        }
        match list.tail_expr() {
            Some(tail) => self.exit(&tail, depth + 1),
            None => Some(Exit::Through),
        }
    }

    fn exit(&self, expression: &ast::Expr, depth: usize) -> Option<Exit> {
        match expression {
            ast::Expr::ReturnExpr(returned) => {
                Some(Exit::Returned(self.value(&returned.expr()?, depth + 1)?))
            }
            ast::Expr::IfExpr(branch) => {
                let Value::Bool(taken) = self.value(&branch.condition()?, depth + 1)? else {
                    return None;
                };
                if taken {
                    return self.block(&branch.then_branch()?, depth + 1);
                }
                match branch.else_branch() {
                    None => Some(Exit::Through),
                    Some(ast::ElseBranch::Block(block)) => self.block(&block, depth + 1),
                    Some(ast::ElseBranch::IfExpr(nested)) => {
                        self.exit(&ast::Expr::IfExpr(nested), depth + 1)
                    }
                }
            }
            other => self.value(other, depth + 1).map(Exit::Value),
        }
    }

    fn parameter(&self, name: &str) -> Option<Value> {
        self.body
            .parameters
            .iter()
            .position(|(parameter, _)| parameter == name)
            .and_then(|at| self.arguments.get(at))
            .cloned()
    }

    /// A string literal or a `&str` parameter.
    fn is_str(&self, expression: &ast::Expr) -> bool {
        match expression {
            ast::Expr::Literal(literal) => {
                matches!(literal.kind(), ast::LiteralKind::String(_))
            }
            ast::Expr::PathExpr(path) => {
                let name = path.syntax().text();
                self.body
                    .parameters
                    .iter()
                    .any(|(parameter, ty)| name == parameter.as_str() && *ty == Type::Str)
            }
            _ => false,
        }
    }

    /// An integer the body's one integer type holds.
    fn integer(&self, value: i128) -> Option<Value> {
        let value = Value::Int(value);
        self.body.integer?.holds(&value).then_some(value)
    }

    fn value(&self, expression: &ast::Expr, depth: usize) -> Option<Value> {
        if depth > MAX_DEPTH {
            return None;
        }
        let value = |inner: Option<ast::Expr>| self.value(&inner?, depth + 1);
        match expression {
            ast::Expr::Literal(literal) => match literal_value(literal)? {
                Value::Int(number) => self.integer(number),
                other => Some(other),
            },
            ast::Expr::PathExpr(path) => self.parameter(&path.syntax().text().to_string()),
            ast::Expr::ParenExpr(inner) => value(inner.expr()),
            ast::Expr::PrefixExpr(prefix) => match (prefix.op_kind()?, value(prefix.expr())?) {
                (UnaryOp::Not, Value::Bool(inner)) => Some(Value::Bool(!inner)),
                (UnaryOp::Neg, Value::Int(inner)) => self.integer(-inner),
                _ => None,
            },
            ast::Expr::BinExpr(binary) => self.binary(binary, depth),
            ast::Expr::MethodCallExpr(call) => {
                let name = call.name_ref()?.text().to_string();
                if call.arg_list()?.args().next().is_some()
                    || call
                        .syntax()
                        .children()
                        .any(|node| ast::GenericArgList::can_cast(node.kind()))
                    || !matches!(name.as_str(), "to_string" | "to_owned")
                {
                    return None;
                }
                let receiver = call.receiver()?;
                if !self.body.standard_conversions && !self.is_str(&receiver) {
                    return None;
                }
                match (name.as_str(), value(Some(receiver))?) {
                    (_, text @ Value::Text(_)) => Some(text),
                    ("to_string", other) => Some(Value::Text(displayed(&other))),
                    _ => None,
                }
            }
            ast::Expr::CallExpr(call) => {
                let mut arguments = call.arg_list()?.args();
                let callee = call.expr()?.syntax().text().to_string();
                match (callee.as_str(), arguments.next(), arguments.next()) {
                    ("String::new", None, None) => Some(Value::Text(String::new())),
                    ("String::from", Some(only), None) => {
                        value(Some(only)).filter(|value| matches!(value, Value::Text(_)))
                    }
                    _ => None,
                }
            }
            ast::Expr::MacroExpr(invocation) => self.formatted(&invocation.macro_call()?, depth),
            _ => None,
        }
    }

    fn binary(&self, binary: &ast::BinExpr, depth: usize) -> Option<Value> {
        let left = self.value(&binary.lhs()?, depth + 1)?;
        let right = || self.value(&binary.rhs()?, depth + 1);
        match (binary.op_kind()?, left) {
            // Both sides must be read, so a rebound name on the side that
            // does not run is never passed over.
            (BinaryOp::LogicOp(op), Value::Bool(left)) => {
                let Value::Bool(right) = right()? else {
                    return None;
                };
                Some(Value::Bool(match op {
                    LogicOp::And => left && right,
                    LogicOp::Or => left || right,
                }))
            }
            (BinaryOp::CmpOp(op), left) => {
                let order = match (&left, &right()?) {
                    (Value::Int(left), Value::Int(right)) => left.cmp(right),
                    (Value::Text(left), Value::Text(right)) => left.cmp(right),
                    (Value::Bool(left), Value::Bool(right)) => left.cmp(right),
                    _ => return None,
                };
                Some(Value::Bool(match op {
                    CmpOp::Eq { negated } => (order == Ordering::Equal) != negated,
                    CmpOp::Ord { ordering, strict } => {
                        let wanted = match ordering {
                            ast::Ordering::Less => Ordering::Less,
                            ast::Ordering::Greater => Ordering::Greater,
                        };
                        order == wanted || (!strict && order == Ordering::Equal)
                    }
                }))
            }
            (BinaryOp::ArithOp(op), Value::Int(left)) => {
                let Value::Int(right) = right()? else {
                    return None;
                };
                self.integer(match op {
                    ArithOp::Add => left.checked_add(right)?,
                    ArithOp::Sub => left.checked_sub(right)?,
                    ArithOp::Mul => left.checked_mul(right)?,
                    ArithOp::Div => left.checked_div(right)?,
                    // `MIN % -1` panics where `MIN / -1` does.
                    ArithOp::Rem => {
                        self.integer(left.checked_div(right)?)?;
                        left.checked_rem(right)?
                    }
                    _ => return None,
                })
            }
            _ => None,
        }
    }

    /// The text of `format!("..", args)` whose placeholders are `{}`, `{0}` or
    /// `{name}`. A placeholder with a format specification is not read.
    fn formatted(&self, call: &ast::MacroCall, depth: usize) -> Option<Value> {
        if call.path()?.syntax().text() != "format" {
            return None;
        }
        let tokens = call.token_tree()?.syntax().text().to_string();
        let inner = tokens.trim();
        let inner = inner.get(1..inner.len().checked_sub(1)?)?;
        let ast::Expr::CallExpr(parsed) = parse_expression(&format!("ripr_format({inner})"))?
        else {
            return None;
        };
        let mut arguments = parsed.arg_list()?.args();
        let ast::Expr::Literal(template) = arguments.next()? else {
            return None;
        };
        let Value::Text(template) = literal_value(&template)? else {
            return None;
        };
        let arguments = arguments
            .map(|argument| self.value(&argument, depth + 1))
            .collect::<Option<Vec<_>>>()?;
        let mut text = String::new();
        let mut next = 0usize;
        let mut rest = template.chars().peekable();
        while let Some(letter) = rest.next() {
            match letter {
                '{' if rest.next_if_eq(&'{').is_some() => text.push('{'),
                '}' => {
                    rest.next_if_eq(&'}')?;
                    text.push('}');
                }
                '{' => {
                    let mut name = String::new();
                    loop {
                        match rest.next()? {
                            '}' => break,
                            c if c == '_' || c.is_ascii_alphanumeric() => name.push(c),
                            _ => return None,
                        }
                    }
                    let value = if name.is_empty() {
                        next += 1;
                        arguments.get(next - 1).cloned()
                    } else if let Ok(at) = name.parse::<usize>() {
                        arguments.get(at).cloned()
                    } else {
                        self.parameter(&name)
                    };
                    text.push_str(&displayed(&value?));
                }
                other => text.push(other),
            }
        }
        Some(Value::Text(text))
    }
}

/// What `Display` writes for the value.
fn displayed(value: &Value) -> String {
    match value {
        Value::Int(number) => number.to_string(),
        Value::Bool(value) => value.to_string(),
        Value::Text(text) => text.clone(),
    }
}

/// An unsuffixed integer, a `bool` or a plain string literal.
fn literal_value(literal: &ast::Literal) -> Option<Value> {
    match literal.kind() {
        ast::LiteralKind::IntNumber(number) if number.suffix().is_none() => {
            number.value().ok()?.try_into().ok().map(Value::Int)
        }
        ast::LiteralKind::Bool(value) => Some(Value::Bool(value)),
        ast::LiteralKind::String(text) => {
            text.value().ok().map(|text| Value::Text(text.into_owned()))
        }
        _ => None,
    }
}

/// A literal, a negated integer literal, or a string literal made a `String`.
fn literal_text(expression: &ast::Expr) -> Option<Value> {
    match expression {
        ast::Expr::Literal(literal) => literal_value(literal),
        ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(UnaryOp::Neg) => {
            match literal_text(&prefix.expr()?)? {
                Value::Int(number) => Some(Value::Int(-number)),
                _ => None,
            }
        }
        ast::Expr::MethodCallExpr(call) => {
            let ast::Expr::Literal(literal) = call.receiver()? else {
                return None;
            };
            let name = call.name_ref()?.text().to_string();
            (matches!(name.as_str(), "to_string" | "to_owned")
                && call.arg_list()?.args().next().is_none())
            .then(|| literal_value(&literal))?
            .filter(|value| matches!(value, Value::Text(_)))
        }
        _ => None,
    }
}

/// The arguments of `name(..)` when each is a literal.
fn literal_arguments(call: &str, name: &str) -> Option<Vec<Value>> {
    let ast::Expr::CallExpr(call) = parse_expression(call.trim())? else {
        return None;
    };
    if call.expr()?.syntax().text() != name {
        return None;
    }
    call.arg_list()?
        .args()
        .map(|argument| match argument {
            ast::Expr::MethodCallExpr(_) => None,
            other => literal_text(&other),
        })
        .collect()
}

#[cfg(test)]
mod tests;

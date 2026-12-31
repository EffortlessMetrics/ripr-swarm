//! #23445: a name whose value follows from literals through a shadowed `let`
//! chain (`let total = 20; let total = total - 8;`) or a literal tuple
//! destructure (`let (total, member) = (12, true);`) holds that value at the
//! owner call, although [`super::with_let_bound_literals`] reads only one
//! immutable `let` of one literal.
//!
//! Invisibility only. A value is reported only when the test body is straight
//! enough to prove it: every mention of the owner sits in a top-level
//! statement that holds no block or closure, no statement carries an
//! attribute, declares an item or invokes a macro other than the standard
//! assert and print ones, every top-level pattern is a plain name or a flat
//! tuple of them, and the value is literal arithmetic that fits the owner
//! parameter's type at every step. Anything else reads as unknown.

use super::super::declared_integer_range;
use super::name_offsets;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasModuleItem, HasName},
};
use std::collections::HashMap;

/// Nesting beyond this inside one initializer is not evaluated.
const MAX_DEPTH: usize = 32;

/// The macros a test body may invoke: none binds or changes a local.
const PLAIN_MACROS: [&str; 10] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "print",
    "println",
    "eprint",
    "eprintln",
];

/// The value of a literal expression. `low` and `high` bound every
/// intermediate, so one type check covers each step of the arithmetic.
#[derive(Clone, Copy)]
enum Value {
    Int {
        value: i128,
        low: i128,
        high: i128,
        ty: Option<IntegerType>,
        negated: bool,
    },
    Bool(bool),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct IntegerType(&'static str);

impl IntegerType {
    fn named(name: &str) -> Option<Self> {
        [
            "u8", "u16", "u32", "u64", "usize", "i8", "i16", "i32", "i64", "isize",
        ]
        .into_iter()
        .find(|known| *known == name)
        .map(Self)
    }

    /// The range every target gives the type: `usize` and `isize` are held to
    /// their 32-bit range.
    fn range(self) -> Option<(i128, i128)> {
        declared_integer_range(match self.0 {
            "usize" => "u32",
            "isize" => "i32",
            other => other,
        })
    }
}

/// The owner's parameter types as written, `None` for a method.
pub(in super::super) fn parameter_types(owner_body: &str) -> Option<Vec<String>> {
    let parse = parse_clean_source_file_memoized(owner_body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let parameters = function.param_list()?;
    if parameters.self_param().is_some() {
        return None;
    }
    parameters
        .params()
        .map(|parameter| Some(parameter.ty()?.syntax().text().to_string()))
        .collect()
}

/// Whether any of `arguments` is a plain name, the one spelling
/// [`ComputedArguments`] resolves. A call of literals alone never reads the
/// test body here.
pub(in super::super) fn passes_a_name(arguments: &[String]) -> bool {
    arguments.iter().any(|argument| {
        let name = argument.trim();
        super::is_plain_name(name) && name != "true" && name != "false"
    })
}

/// What the plain names passed to each owner call of one test body hold.
#[derive(Default)]
pub(in super::super) struct ComputedArguments {
    /// Keyed by the call without whitespace: the value of each argument that
    /// is a name, or `None` once two statements spelling the call disagree or
    /// one of them leaves a name unknown.
    calls: HashMap<String, Option<Vec<Option<Passed>>>>,
}

/// One argument read from a name.
#[derive(Clone, PartialEq, Eq)]
struct Passed {
    text: String,
    low: i128,
    high: i128,
    ty: Option<&'static str>,
    negated: bool,
}

impl ComputedArguments {
    /// Empty when the body is not one that is read.
    pub(in super::super) fn read(body: &str, owner: &str) -> Self {
        Self::try_read(body, owner).unwrap_or_default()
    }

    /// `arguments` with each name of the call `operand` spells replaced by
    /// the literal it holds there, held to the parameter type. `None` when
    /// there is no name, or any name is not established.
    pub(in super::super) fn arguments_for(
        &self,
        operand: &str,
        owner: &str,
        arguments: &[String],
        types: &[String],
    ) -> Option<Vec<String>> {
        if self.calls.is_empty() || arguments.len() != types.len() {
            return None;
        }
        let masked = mask_comments_and_strings(operand);
        let at = name_offsets(&masked, owner).next()?;
        let passed = self
            .calls
            .get(&squeezed(call_text(operand, &masked, at, owner)?))?
            .as_ref()?;
        if passed.len() != arguments.len() {
            return None;
        }
        let mut named = false;
        let values = arguments
            .iter()
            .zip(passed)
            .zip(types)
            .map(|((argument, passed), ty)| {
                let Some(passed) = passed else {
                    return Some(argument.clone());
                };
                named = true;
                if ty == "bool" {
                    return (passed.text == "true" || passed.text == "false")
                        .then(|| passed.text.clone());
                }
                let ty = IntegerType::named(ty)?;
                let (low, high) = ty.range()?;
                (passed.ty.is_none_or(|own| own == ty.0)
                    && passed.text != "true"
                    && passed.text != "false"
                    && (!passed.negated || ty.0.starts_with('i'))
                    && passed.low >= low
                    && passed.high <= high)
                    .then(|| passed.text.clone())
            })
            .collect::<Option<Vec<_>>>()?;
        named.then_some(values)
    }

    fn try_read(body: &str, owner: &str) -> Option<Self> {
        let parse = parse_clean_source_file_memoized(body)?;
        let tree = parse.tree();
        let function = tree.items().find_map(|item| match item {
            ast::Item::Fn(function) => Some(function),
            _ => None,
        })?;
        let block = function.body()?;
        for node in block.syntax().descendants() {
            if ast::Attr::can_cast(node.kind()) || ast::Item::can_cast(node.kind()) {
                // A macro call is an item too; only the plain ones pass.
                let call = ast::MacroCall::cast(node)?;
                let path = call.path()?.syntax().text().to_string();
                let name = path
                    .trim_start_matches("::")
                    .trim_start_matches("std::")
                    .trim_start_matches("core::");
                if !PLAIN_MACROS.contains(&name) {
                    return None;
                }
            }
        }
        let list = block.stmt_list()?;
        let mut names: HashMap<String, Option<Value>> = HashMap::new();
        let mut read = Self::default();
        let mut mentioned = 0;
        for statement in list.statements() {
            let text = statement.syntax().text().to_string();
            mentioned += read.read_calls(&text, owner, &names)?;
            if let ast::Stmt::LetStmt(binding) = statement {
                bind(&binding, &mut names)?;
            }
        }
        if let Some(tail) = list.tail_expr() {
            mentioned += read.read_calls(&tail.syntax().text().to_string(), owner, &names)?;
        }
        // A mention inside a nested block or closure is read above only with
        // its statement, which is refused; the header is the one other place.
        let whole = mask_comments_and_strings(&block.syntax().text().to_string());
        // rustc compares identifiers after Unicode normalization, which the
        // names here are not put through.
        (whole.is_ascii() && mentioned == name_offsets(&whole, owner).count()).then_some(read)
    }

    /// Records the owner calls of one top-level statement against `names`,
    /// returning how often it names the owner.
    fn read_calls(
        &mut self,
        statement: &str,
        owner: &str,
        names: &HashMap<String, Option<Value>>,
    ) -> Option<usize> {
        let masked = mask_comments_and_strings(statement);
        let offsets: Vec<usize> = name_offsets(&masked, owner).collect();
        if offsets.is_empty() {
            return Some(0);
        }
        if masked.contains(['{', '}', '|']) || name_offsets(&masked, "let").count() > 1 {
            return None;
        }
        for &at in &offsets {
            let call = call_text(statement, &masked, at, owner)?;
            let arguments = call.get(call.find('(')? + 1..call.len() - 1)?;
            let passed = super::super::super::split_top_level_commas(arguments)
                .iter()
                .map(|argument| {
                    let name = argument.trim();
                    if !super::is_plain_name(name) || name == "true" || name == "false" {
                        return Some(None);
                    }
                    names
                        .get(name)
                        .copied()
                        .flatten()
                        .map(passed_value)
                        .map(Some)
                })
                .collect::<Option<Vec<_>>>();
            self.calls
                .entry(squeezed(call))
                .and_modify(|seen| {
                    if *seen != passed {
                        *seen = None;
                    }
                })
                .or_insert(passed);
        }
        Some(offsets.len())
    }
}

/// A call without its whitespace, the key one call is found under.
fn squeezed(call: &str) -> String {
    call.chars().filter(|c| !c.is_whitespace()).collect()
}

/// `owner(..)` at `at`.
fn call_text<'t>(text: &'t str, masked: &str, at: usize, owner: &str) -> Option<&'t str> {
    let after = masked.get(at + owner.len()..)?;
    if !after.trim_start().starts_with('(') {
        return None;
    }
    let mut depth = 0usize;
    let mut end = None;
    for (offset, byte) in after.bytes().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    end = Some(at + owner.len() + offset + 1);
                    break;
                }
            }
            _ => {}
        }
    }
    text.get(at..end?)
}

fn passed_value(value: Value) -> Passed {
    match value {
        Value::Int {
            value,
            low,
            high,
            ty,
            negated,
        } => Passed {
            text: value.to_string(),
            low,
            high,
            ty: ty.map(|ty| ty.0),
            negated,
        },
        Value::Bool(value) => Passed {
            text: value.to_string(),
            low: 0,
            high: 0,
            ty: None,
            negated: false,
        },
    }
}

/// Applies one top-level `let`. `None` for a pattern that is not a plain name
/// or a flat tuple of them, which may bind or test anything.
fn bind(binding: &ast::LetStmt, names: &mut HashMap<String, Option<Value>>) -> Option<()> {
    if binding.let_else().is_some() {
        return None;
    }
    let initializer = binding.initializer();
    match binding.pat()? {
        ast::Pat::WildcardPat(_) => {}
        ast::Pat::TuplePat(tuple) => {
            let patterns: Vec<ast::Pat> = tuple.fields().collect();
            let items: Vec<ast::Expr> = match initializer {
                Some(ast::Expr::TupleExpr(items)) if binding.ty().is_none() => {
                    items.fields().collect()
                }
                _ => Vec::new(),
            };
            let mut bound = Vec::new();
            for (position, pattern) in patterns.iter().enumerate() {
                let name = match pattern {
                    ast::Pat::WildcardPat(_) => continue,
                    other => plain_binder(other)?,
                };
                let value = (items.len() == patterns.len())
                    .then(|| items.get(position))
                    .flatten()
                    .and_then(|item| evaluate(item, names, 0));
                bound.push((name, value));
            }
            names.extend(bound);
        }
        ast::Pat::IdentPat(pattern) => {
            if pattern.ref_token().is_some() || pattern.pat().is_some() {
                return None;
            }
            let name = unraw(pattern.name()?.text()).to_string();
            let value = initializer
                .filter(|_| pattern.mut_token().is_none())
                .and_then(|initializer| evaluate(&initializer, names, 0))
                .and_then(|value| match binding.ty() {
                    Some(ty) => annotated(value, &ty.syntax().text().to_string()),
                    None => Some(value),
                });
            names.insert(name, value);
        }
        _ => return None,
    }
    Some(())
}

fn plain_binder(pattern: &ast::Pat) -> Option<String> {
    let ast::Pat::IdentPat(pattern) = pattern else {
        return None;
    };
    if pattern.mut_token().is_some() || pattern.ref_token().is_some() || pattern.pat().is_some() {
        return None;
    }
    Some(unraw(pattern.name()?.text()).to_string())
}

/// `r#total` and `total` are one name.
fn unraw(name: &str) -> &str {
    name.strip_prefix("r#").unwrap_or(name)
}

/// `value` under a `let` annotation.
fn annotated(value: Value, annotation: &str) -> Option<Value> {
    match value {
        Value::Bool(_) => (annotation == "bool").then_some(value),
        Value::Int {
            value,
            low,
            high,
            ty,
            negated,
        } => {
            let annotation = IntegerType::named(annotation)?;
            ty.is_none_or(|own| own == annotation)
                .then_some(Value::Int {
                    value,
                    low,
                    high,
                    ty: Some(annotation),
                    negated,
                })
        }
    }
}

fn evaluate(
    expression: &ast::Expr,
    names: &HashMap<String, Option<Value>>,
    depth: usize,
) -> Option<Value> {
    if depth > MAX_DEPTH {
        return None;
    }
    match expression {
        ast::Expr::ParenExpr(inner) => evaluate(&inner.expr()?, names, depth + 1),
        ast::Expr::Literal(literal) => match literal.kind() {
            ast::LiteralKind::Bool(value) => Some(Value::Bool(value)),
            ast::LiteralKind::IntNumber(number) => {
                let value = i128::try_from(number.value().ok()?).ok()?;
                let ty = match number.suffix() {
                    Some(suffix) => Some(IntegerType::named(suffix)?),
                    None => None,
                };
                Some(Value::Int {
                    value,
                    low: value,
                    high: value,
                    ty,
                    negated: false,
                })
            }
            _ => None,
        },
        ast::Expr::PathExpr(path) => {
            let name = path.path()?.syntax().text().to_string();
            names.get(unraw(&name)).copied().flatten()
        }
        ast::Expr::PrefixExpr(prefix) => {
            // `-128i8` is one literal to rustc: its magnitude alone is not
            // held to the type, so only the negated value is.
            let operand = prefix.expr()?;
            let literal = matches!(operand, ast::Expr::Literal(_));
            match (prefix.op_kind()?, evaluate(&operand, names, depth + 1)?) {
                (
                    ast::UnaryOp::Neg,
                    Value::Int {
                        value,
                        low,
                        high,
                        ty,
                        ..
                    },
                ) => {
                    let negative = value.checked_neg()?;
                    let (low, high) = if literal {
                        (negative, negative)
                    } else {
                        (low.min(negative), high.max(negative))
                    };
                    Some(Value::Int {
                        value: negative,
                        low,
                        high,
                        ty,
                        negated: true,
                    })
                }
                _ => None,
            }
        }
        ast::Expr::BinExpr(binary) => {
            let ast::BinaryOp::ArithOp(op) = binary.op_kind()? else {
                return None;
            };
            let (
                Value::Int {
                    value: left,
                    low: left_low,
                    high: left_high,
                    ty: left_ty,
                    negated: left_negated,
                },
                Value::Int {
                    value: right,
                    low: right_low,
                    high: right_high,
                    ty: right_ty,
                    negated: right_negated,
                },
            ) = (
                evaluate(&binary.lhs()?, names, depth + 1)?,
                evaluate(&binary.rhs()?, names, depth + 1)?,
            )
            else {
                return None;
            };
            if left_ty
                .zip(right_ty)
                .is_some_and(|(left, right)| left != right)
            {
                return None;
            }
            let value = match op {
                ast::ArithOp::Add => left.checked_add(right),
                ast::ArithOp::Sub => left.checked_sub(right),
                ast::ArithOp::Mul => left.checked_mul(right),
                // `MIN / -1` and `MIN % -1` panic.
                ast::ArithOp::Div if right != -1 => left.checked_div(right),
                ast::ArithOp::Rem if right != -1 => left.checked_rem(right),
                _ => None,
            }?;
            Some(Value::Int {
                value,
                low: left_low.min(right_low).min(value),
                high: left_high.max(right_high).max(value),
                ty: left_ty.or(right_ty),
                negated: left_negated || right_negated,
            })
        }
        _ => None,
    }
}

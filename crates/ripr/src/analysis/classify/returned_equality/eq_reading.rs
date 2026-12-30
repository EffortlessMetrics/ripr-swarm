//! Reads one hand-written `eq` on two known values (#21902).
//!
//! The evaluator knows what `eq` bodies are usually made of: `matches!`, a
//! `match`, `mem::discriminant`, a cast of a fieldless enum, `&&`/`||`/`!`, and
//! for a struct a conjunction of field comparisons. Anything else is unread,
//! and an unread `eq` never counts as telling two values apart.

use crate::analysis::syntax::{parse_clean_expression, parse_clean_source_file};
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasArgList, HasName},
};
use std::collections::BTreeMap;

/// The parts of a `struct`/`enum` declaration the reading needs.
pub(super) enum Definition {
    Enum(Vec<Variant>),
    /// Field name (or tuple index) and its type's text.
    Struct(Vec<(String, ast::Type)>),
}

pub(super) struct Variant {
    name: String,
    unit: bool,
    /// The value a cast gives, when it is small enough for every integer.
    discriminant: Option<i64>,
}

impl Definition {
    pub(super) fn read(adt: &ast::Adt) -> Self {
        let fields = |list: Option<ast::FieldList>| match list {
            Some(ast::FieldList::RecordFieldList(list)) => list
                .fields()
                .filter_map(|field| Some((field.name()?.text().to_string(), field.ty()?)))
                .collect(),
            Some(ast::FieldList::TupleFieldList(list)) => list
                .fields()
                .enumerate()
                .filter_map(|(at, field)| Some((at.to_string(), field.ty()?)))
                .collect(),
            None => Vec::new(),
        };
        match adt {
            ast::Adt::Struct(item) => Self::Struct(fields(item.field_list())),
            ast::Adt::Union(_) => Self::Struct(Vec::new()),
            ast::Adt::Enum(item) => {
                let mut next = Some(0i64);
                Self::Enum(
                    item.variant_list()
                        .into_iter()
                        .flat_map(|list| list.variants())
                        .filter_map(|variant| {
                            let discriminant =
                                match variant.const_arg().and_then(|value| value.expr()) {
                                    Some(expr) => expr.syntax().text().to_string().parse().ok(),
                                    None => next,
                                }
                                .filter(|value| (0..=127).contains(value));
                            next = discriminant.map(|value| value + 1);
                            Some(Variant {
                                name: variant.name()?.text().to_string(),
                                unit: variant.field_list().is_none(),
                                discriminant,
                            })
                        })
                        .collect(),
                )
            }
        }
    }
}

/// One type with a hand-written `eq`: its declaration and every body of that
/// `eq` (more than one under `cfg`; all of them must agree).
pub(super) struct HandwrittenEq {
    name: String,
    definition: Definition,
    bodies: Vec<Option<EqBody>>,
    /// Fields whose own type has no hand-written `eq`.
    plain_fields: Vec<String>,
    /// No workspace function is called `discriminant`, so the name is std's.
    std_discriminant: bool,
}

struct EqBody {
    /// The name of the parameter compared with `self`.
    other: String,
    value: ast::Expr,
}

impl EqBody {
    /// The `eq` whose whole body is one expression.
    fn read(body: &str) -> Option<Self> {
        let parse = parse_clean_source_file(body)?;
        let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
        let list = function.body()?.stmt_list()?;
        if list.statements().next().is_some() {
            return None;
        }
        let parameter = function.param_list()?.params().next()?.pat()?;
        let ast::Pat::IdentPat(parameter) = parameter else {
            return None;
        };
        Some(Self {
            other: parameter.name()?.text().to_string(),
            value: list.tail_expr()?,
        })
    }
}

/// A value the evaluator holds.
#[derive(Clone, Debug, PartialEq)]
enum Value {
    Bool(bool),
    Number(i64),
    /// The variant at this index; its payload is not read.
    Variant(usize),
    Tuple(Vec<Value>),
}

impl HandwrittenEq {
    pub(super) fn new<'b>(
        name: String,
        definition: Definition,
        bodies: impl Iterator<Item = &'b str>,
        has_handwritten_eq: &dyn Fn(&str) -> bool,
        std_discriminant: bool,
    ) -> Self {
        let plain_fields = match &definition {
            Definition::Struct(fields) => fields
                .iter()
                .filter(|(_, ty)| {
                    !ty.syntax()
                        .descendants()
                        .filter_map(ast::NameRef::cast)
                        .any(|part| has_handwritten_eq(part.text()))
                })
                .map(|(name, _)| name.clone())
                .collect(),
            Definition::Enum(_) => Vec::new(),
        };
        Self {
            name,
            definition,
            bodies: bodies.map(EqBody::read).collect(),
            plain_fields,
            std_discriminant,
        }
    }

    pub(super) fn name(&self) -> &str {
        &self.name
    }

    /// The fields of a struct; `None` for an enum.
    pub(super) fn struct_fields(&self) -> Option<&[(String, ast::Type)]> {
        match &self.definition {
            Definition::Struct(fields) => Some(fields),
            Definition::Enum(_) => None,
        }
    }

    /// The other parameter's name and the value of every body of `eq` that is
    /// one expression; nothing when a body is not.
    pub(super) fn bodies(&self) -> impl Iterator<Item = (&str, &ast::Expr)> {
        let read = self.bodies.iter().all(Option::is_some);
        self.bodies
            .iter()
            .flatten()
            .filter(move |_| read)
            .map(|body| (body.other.as_str(), &body.value))
    }

    /// Whether `field` is a field of the type whose own `==` is not
    /// hand-written.
    pub(super) fn compares_field_by_value(&self, field: &str) -> bool {
        self.plain_fields.iter().any(|name| name == field)
    }

    /// Whether `eq` reads as different for any two different values.
    pub(super) fn separates_every_value(&self) -> bool {
        match &self.definition {
            Definition::Struct(fields) => {
                !fields.is_empty() && fields.iter().all(|(name, _)| self.compares(name))
            }
            Definition::Enum(variants) => {
                variants.iter().all(|variant| variant.unit)
                    && (0..variants.len()).all(|left| {
                        (0..variants.len())
                            .all(|right| left == right || self.separates_variants(left, right))
                    })
            }
        }
    }

    /// Whether `eq` reads as different for these two expressions.
    pub(super) fn separates(
        &self,
        left: &ast::Expr,
        right: &ast::Expr,
        self_type: Option<&str>,
    ) -> bool {
        match &self.definition {
            Definition::Enum(_) => self
                .variant(left, self_type)
                .zip(self.variant(right, self_type))
                .is_some_and(|(left, right)| left != right && self.separates_variants(left, right)),
            Definition::Struct(_) => self
                .fields(left, self_type)
                .zip(self.fields(right, self_type))
                .is_some_and(|(left, right)| {
                    left.len() == right.len()
                        && left.iter().any(|(name, value)| {
                            right.get(name).is_some_and(|other| other != value)
                                && self.compares(name)
                        })
                }),
        }
    }

    /// Whether `value` spells a value of the type: `Tier::Gold`, `Self::Gold`,
    /// an imported `Gold`, `P { .. }`, `P(..)`.
    pub(super) fn builds(&self, value: &ast::Expr, self_type: Option<&str>) -> bool {
        self.variant(value, self_type).is_some()
            || self.fields(value, self_type).is_some()
            || match value {
                ast::Expr::RecordExpr(record) => record
                    .path()
                    .is_some_and(|path| self.is_type(&path, self_type)),
                // A constant of the type.
                ast::Expr::PathExpr(path) => path
                    .path()
                    .and_then(|path| path.qualifier())
                    .is_some_and(|path| self.is_type(&path, self_type)),
                _ => false,
            }
    }

    pub(super) fn unit_variant(&self, value: &ast::Expr, self_type: Option<&str>) -> Option<usize> {
        let at = self.variant(value, self_type)?;
        match &self.definition {
            Definition::Enum(variants) => variants.get(at)?.unit.then_some(at),
            Definition::Struct(_) => None,
        }
    }

    fn is_type(&self, path: &ast::Path, self_type: Option<&str>) -> bool {
        last_segment(path).is_some_and(|name| {
            name == self.name || name == "Self" && self_type == Some(self.name.as_str())
        })
    }

    fn variant(&self, value: &ast::Expr, self_type: Option<&str>) -> Option<usize> {
        let path = match peeled(value) {
            ast::Expr::PathExpr(path) => path.path()?,
            ast::Expr::RecordExpr(record) => record.path()?,
            ast::Expr::CallExpr(call) => match call.expr()? {
                ast::Expr::PathExpr(path) => path.path()?,
                _ => return None,
            },
            _ => return None,
        };
        self.variant_at(&path, self_type)
    }

    fn variant_at(&self, path: &ast::Path, self_type: Option<&str>) -> Option<usize> {
        let Definition::Enum(variants) = &self.definition else {
            return None;
        };
        if path
            .qualifier()
            .is_some_and(|qualifier| !self.is_type(&qualifier, self_type))
        {
            return None;
        }
        let name = last_segment(path)?;
        variants.iter().position(|variant| variant.name == name)
    }

    /// The field texts of a struct literal that names every field.
    fn fields(
        &self,
        value: &ast::Expr,
        self_type: Option<&str>,
    ) -> Option<BTreeMap<String, String>> {
        let Definition::Struct(declared) = &self.definition else {
            return None;
        };
        let fields: BTreeMap<String, String> = match peeled(value) {
            ast::Expr::RecordExpr(record) if self.is_type(&record.path()?, self_type) => record
                .record_expr_field_list()?
                .fields()
                .filter_map(|field| {
                    let value = field.expr()?.syntax().text().to_string();
                    let name = field.name_ref().map(|name| name.text().to_string());
                    // `P { id }` is `P { id: id }`.
                    Some((name.unwrap_or_else(|| value.clone()), value))
                })
                .collect(),
            ast::Expr::CallExpr(call) => {
                let ast::Expr::PathExpr(path) = call.expr()? else {
                    return None;
                };
                if !self.is_type(&path.path()?, self_type) {
                    return None;
                }
                call.arg_list()?
                    .args()
                    .enumerate()
                    .map(|(at, value)| (at.to_string(), value.syntax().text().to_string()))
                    .collect()
            }
            _ => return None,
        };
        (fields.len() == declared.len()).then_some(fields)
    }

    /// Whether every body of `eq` requires `self.field == other.field`, and
    /// the field's own `==` is not hand-written.
    fn compares(&self, field: &str) -> bool {
        self.compares_field_by_value(field)
            && self.bodies.iter().all(|body| {
                body.as_ref().is_some_and(|body| {
                    let mut pending = vec![body.value.clone()];
                    while let Some(part) = pending.pop() {
                        let ast::Expr::BinExpr(part) = peeled(&part) else {
                            continue;
                        };
                        let Some((left, right)) = part.lhs().zip(part.rhs()) else {
                            continue;
                        };
                        match part.op_kind() {
                            Some(ast::BinaryOp::LogicOp(ast::LogicOp::And)) => {
                                pending.extend([left, right]);
                            }
                            Some(ast::BinaryOp::CmpOp(ast::CmpOp::Eq { negated: false })) => {
                                let sides = (field_of(&left, field), field_of(&right, field));
                                if let (Some(left), Some(right)) = sides
                                    && (left == "self" && right == body.other
                                        || right == "self" && left == body.other)
                                {
                                    return true;
                                }
                            }
                            _ => {}
                        }
                    }
                    false
                })
            })
    }

    fn separates_variants(&self, left: usize, right: usize) -> bool {
        !self.bodies.is_empty()
            && self.bodies.iter().all(|body| {
                body.as_ref().is_some_and(|body| {
                    [(left, right), (right, left)].iter().all(|(this, other)| {
                        let values = Operands {
                            eq: self,
                            other: &body.other,
                            this: *this,
                            that: *other,
                        };
                        values.evaluate(&body.value) == Some(Value::Bool(false))
                    })
                })
            })
    }
}

/// `eq` called on two variants.
struct Operands<'a> {
    eq: &'a HandwrittenEq,
    other: &'a str,
    this: usize,
    that: usize,
}

impl Operands<'_> {
    fn evaluate(&self, expression: &ast::Expr) -> Option<Value> {
        // `eq` sits in the type's own impl, so `Self` is the type.
        let self_type = Some(self.eq.name.as_str());
        match &peeled(expression) {
            ast::Expr::PathExpr(path) => {
                let path = path.path()?;
                if path.qualifier().is_none() {
                    let name = path.syntax().text().to_string();
                    if name == "self" {
                        return Some(Value::Variant(self.this));
                    }
                    if name == self.other {
                        return Some(Value::Variant(self.that));
                    }
                }
                self.eq.variant_at(&path, self_type).map(Value::Variant)
            }
            ast::Expr::Literal(literal) => {
                let text = literal.syntax().text().to_string();
                text.parse()
                    .map(Value::Bool)
                    .ok()
                    .or_else(|| text.parse().map(Value::Number).ok())
            }
            ast::Expr::TupleExpr(tuple) => tuple
                .fields()
                .map(|field| self.evaluate(&field))
                .collect::<Option<Vec<_>>>()
                .map(Value::Tuple),
            ast::Expr::BlockExpr(block) if block.modifier().is_none() => {
                let list = block.stmt_list()?;
                if list.statements().next().is_some() {
                    return None;
                }
                self.evaluate(&list.tail_expr()?)
            }
            ast::Expr::PrefixExpr(prefix) => match (prefix.op_kind()?, prefix.expr()?) {
                (ast::UnaryOp::Not, inner) => match self.evaluate(&inner)? {
                    Value::Bool(value) => Some(Value::Bool(!value)),
                    _ => None,
                },
                _ => None,
            },
            ast::Expr::CastExpr(cast) => match self.evaluate(&cast.expr()?)? {
                Value::Variant(at) => self.cast(at),
                _ => None,
            },
            ast::Expr::CallExpr(call) => {
                let ast::Expr::PathExpr(path) = call.expr()? else {
                    return None;
                };
                if !self.eq.std_discriminant || last_segment(&path.path()?)? != "discriminant" {
                    return None;
                }
                match self.evaluate(&call.arg_list()?.args().next()?)? {
                    Value::Variant(at) => i64::try_from(at).ok().map(Value::Number),
                    _ => None,
                }
            }
            ast::Expr::BinExpr(operation) => self.operation(operation),
            ast::Expr::IfExpr(conditional) => {
                let chosen = match self.evaluate(&conditional.condition()?)? {
                    Value::Bool(true) => ast::Expr::BlockExpr(conditional.then_branch()?),
                    Value::Bool(false) => match conditional.else_branch()? {
                        ast::ElseBranch::Block(block) => ast::Expr::BlockExpr(block),
                        ast::ElseBranch::IfExpr(next) => ast::Expr::IfExpr(next),
                    },
                    _ => return None,
                };
                self.evaluate(&chosen)
            }
            ast::Expr::MatchExpr(selection) => {
                let value = self.evaluate(&selection.expr()?)?;
                for arm in selection.match_arm_list()?.arms() {
                    if !self.matches(&arm.pat()?, &value)? {
                        continue;
                    }
                    // A guard may turn the arm down.
                    if arm.guard().is_some() {
                        return None;
                    }
                    return self.evaluate(&arm.expr()?);
                }
                None
            }
            ast::Expr::MacroExpr(call) => {
                let call = call.macro_call()?;
                if last_segment(&call.path()?)? != "matches" {
                    return None;
                }
                let tree = call.token_tree()?.syntax().text().to_string();
                let inner = tree.get(1..tree.len().checked_sub(1)?)?;
                let operands = parse_clean_expression(&format!("[{}]", first_operand(inner)?.0))?;
                let ast::Expr::ArrayExpr(operands) = operands else {
                    return None;
                };
                let value = operands.exprs().next()?;
                let pattern = first_operand(inner)?.1.trim().trim_end_matches(',');
                let as_match = parse_clean_expression(&format!(
                    "match {} {{ {pattern} => true, _ => false }}",
                    value.syntax().text()
                ))?;
                self.evaluate(&as_match)
            }
            _ => None,
        }
    }

    fn cast(&self, at: usize) -> Option<Value> {
        match &self.eq.definition {
            Definition::Enum(variants) => variants.get(at)?.discriminant.map(Value::Number),
            Definition::Struct(_) => None,
        }
    }

    fn operation(&self, operation: &ast::BinExpr) -> Option<Value> {
        let (left, right) = (operation.lhs()?, operation.rhs()?);
        match operation.op_kind()? {
            ast::BinaryOp::LogicOp(logic) => {
                // The value that decides alone.
                let decisive = Value::Bool(matches!(logic, ast::LogicOp::Or));
                match (self.evaluate(&left), self.evaluate(&right)) {
                    (Some(value), _) | (_, Some(value)) if value == decisive => Some(value),
                    (Some(Value::Bool(_)), Some(value)) => Some(value),
                    _ => None,
                }
            }
            ast::BinaryOp::CmpOp(ast::CmpOp::Eq { negated }) => {
                match (self.evaluate(&left)?, self.evaluate(&right)?) {
                    (Value::Bool(left), Value::Bool(right)) => {
                        Some(Value::Bool((left == right) != negated))
                    }
                    (Value::Number(left), Value::Number(right)) => {
                        Some(Value::Bool((left == right) != negated))
                    }
                    // `*self == Tier::Gold` calls this very `eq`.
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Whether `pattern` takes `value`; `None` when that is not read.
    fn matches(&self, pattern: &ast::Pat, value: &Value) -> Option<bool> {
        let variant = |path: Option<ast::Path>| {
            let at = self.eq.variant_at(&path?, Some(self.eq.name.as_str()))?;
            match value {
                Value::Variant(held) => Some(at == *held),
                _ => None,
            }
        };
        match pattern {
            ast::Pat::WildcardPat(_) => Some(true),
            ast::Pat::ParenPat(inner) => self.matches(&inner.pat()?, value),
            ast::Pat::RefPat(inner) => self.matches(&inner.pat()?, value),
            ast::Pat::OrPat(either) => {
                let each: Vec<Option<bool>> = either
                    .pats()
                    .map(|pattern| self.matches(&pattern, value))
                    .collect();
                if each.contains(&Some(true)) {
                    Some(true)
                } else {
                    each.iter().all(|taken| taken.is_some()).then_some(false)
                }
            }
            ast::Pat::TuplePat(tuple) => {
                let Value::Tuple(values) = value else {
                    return None;
                };
                let patterns: Vec<ast::Pat> = tuple.fields().collect();
                if patterns.len() != values.len() {
                    return None;
                }
                let each: Vec<Option<bool>> = patterns
                    .iter()
                    .zip(values)
                    .map(|(pattern, value)| self.matches(pattern, value))
                    .collect();
                if each.contains(&Some(false)) {
                    Some(false)
                } else {
                    each.iter()
                        .all(|taken| *taken == Some(true))
                        .then_some(true)
                }
            }
            ast::Pat::LiteralPat(literal) => {
                let text = literal.syntax().text().to_string();
                match value {
                    Value::Bool(value) => Some(text.parse::<bool>().ok()? == *value),
                    Value::Number(value) => Some(text.parse::<i64>().ok()? == *value),
                    _ => None,
                }
            }
            ast::Pat::PathPat(path) => variant(path.path()),
            // An imported variant or a new name.
            ast::Pat::IdentPat(name) => {
                let name = name.name()?.text().to_string();
                if name.starts_with(|first: char| first.is_ascii_uppercase()) {
                    let ast::Expr::PathExpr(path) = parse_clean_expression(&name)? else {
                        return None;
                    };
                    variant(path.path())
                } else {
                    // A name that hides `self`'s partner would be misread.
                    (name != self.other).then_some(true)
                }
            }
            // The payload is not read: a pattern on it may still turn the
            // value down, unless it only binds or skips.
            ast::Pat::TupleStructPat(pattern) => {
                let taken = variant(pattern.path())?;
                let skips = pattern
                    .fields()
                    .all(|field| matches!(field, ast::Pat::RestPat(_) | ast::Pat::WildcardPat(_)));
                (!taken || skips).then_some(taken)
            }
            ast::Pat::RecordPat(pattern) => {
                let taken = variant(pattern.path())?;
                let skips = pattern
                    .record_pat_field_list()
                    .is_some_and(|list| list.fields().next().is_none());
                (!taken || skips).then_some(taken)
            }
            _ => None,
        }
    }
}

/// Splits a macro argument list at its first top-level comma.
fn first_operand(text: &str) -> Option<(&str, &str)> {
    let mut depth = 0usize;
    for (at, ch) in text.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.checked_sub(1)?,
            ',' if depth == 0 => return Some((text.get(..at)?, text.get(at + 1..)?)),
            // Text in quotes may hold any of these.
            '"' | '\'' => return None,
            _ => {}
        }
    }
    None
}

/// `x` in `x.field`.
fn field_of(expression: &ast::Expr, field: &str) -> Option<String> {
    let ast::Expr::FieldExpr(read) = peeled(expression) else {
        return None;
    };
    (read.name_ref()?.text() == field).then(|| Some(read.expr()?.syntax().text().to_string()))?
}

/// `expression` without parentheses, `&` and `*`.
pub(super) fn peeled(expression: &ast::Expr) -> ast::Expr {
    let mut expression = expression.clone();
    loop {
        let inner = match &expression {
            ast::Expr::ParenExpr(inner) => inner.expr(),
            ast::Expr::RefExpr(inner) => inner.expr(),
            ast::Expr::PrefixExpr(inner)
                if matches!(inner.op_kind(), Some(ast::UnaryOp::Deref)) =>
            {
                inner.expr()
            }
            _ => None,
        };
        match inner {
            Some(inner) => expression = inner,
            None => return expression,
        }
    }
}

pub(super) fn last_segment(path: &ast::Path) -> Option<String> {
    Some(path.segment()?.name_ref()?.text().to_string())
}

//! Runs a hand-written `eq` on the values one assertion compares (#21902).
//!
//! `assert_eq!(Money(2).add(Money(3)), Money(15))` gives the owner literal
//! arguments, so both versions' results are known. When `eq` takes the expected
//! value for one of the two results and not for the other, the assertion fails
//! on one version and tells the change. The values are structs whose fields all
//! have one integer type; anything else, an overflow included, is unread.

use super::eq_reading::{HandwrittenEq, last_segment, peeled};
use super::{Locals, Returns};
use ra_ap_syntax::{
    AstNode,
    ast::{self, HasArgList, HasName},
};
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::ops::RangeInclusive;

/// Both versions of the owner and the struct it returns.
pub(super) struct KnownValues {
    before: ast::Fn,
    after: ast::Fn,
    name: String,
    self_type: Option<String>,
    shape: Shape,
}

/// The struct's name, its field names and the range of their integer type.
struct Shape {
    name: String,
    fields: Vec<String>,
    range: RangeInclusive<i128>,
}

#[derive(Clone, Debug, PartialEq)]
enum Value {
    Number(i128),
    Bool(bool),
    Order(Ordering),
    Struct(BTreeMap<String, i128>),
}

type Names = BTreeMap<String, Value>;

impl KnownValues {
    pub(super) fn read(
        subject: &HandwrittenEq,
        name: &str,
        self_type: Option<&str>,
        before: &Returns,
        after: &Returns,
    ) -> Option<Self> {
        let fields = subject.struct_fields()?;
        let ty = fields.first()?.1.syntax().text().to_string();
        if fields
            .iter()
            .any(|(_, each)| each.syntax().text() != ty.as_str())
        {
            return None;
        }
        Some(Self {
            before: before.function.clone(),
            after: after.function.clone(),
            name: name.to_string(),
            self_type: self_type.map(str::to_string),
            shape: Shape {
                name: subject.name().to_string(),
                fields: fields.iter().map(|(name, _)| name.clone()).collect(),
                range: integer_range(&ty)?,
            },
        })
    }

    /// Whether `left == right` comes out differently for the two versions.
    pub(super) fn tell_versions_apart(
        &self,
        subject: &HandwrittenEq,
        left: &ast::Expr,
        right: &ast::Expr,
        locals: &Locals,
    ) -> bool {
        self.answers(subject, left, right, locals)
            .is_some_and(|(before, after)| before != after)
    }

    fn answers(
        &self,
        subject: &HandwrittenEq,
        left: &ast::Expr,
        right: &ast::Expr,
        locals: &Locals,
    ) -> Option<(bool, bool)> {
        let answer = |function: &ast::Fn| {
            let side = |operand: &ast::Expr| {
                self.call(function, operand, locals)
                    .or_else(|| self.argument(operand, locals))
            };
            let (this, other) = (side(left)?, side(right)?);
            let (Value::Struct(_), Value::Struct(_)) = (&this, &other) else {
                return None;
            };
            let mut answers = subject.bodies().map(|(name, value)| {
                let names = Names::from([
                    ("self".to_string(), this.clone()),
                    (name.to_string(), other.clone()),
                ]);
                match self.evaluate(value, &names)? {
                    Value::Bool(answer) => Some(answer),
                    _ => None,
                }
            });
            let first = answers.next()??;
            answers.all(|answer| answer == Some(first)).then_some(first)
        };
        Some((answer(&self.before)?, answer(&self.after)?))
    }

    /// What `operand` gives when it calls the owner with known arguments.
    fn call(&self, function: &ast::Fn, operand: &ast::Expr, locals: &Locals) -> Option<Value> {
        let (receiver, arguments) = match peeled(operand) {
            ast::Expr::PathExpr(path) => {
                let (value, earlier) = locals.value(&path)?;
                return self.call(function, &value, &earlier);
            }
            ast::Expr::MethodCallExpr(call) if call.name_ref()?.text() == self.name.as_str() => {
                (Some(call.receiver()?), call.arg_list()?)
            }
            ast::Expr::CallExpr(call) => {
                let ast::Expr::PathExpr(path) = call.expr()? else {
                    return None;
                };
                if last_segment(&path.path()?)? != self.name {
                    return None;
                }
                (None, call.arg_list()?)
            }
            _ => return None,
        };
        let mut given = receiver.into_iter().chain(arguments.args());
        let list = function.param_list()?;
        let mut names = Names::new();
        if list.self_param().is_some() {
            if self.self_type.as_deref() != Some(self.shape.name.as_str()) {
                return None;
            }
            let value = self.argument(&given.next()?, locals)?;
            matches!(value, Value::Struct(_)).then_some(())?;
            names.insert("self".to_string(), value);
        }
        for parameter in list.params() {
            let ast::Pat::IdentPat(name) = parameter.pat()? else {
                return None;
            };
            let value = self.argument(&given.next()?, locals)?;
            let mut ty = parameter.ty()?;
            while let ast::Type::RefType(inner) = &ty {
                ty = inner.ty()?;
            }
            let ty = ty.syntax().text().to_string();
            let fits = match value {
                Value::Struct(_) => {
                    ty == self.shape.name
                        || ty == "Self" && self.self_type.as_deref() == Some(&self.shape.name)
                }
                Value::Number(value) => {
                    integer_range(&ty).is_some_and(|range| range.contains(&value))
                }
                _ => false,
            };
            fits.then_some(())?;
            names.insert(name.name()?.text().to_string(), value);
        }
        if given.next().is_some() {
            return None;
        }
        self.block(&function.body()?, &names)
    }

    /// A literal argument or expected value, spelled in place or in a `let`.
    fn argument(&self, operand: &ast::Expr, locals: &Locals) -> Option<Value> {
        if let ast::Expr::PathExpr(path) = &peeled(operand)
            && let Some((value, earlier)) = locals.value(path)
        {
            return self.argument(&value, &earlier);
        }
        self.evaluate(operand, &Names::new())
    }

    fn block(&self, block: &ast::BlockExpr, names: &Names) -> Option<Value> {
        if block.modifier().is_some() {
            return None;
        }
        let list = block.stmt_list()?;
        let mut names = names.clone();
        for statement in list.statements() {
            let ast::Stmt::LetStmt(bound) = statement else {
                return None;
            };
            let ast::Pat::IdentPat(name) = bound.pat()? else {
                return None;
            };
            if bound.let_else().is_some() || name.mut_token().is_some() {
                return None;
            }
            let value = self.evaluate(&bound.initializer()?, &names)?;
            names.insert(name.name()?.text().to_string(), value);
        }
        self.evaluate(&list.tail_expr()?, &names)
    }

    fn number(&self, value: Option<i128>) -> Option<Value> {
        value
            .filter(|value| self.shape.range.contains(value))
            .map(Value::Number)
    }

    fn evaluate(&self, expression: &ast::Expr, names: &Names) -> Option<Value> {
        match &peeled(expression) {
            ast::Expr::Literal(literal) => {
                let text = literal.syntax().text().to_string();
                match text.as_str() {
                    "true" => Some(Value::Bool(true)),
                    "false" => Some(Value::Bool(false)),
                    text => self.number(text.replace('_', "").parse().ok()),
                }
            }
            ast::Expr::PathExpr(path) => {
                let path = path.path()?;
                if path.qualifier().is_none() {
                    return names.get(&path.syntax().text().to_string()).cloned();
                }
                match path.syntax().text().to_string().rsplit_once("::")? {
                    ("Ordering" | "std::cmp::Ordering" | "core::cmp::Ordering", order) => {
                        Some(Value::Order(match order {
                            "Equal" => Ordering::Equal,
                            "Less" => Ordering::Less,
                            "Greater" => Ordering::Greater,
                            _ => return None,
                        }))
                    }
                    _ => None,
                }
            }
            ast::Expr::FieldExpr(field) => match self.evaluate(&field.expr()?, names)? {
                Value::Struct(fields) => fields
                    .get(&field.name_ref()?.text().to_string())
                    .copied()
                    .map(Value::Number),
                _ => None,
            },
            ast::Expr::PrefixExpr(prefix) => {
                match (prefix.op_kind()?, self.evaluate(&prefix.expr()?, names)?) {
                    (ast::UnaryOp::Not, Value::Bool(value)) => Some(Value::Bool(!value)),
                    (ast::UnaryOp::Neg, Value::Number(value)) => self.number(value.checked_neg()),
                    _ => None,
                }
            }
            ast::Expr::BinExpr(operation) => self.operation(operation, names),
            ast::Expr::BlockExpr(block) => self.block(block, names),
            ast::Expr::IfExpr(conditional) => {
                match self.evaluate(&conditional.condition()?, names)? {
                    Value::Bool(true) => self.block(&conditional.then_branch()?, names),
                    Value::Bool(false) => match conditional.else_branch()? {
                        ast::ElseBranch::Block(block) => self.block(&block, names),
                        ast::ElseBranch::IfExpr(next) => {
                            self.evaluate(&ast::Expr::IfExpr(next), names)
                        }
                    },
                    _ => None,
                }
            }
            ast::Expr::MethodCallExpr(call) => {
                let Value::Number(value) = self.evaluate(&call.receiver()?, names)? else {
                    return None;
                };
                let mut arguments = call.arg_list()?.args();
                let argument = arguments.next();
                if arguments.next().is_some() {
                    return None;
                }
                let method = call.name_ref()?.text().to_string();
                match (method.as_str(), argument) {
                    ("abs", None) => self.number(value.checked_abs()),
                    ("cmp", Some(other)) => match self.evaluate(&other, names)? {
                        Value::Number(other) => Some(Value::Order(value.cmp(&other))),
                        _ => None,
                    },
                    _ => None,
                }
            }
            ast::Expr::CallExpr(call) => {
                let ast::Expr::PathExpr(path) = call.expr()? else {
                    return None;
                };
                self.is_struct(&path.path()?).then_some(())?;
                let given: Vec<ast::Expr> = call.arg_list()?.args().collect();
                self.record(
                    given
                        .iter()
                        .enumerate()
                        .map(|(at, value)| Some((at.to_string(), self.evaluate(value, names)?))),
                )
            }
            ast::Expr::RecordExpr(record) => {
                self.is_struct(&record.path()?).then_some(())?;
                self.record(record.record_expr_field_list()?.fields().map(|field| {
                    let name = field.field_name()?.text().to_string();
                    Some((name, self.evaluate(&field.expr()?, names)?))
                }))
            }
            _ => None,
        }
    }

    fn is_struct(&self, path: &ast::Path) -> bool {
        last_segment(path).is_some_and(|name| name == self.shape.name || name == "Self")
    }

    fn record(&self, given: impl Iterator<Item = Option<(String, Value)>>) -> Option<Value> {
        let fields = given
            .map(|field| match field? {
                (name, Value::Number(value)) if self.shape.fields.contains(&name) => {
                    Some((name, value))
                }
                _ => None,
            })
            .collect::<Option<BTreeMap<_, _>>>()?;
        (fields.len() == self.shape.fields.len()).then_some(Value::Struct(fields))
    }

    fn operation(&self, operation: &ast::BinExpr, names: &Names) -> Option<Value> {
        let left = self.evaluate(&operation.lhs()?, names)?;
        let right = operation.rhs()?;
        let kind = operation.op_kind()?;
        if let (ast::BinaryOp::LogicOp(logic), Value::Bool(value)) = (&kind, &left) {
            return if *value == matches!(logic, ast::LogicOp::Or) {
                Some(left)
            } else {
                match self.evaluate(&right, names)? {
                    Value::Bool(value) => Some(Value::Bool(value)),
                    _ => None,
                }
            };
        }
        match (kind, left, self.evaluate(&right, names)?) {
            (ast::BinaryOp::ArithOp(operator), Value::Number(left), Value::Number(right)) => self
                .number(match operator {
                    ast::ArithOp::Add => left.checked_add(right),
                    ast::ArithOp::Sub => left.checked_sub(right),
                    ast::ArithOp::Mul => left.checked_mul(right),
                    ast::ArithOp::Div => left.checked_div(right),
                    ast::ArithOp::Rem => left.checked_rem(right),
                    _ => None,
                }),
            (
                ast::BinaryOp::CmpOp(ast::CmpOp::Ord { ordering, strict }),
                Value::Number(left),
                Value::Number(right),
            ) => Some(Value::Bool(match (ordering, strict) {
                (ast::Ordering::Less, true) => left < right,
                (ast::Ordering::Less, false) => left <= right,
                (ast::Ordering::Greater, true) => left > right,
                (ast::Ordering::Greater, false) => left >= right,
            })),
            // `==` of two structs may call this very `eq`.
            (
                ast::BinaryOp::CmpOp(ast::CmpOp::Eq { negated }),
                left @ (Value::Number(_) | Value::Bool(_) | Value::Order(_)),
                right @ (Value::Number(_) | Value::Bool(_) | Value::Order(_)),
            ) => Some(Value::Bool((left == right) != negated)),
            _ => None,
        }
    }
}

/// The values of a primitive integer type of at most 64 bits.
fn integer_range(ty: &str) -> Option<RangeInclusive<i128>> {
    Some(match ty {
        "i8" => i8::MIN.into()..=i8::MAX.into(),
        "i16" => i16::MIN.into()..=i16::MAX.into(),
        "i32" => i32::MIN.into()..=i32::MAX.into(),
        "i64" => i64::MIN.into()..=i64::MAX.into(),
        "u8" => 0..=u8::MAX.into(),
        "u16" => 0..=u16::MAX.into(),
        "u32" => 0..=u32::MAX.into(),
        "u64" => 0..=u64::MAX.into(),
        _ => return None,
    })
}

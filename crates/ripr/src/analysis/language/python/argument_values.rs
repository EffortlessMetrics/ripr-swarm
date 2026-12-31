//! The value an argument has for the input one test passes (#23273).
//!
//! `client.send(n > 5)` made `client.send(n > 3)` hands the mock `True` both
//! times when the test passes `10`, so no check of the call can tell the lines
//! apart. This reads a small closed set of expressions exactly, over numbers,
//! text, `True`, `False`, `None`, lists and tuples. Anything else has no value
//! here, which means "not known", never "equal" or "different".

use super::module_constants::walk_expr;
use rustpython_parser::ast::{self, BoolOp, CmpOp, Constant, ConversionFlag, Expr, Operator};
use std::collections::BTreeMap;

const MAX_DEPTH: usize = 24;
const MAX_TEXT: usize = 4096;
/// Values and bytes of text that one name may hold: `t2 = (t1, t1)` doubles
/// them at each step.
const MAX_HELD: usize = 4096;
/// Inputs tried for [`Names::differ_for_another_input`].
const MAX_INPUTS: usize = 2000;
/// Integers up to here convert to `f64` without rounding.
const EXACT_FLOAT: i128 = 1 << 53;

#[derive(Clone, Debug)]
pub(super) enum Value {
    None,
    Bool(bool),
    Int(i128),
    Float(f64),
    Text(String),
    List(Vec<Self>),
    Tuple(Vec<Self>),
}

impl Value {
    /// Python's `==`.
    pub(super) fn equals(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::None, Self::None) => true,
            (Self::Text(left), Self::Text(right)) => left == right,
            (Self::List(left), Self::List(right)) | (Self::Tuple(left), Self::Tuple(right)) => {
                left.len() == right.len()
                    && left
                        .iter()
                        .zip(right)
                        .all(|(left, right)| left.equals(right))
            }
            _ => match (self.integer(), other.integer()) {
                (Some(left), Some(right)) => left == right,
                (Some(whole), None) => other.is_whole_number(whole),
                (None, Some(whole)) => self.is_whole_number(whole),
                (None, None) => matches!((self, other), (Self::Float(left), Self::Float(right))
                    if left.partial_cmp(right) == Some(std::cmp::Ordering::Equal)),
            },
        }
    }

    /// Whether this is a float with exactly the value `whole`. Python compares
    /// the two without rounding either.
    fn is_whole_number(&self, whole: i128) -> bool {
        const LIMIT: f64 = (1_u128 << 126) as f64;
        matches!(self, Self::Float(value)
            if value.abs() < LIMIT && value.fract().abs() <= 0.0 && *value as i128 == whole)
    }

    /// Whether a list in it may change later.
    fn holds_a_list(&self) -> bool {
        match self {
            Self::List(_) => true,
            Self::Tuple(values) => values.iter().any(Self::holds_a_list),
            _ => false,
        }
    }

    /// Its values and bytes of text.
    fn held(&self) -> usize {
        match self {
            Self::Text(text) => 1 + text.len(),
            Self::List(values) | Self::Tuple(values) => {
                1 + values.iter().map(Self::held).sum::<usize>()
            }
            _ => 1,
        }
    }

    /// Other values of the same kind.
    fn others(&self, near: &[Self]) -> Vec<Self> {
        let mut others = match self {
            Self::Bool(value) => vec![Self::Bool(!value)],
            Self::Int(value) => [0, 1, -1, 2, 7, -8]
                .into_iter()
                .chain([value.saturating_add(1), value.saturating_sub(1)])
                .map(Self::Int)
                .collect(),
            Self::Float(value) => [0.0, 0.5, -1.5, 7.25, value + 1.0]
                .into_iter()
                .map(Self::Float)
                .collect(),
            Self::Text(text) => ["", "a", "B c", " d "]
                .into_iter()
                .map(str::to_string)
                .chain([format!("{text}e")])
                .map(Self::Text)
                .collect(),
            Self::Tuple(values) => vec![
                Self::Tuple(Vec::new()),
                Self::Tuple(values.iter().rev().cloned().collect()),
                Self::Tuple(values.iter().chain(values).cloned().collect()),
            ],
            Self::None | Self::List(_) => Vec::new(),
        };
        others.extend(
            near.iter()
                .filter(|value| std::mem::discriminant(*value) == std::mem::discriminant(self))
                .cloned(),
        );
        others
    }

    fn truthy(&self) -> bool {
        match self {
            Self::None => false,
            Self::Bool(value) => *value,
            Self::Int(value) => *value != 0,
            Self::Float(value) => value.abs() > 0.0 || value.is_nan(),
            Self::Text(value) => !value.is_empty(),
            Self::List(values) | Self::Tuple(values) => !values.is_empty(),
        }
    }

    fn integer(&self) -> Option<i128> {
        match self {
            Self::Int(value) => Some(*value),
            Self::Bool(value) => Some(i128::from(*value)),
            _ => None,
        }
    }

    fn number(&self) -> Option<f64> {
        match self {
            Self::Float(value) => Some(*value),
            _ => {
                let value = self.integer()?;
                (value.abs() <= EXACT_FLOAT).then_some(value as f64)
            }
        }
    }

    fn order(&self, other: &Self) -> Option<std::cmp::Ordering> {
        match (self, other) {
            (Self::Text(left), Self::Text(right)) => Some(left.cmp(right)),
            _ => match (self.integer(), other.integer()) {
                (Some(left), Some(right)) => Some(left.cmp(&right)),
                _ => self.number()?.partial_cmp(&other.number()?),
            },
        }
    }
}

/// What the names of one run stand for.
#[derive(Clone, Debug, Default)]
pub(super) struct Names {
    values: BTreeMap<String, Value>,
    /// Names whose value is not known, with how it is written.
    unknown: BTreeMap<String, Unknown>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Unknown {
    /// The name the call hands on for it.
    Given(String),
    /// The parameter keeps its default.
    Default,
    Other,
}

impl Names {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn get(&self, name: &str) -> Option<&Value> {
        self.values.get(name)
    }

    pub(super) fn is_bound(&self, name: &str) -> bool {
        self.values.contains_key(name) || self.unknown.contains_key(name)
    }

    /// Binds `name`; a list may change after it is bound, so its value is not
    /// kept, and neither is a very large one.
    pub(super) fn bind(&mut self, name: String, value: Option<Value>, otherwise: Unknown) {
        match value.filter(|value| !value.holds_a_list() && value.held() <= MAX_HELD) {
            Some(value) => {
                self.unknown.remove(&name);
                self.values.insert(name, value);
            }
            None => {
                self.values.remove(&name);
                self.unknown.insert(name, otherwise);
            }
        }
    }

    fn unknown(&self, expr: &Expr) -> Option<&Unknown> {
        match expr {
            Expr::Name(name) => self.unknown.get(name.id.as_str()),
            _ => None,
        }
    }

    /// Whether `expr` is a parameter whose default is not read.
    pub(super) fn is_unread_default(&self, expr: &Expr) -> bool {
        self.unknown(expr) == Some(&Unknown::Default)
    }

    /// Whether the two give different values. `None` when that is not known.
    pub(super) fn differ(&self, old: &Expr, new: &Expr) -> Option<bool> {
        if let (Some(old), Some(new)) = (value_of(old, self), value_of(new, self)) {
            return Some(!old.equals(&new));
        }
        // The test hands one object on under both names.
        matches!((self.unknown(old), self.unknown(new)),
            (Some(Unknown::Given(old)), Some(Unknown::Given(new))) if old == new)
        .then_some(false)
    }

    /// Whether two expressions that agree for these values disagree for others
    /// of the same kinds. `n * 2` and `2 * n` never do, so a check of the
    /// result has nothing left to notice; `n > 5` and `n > 3` do for `4`.
    pub(super) fn differ_for_another_input(&self, old: &Expr, new: &Expr) -> bool {
        let mut names = std::collections::BTreeSet::new();
        let mut near = Vec::new();
        for side in [old, new] {
            walk_expr(side, &mut |inner| match inner {
                Expr::Name(name) => {
                    names.insert(name.id.to_string());
                }
                Expr::Constant(_) => near.extend(value_of(inner, self)),
                _ => {}
            });
        }
        let steps: Vec<Value> = near
            .iter()
            .filter_map(Value::integer)
            .flat_map(|value| [value.saturating_sub(1), value.saturating_add(1)])
            .map(Value::Int)
            .collect();
        near.extend(steps);
        let inputs: Vec<(String, Vec<Value>)> = names
            .into_iter()
            .filter_map(|name| {
                let value = self.get(&name)?;
                Some((name, value.others(&near)))
            })
            .collect();
        let disagree = |names: &Self| match (value_of(old, names), value_of(new, names)) {
            (Some(old), Some(new)) => !old.equals(&new),
            _ => false,
        };
        let mut tried = 0;
        for (index, (name, values)) in inputs.iter().enumerate() {
            for value in values {
                let mut other = self.clone();
                other.values.insert(name.clone(), value.clone());
                tried += 1;
                if disagree(&other) {
                    return true;
                }
                for (second, values) in &inputs[index + 1..] {
                    for value in values {
                        if tried > MAX_INPUTS {
                            return false;
                        }
                        other.values.insert(second.clone(), value.clone());
                        tried += 1;
                        if disagree(&other) {
                            return true;
                        }
                    }
                    if let Some(value) = self.get(second) {
                        other.values.insert(second.clone(), value.clone());
                    }
                }
            }
        }
        false
    }
}

/// Whether `expr` is a condition: with a value that is not known it is still
/// one of only two.
pub(super) fn is_condition(expr: &Expr) -> bool {
    match expr {
        Expr::Compare(_) => true,
        Expr::UnaryOp(unary) => matches!(unary.op, ast::UnaryOp::Not),
        Expr::BoolOp(both) => both.values.iter().all(is_condition),
        Expr::Call(call) => {
            matches!(call.func.as_ref(), Expr::Name(name)
                if matches!(name.id.as_str(), "bool" | "isinstance" | "any" | "all"))
        }
        _ => false,
    }
}

pub(super) fn value_of(expr: &Expr, names: &Names) -> Option<Value> {
    value_at(expr, names, 0)
}

fn value_at(expr: &Expr, names: &Names, depth: usize) -> Option<Value> {
    if depth > MAX_DEPTH {
        return None;
    }
    let read = |inner: &Expr| value_at(inner, names, depth + 1);
    let all = |items: &[Expr]| items.iter().map(read).collect::<Option<Vec<_>>>();
    let value = match expr {
        Expr::Constant(constant) => match &constant.value {
            Constant::None => Value::None,
            Constant::Bool(value) => Value::Bool(*value),
            Constant::Int(value) => Value::Int(value.to_string().parse().ok()?),
            Constant::Float(value) => Value::Float(*value),
            Constant::Str(value) => Value::Text(value.clone()),
            _ => return None,
        },
        Expr::Name(name) => names.get(name.id.as_str())?.clone(),
        Expr::List(list) => Value::List(all(&list.elts)?),
        Expr::Tuple(tuple) => Value::Tuple(all(&tuple.elts)?),
        Expr::UnaryOp(unary) => {
            let operand = read(&unary.operand)?;
            match (unary.op, &operand) {
                (ast::UnaryOp::Not, _) => Value::Bool(!operand.truthy()),
                (ast::UnaryOp::USub, Value::Float(value)) => Value::Float(-value),
                (ast::UnaryOp::USub, _) => Value::Int(operand.integer()?.checked_neg()?),
                (ast::UnaryOp::UAdd, Value::Float(value)) => Value::Float(*value),
                (ast::UnaryOp::UAdd, _) => Value::Int(operand.integer()?),
                (ast::UnaryOp::Invert, _) => return None,
            }
        }
        Expr::BinOp(binary) => arithmetic(binary.op, &read(&binary.left)?, &read(&binary.right)?)?,
        Expr::BoolOp(both) => {
            let mut last = None;
            for operand in &both.values {
                let value = read(operand)?;
                let stops = value.truthy() == matches!(both.op, BoolOp::Or);
                last = Some(value);
                if stops {
                    break;
                }
            }
            last?
        }
        Expr::IfExp(choice) => {
            if read(&choice.test)?.truthy() {
                read(&choice.body)?
            } else {
                read(&choice.orelse)?
            }
        }
        Expr::Compare(compare) => {
            let mut left = read(&compare.left)?;
            let mut holds = true;
            for (op, right) in compare.ops.iter().zip(&compare.comparators) {
                let right = read(right)?;
                holds = compared(*op, &left, &right)?;
                if !holds {
                    break;
                }
                left = right;
            }
            Value::Bool(holds)
        }
        Expr::JoinedStr(joined) => {
            let mut text = String::new();
            for part in &joined.values {
                match part {
                    Expr::FormattedValue(field)
                        if field.format_spec.is_none()
                            && matches!(field.conversion, ConversionFlag::None) =>
                    {
                        text.push_str(&as_text(&read(&field.value)?)?);
                    }
                    Expr::Constant(_) => text.push_str(&as_text(&read(part)?)?),
                    _ => return None,
                }
            }
            Value::Text(text)
        }
        Expr::Call(call) => called(call, names, depth)?,
        _ => return None,
    };
    match &value {
        Value::Text(text) if text.len() > MAX_TEXT => None,
        Value::Float(number) if !number.is_finite() => None,
        _ => Some(value),
    }
}

fn arithmetic(op: Operator, left: &Value, right: &Value) -> Option<Value> {
    if let (Value::Text(left), Value::Text(right)) = (left, right) {
        return matches!(op, Operator::Add).then(|| Value::Text(format!("{left}{right}")));
    }
    if let (Some(left), Some(right)) = (left.integer(), right.integer())
        && !matches!(op, Operator::Div)
    {
        return Some(Value::Int(match op {
            Operator::Add => left.checked_add(right)?,
            Operator::Sub => left.checked_sub(right)?,
            Operator::Mult => left.checked_mul(right)?,
            Operator::Pow => left.checked_pow(u32::try_from(right).ok()?)?,
            // Python rounds the quotient down and gives the rest the sign of
            // the divisor.
            Operator::FloorDiv | Operator::Mod => {
                let (quotient, rest) = (left.checked_div(right)?, left.checked_rem(right)?);
                let down = rest != 0 && (rest < 0) != (right < 0);
                if matches!(op, Operator::Mod) {
                    if down { rest.checked_add(right)? } else { rest }
                } else if down {
                    quotient.checked_sub(1)?
                } else {
                    quotient
                }
            }
            _ => return None,
        }));
    }
    let (left, right) = (left.number()?, right.number()?);
    Some(Value::Float(match op {
        Operator::Add => left + right,
        Operator::Sub => left - right,
        Operator::Mult => left * right,
        Operator::Div if right.abs() > 0.0 => left / right,
        _ => return None,
    }))
}

fn compared(op: CmpOp, left: &Value, right: &Value) -> Option<bool> {
    use std::cmp::Ordering::{Equal, Greater, Less};
    Some(match op {
        CmpOp::Eq => left.equals(right),
        CmpOp::NotEq => !left.equals(right),
        CmpOp::Lt => left.order(right)? == Less,
        CmpOp::LtE => matches!(left.order(right)?, Less | Equal),
        CmpOp::Gt => left.order(right)? == Greater,
        CmpOp::GtE => matches!(left.order(right)?, Greater | Equal),
        CmpOp::Is | CmpOp::IsNot => {
            let same = match (left, right) {
                (Value::None, Value::None) => true,
                (Value::None, _) | (_, Value::None) => false,
                _ => return None,
            };
            same == matches!(op, CmpOp::Is)
        }
        CmpOp::In | CmpOp::NotIn => {
            let found = match (left, right) {
                (_, Value::List(items) | Value::Tuple(items)) => {
                    items.iter().any(|item| item.equals(left))
                }
                (Value::Text(part), Value::Text(whole)) => whole.contains(part.as_str()),
                _ => return None,
            };
            found == matches!(op, CmpOp::In)
        }
    })
}

/// `str(value)`, for the values whose text needs no formatting rule.
fn as_text(value: &Value) -> Option<String> {
    match value {
        Value::Text(text) => Some(text.clone()),
        Value::Int(value) => Some(value.to_string()),
        Value::Bool(true) => Some("True".to_string()),
        Value::Bool(false) => Some("False".to_string()),
        Value::None => Some("None".to_string()),
        _ => None,
    }
}

fn called(call: &ast::ExprCall, names: &Names, depth: usize) -> Option<Value> {
    if !call.keywords.is_empty() {
        return None;
    }
    let read = |inner: &Expr| value_at(inner, names, depth + 1);
    match call.func.as_ref() {
        Expr::Name(name) if !names.is_bound(name.id.as_str()) => {
            let arguments = call.args.iter().map(read).collect::<Option<Vec<_>>>()?;
            match (name.id.as_str(), arguments.as_slice()) {
                ("abs", [Value::Float(value)]) => Some(Value::Float(value.abs())),
                ("abs", [value]) => Some(Value::Int(value.integer()?.checked_abs()?)),
                ("bool", [value]) => Some(Value::Bool(value.truthy())),
                ("str", [value]) => as_text(value).map(Value::Text),
                ("int" | "round", [Value::Int(value)]) => Some(Value::Int(*value)),
                ("int", [Value::Text(text)])
                    if !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()) =>
                {
                    Some(Value::Int(text.parse().ok()?))
                }
                ("len", [Value::Text(text)]) => {
                    Some(Value::Int(i128::try_from(text.chars().count()).ok()?))
                }
                ("len", [Value::List(items) | Value::Tuple(items)]) => {
                    Some(Value::Int(i128::try_from(items.len()).ok()?))
                }
                ("list", [Value::List(items) | Value::Tuple(items)]) => {
                    Some(Value::List(items.clone()))
                }
                ("tuple", [Value::List(items) | Value::Tuple(items)]) => {
                    Some(Value::Tuple(items.clone()))
                }
                (which @ ("min" | "max"), [first, rest @ ..]) if !rest.is_empty() => {
                    let wanted = if which == "min" {
                        std::cmp::Ordering::Less
                    } else {
                        std::cmp::Ordering::Greater
                    };
                    let mut best = first;
                    for value in rest {
                        if value.order(best)? == wanted {
                            best = value;
                        }
                    }
                    Some(best.clone())
                }
                _ => None,
            }
        }
        Expr::Attribute(method) if call.args.is_empty() => {
            let Value::Text(text) = read(&method.value)? else {
                return None;
            };
            // On printable ASCII these mean the same in Python and in Rust.
            if !text.bytes().all(|byte| (0x20..0x7f).contains(&byte)) {
                return None;
            }
            Some(Value::Text(match method.attr.as_str() {
                "upper" => text.to_ascii_uppercase(),
                "lower" => text.to_ascii_lowercase(),
                "strip" => text.trim_matches(' ').to_string(),
                "lstrip" => text.trim_start_matches(' ').to_string(),
                "rstrip" => text.trim_end_matches(' ').to_string(),
                _ => return None,
            }))
        }
        _ => None,
    }
}

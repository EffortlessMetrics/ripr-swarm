//! The values a run holds, the types that bound them, and what the standard
//! library's methods answer on them.

use ra_ap_syntax::{
    AstNode,
    ast::{self, ArithOp, HasGenericArgs},
};
use std::cmp::Ordering;

/// The longest text or list one run builds.
pub(super) const MAX_LENGTH: usize = 4_096;

/// The bounds of an integer type.
pub(super) type Range = (i128, i128);

/// What every target's `usize` holds.
const USIZE: Range = (0, u16::MAX as i128);

#[derive(Clone, Debug)]
pub(super) enum Value {
    /// An integer, and its type where the program states one.
    Int(i128, Option<Range>),
    Bool(bool),
    Char(char),
    /// `std::cmp::Ordering`
    Order(Ordering),
    Text(String),
    List(Vec<Value>),
    /// An iterator's remaining items.
    Items(Vec<Value>),
    /// Entries of a map, one per key.
    Map(Vec<(Value, Value)>),
    Tuple(Vec<Value>),
    Record(Record),
    None,
    Some(Box<Value>),
    Ok(Box<Value>),
    Err(Box<Value>),
}

/// A value of a struct the owner's file declares.
#[derive(Clone, Debug)]
pub(super) struct Record {
    pub(super) name: String,
    pub(super) fields: Vec<(String, Value)>,
    /// Whether `==` compares the fields, and `clone()` copies them.
    pub(super) compares: bool,
    pub(super) clones: bool,
}

impl Value {
    /// Whether the two values are equal, or nothing when they are not of one
    /// comparable type as far as this reader sees.
    pub(super) fn equals(&self, other: &Self) -> Option<bool> {
        let all = |left: &[Self], right: &[Self]| {
            let mut equal = left.len() == right.len();
            for (left, right) in left.iter().zip(right) {
                equal &= left.equals(right)?;
            }
            Some(equal)
        };
        Some(match (self, other) {
            (Self::Int(left, _), Self::Int(right, _)) => left == right,
            (Self::Bool(left), Self::Bool(right)) => left == right,
            (Self::Char(left), Self::Char(right)) => left == right,
            (Self::Order(left), Self::Order(right)) => left == right,
            (Self::Text(left), Self::Text(right)) => left == right,
            (Self::List(left), Self::List(right)) => all(left, right)?,
            (Self::Tuple(left), Self::Tuple(right)) if left.len() == right.len() => {
                all(left, right)?
            }
            (Self::Record(left), Self::Record(right))
                if left.name == right.name && left.compares =>
            {
                let mut equal = true;
                for ((_, left), (_, right)) in left.fields.iter().zip(&right.fields) {
                    equal &= left.equals(right)?;
                }
                equal
            }
            (Self::Map(left), Self::Map(right)) => {
                let mut equal = left.len() == right.len();
                for (key, value) in left {
                    equal &= match looked_up(right, key)? {
                        Some(held) => held.equals(value)?,
                        None => false,
                    };
                }
                equal
            }
            (Self::None, Self::None) => true,
            (Self::None, Self::Some(_)) | (Self::Some(_), Self::None) => false,
            (Self::Some(left), Self::Some(right))
            | (Self::Ok(left), Self::Ok(right))
            | (Self::Err(left), Self::Err(right)) => left.equals(right)?,
            (Self::Ok(_), Self::Err(_)) | (Self::Err(_), Self::Ok(_)) => false,
            _ => return None,
        })
    }

    pub(super) fn untyped(number: i128) -> Self {
        Self::Int(number, None)
    }

    pub(super) fn size(length: usize) -> Option<Self> {
        let length = i128::try_from(length).ok()?;
        (length <= USIZE.1).then_some(Self::Int(length, Some(USIZE)))
    }

    pub(super) fn option(value: Option<Self>) -> Self {
        value.map_or(Self::None, |value| Self::Some(Box::new(value)))
    }

    /// The order of two values of one ordered type.
    pub(super) fn order(&self, other: &Self) -> Option<Ordering> {
        Some(match (self, other) {
            (Self::Int(left, _), Self::Int(right, _)) => left.cmp(right),
            (Self::Bool(left), Self::Bool(right)) => left.cmp(right),
            (Self::Char(left), Self::Char(right)) => left.cmp(right),
            (Self::Text(left), Self::Text(right)) => left.cmp(right),
            _ => return None,
        })
    }

    /// What `Display` writes.
    pub(super) fn displayed(&self) -> Option<String> {
        Some(match self {
            Self::Int(number, _) => number.to_string(),
            Self::Bool(value) => value.to_string(),
            Self::Char(value) => value.to_string(),
            Self::Text(text) => text.clone(),
            _ => return None,
        })
    }
}

/// A declared type this reader knows every value of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Type {
    Int(Range),
    Bool,
    Char,
    Text,
    List(Box<Type>),
    /// `[T; N]`
    Array(Box<Type>, usize),
    Map(Box<Type>, Box<Type>),
    Tuple(Vec<Type>),
    Option(Box<Type>),
    Result(Box<Type>, Box<Type>),
    /// A struct the owner's file declares.
    Record(String),
    /// `_` in an annotation.
    Any,
}

impl Type {
    /// Reads `ty`, a type written in a function of `this` where that function
    /// belongs to a struct. `records` tells which names are structs.
    pub(super) fn read(
        ty: &ast::Type,
        this: Option<&str>,
        records: &dyn Fn(&str) -> bool,
    ) -> Option<Self> {
        Self::read_at(ty, this, records, 0)
    }

    fn read_at(
        ty: &ast::Type,
        this: Option<&str>,
        records: &dyn Fn(&str) -> bool,
        depth: usize,
    ) -> Option<Self> {
        if depth > 8 {
            return None;
        }
        let inner = |ty: ast::Type| Self::read_at(&ty, this, records, depth + 1);
        match ty {
            ast::Type::InferType(_) => Some(Self::Any),
            ast::Type::ParenType(paren) => inner(paren.ty()?),
            // Through `&mut` the owner would write to the caller's value.
            ast::Type::RefType(reference) => reference
                .mut_token()
                .is_none()
                .then(|| reference.ty())?
                .and_then(inner),
            ast::Type::SliceType(slice) => Some(Self::List(Box::new(inner(slice.ty()?)?))),
            ast::Type::ArrayType(array) => {
                let length = array.const_arg()?.expr()?;
                let Value::Int(length, _) = literal(&length)? else {
                    return None;
                };
                Some(Self::Array(
                    Box::new(inner(array.ty()?)?),
                    usize::try_from(length).ok()?,
                ))
            }
            ast::Type::TupleType(tuple) => tuple
                .fields()
                .map(inner)
                .collect::<Option<Vec<_>>>()
                .filter(|fields| !fields.is_empty())
                .map(Self::Tuple),
            ast::Type::PathType(path) => {
                let path = path.path()?;
                let segment = path.segment()?;
                let head = path
                    .qualifier()
                    .map(|qualifier| compact(qualifier.syntax()));
                let name = segment.name_ref()?.text().to_string();
                let arguments = match segment.generic_arg_list() {
                    None => Vec::new(),
                    Some(list) => list
                        .generic_args()
                        .filter(|argument| !matches!(argument, ast::GenericArg::LifetimeArg(_)))
                        .map(|argument| match argument {
                            ast::GenericArg::TypeArg(argument) => inner(argument.ty()?),
                            _ => None,
                        })
                        .collect::<Option<Vec<_>>>()?,
                };
                match (head.as_deref(), name.as_str(), arguments.as_slice()) {
                    (None, "bool", []) => Some(Self::Bool),
                    (None, "char", []) => Some(Self::Char),
                    (None, "str" | "String", []) => Some(Self::Text),
                    (None, "Vec", [item]) => Some(Self::List(Box::new(item.clone()))),
                    (None, "Option", [item]) => Some(Self::Option(Box::new(item.clone()))),
                    (None, "Result", [value, error]) => Some(Self::Result(
                        Box::new(value.clone()),
                        Box::new(error.clone()),
                    )),
                    (None | Some("std::collections"), "HashMap" | "BTreeMap", [key, value]) => {
                        Some(Self::Map(Box::new(key.clone()), Box::new(value.clone())))
                    }
                    (None, "Self", []) => Some(Self::Record(this?.to_string())),
                    (None, name, []) => range(name)
                        .map(Self::Int)
                        .or_else(|| records(name).then(|| Self::Record(name.to_string()))),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// What `Default::default()` gives for a type of the standard library.
    pub(super) fn default(&self) -> Option<Value> {
        Some(match self {
            Self::Int(range) => Value::Int(0, Some(*range)),
            Self::Bool => Value::Bool(false),
            Self::Char => Value::Char('\0'),
            Self::Text => Value::Text(String::new()),
            Self::List(_) => Value::List(Vec::new()),
            Self::Array(item, length) if *length <= MAX_LENGTH => {
                Value::List(vec![item.default()?; *length])
            }
            Self::Map(..) => Value::Map(Vec::new()),
            Self::Tuple(items) => Value::Tuple(
                items
                    .iter()
                    .map(Self::default)
                    .collect::<Option<Vec<_>>>()?,
            ),
            Self::Option(_) => Value::None,
            _ => return None,
        })
    }

    /// `value` as this type holds it, or nothing when it cannot be one.
    pub(super) fn hold(&self, value: Value) -> Option<Value> {
        let all = |ty: &Self, items: Vec<Value>| {
            items
                .into_iter()
                .map(|item| ty.hold(item))
                .collect::<Option<Vec<_>>>()
        };
        Some(match (self, value) {
            (Self::Any, value) => value,
            (Self::Int(range), Value::Int(number, stated)) => {
                if stated.is_some_and(|stated| stated != *range)
                    || !(range.0..=range.1).contains(&number)
                {
                    return None;
                }
                Value::Int(number, Some(*range))
            }
            (Self::Bool, value @ Value::Bool(_))
            | (Self::Char, value @ Value::Char(_))
            | (Self::Text, value @ Value::Text(_)) => value,
            (Self::List(item), Value::List(items)) => Value::List(all(item, items)?),
            (Self::Array(item, length), Value::List(items)) if items.len() == *length => {
                Value::List(all(item, items)?)
            }
            (Self::Map(key, value), Value::Map(entries)) => Value::Map(
                entries
                    .into_iter()
                    .map(|(at, held)| Some((key.hold(at)?, value.hold(held)?)))
                    .collect::<Option<Vec<_>>>()?,
            ),
            (Self::Tuple(types), Value::Tuple(items)) if types.len() == items.len() => {
                Value::Tuple(
                    types
                        .iter()
                        .zip(items)
                        .map(|(ty, item)| ty.hold(item))
                        .collect::<Option<Vec<_>>>()?,
                )
            }
            (Self::Record(name), Value::Record(record)) if *name == record.name => {
                Value::Record(record)
            }
            (Self::Option(_), Value::None) => Value::None,
            (Self::Option(item), Value::Some(value)) => Value::Some(Box::new(item.hold(*value)?)),
            (Self::Result(item, _), Value::Ok(value)) => Value::Ok(Box::new(item.hold(*value)?)),
            (Self::Result(_, item), Value::Err(value)) => Value::Err(Box::new(item.hold(*value)?)),
            _ => return None,
        })
    }
}

/// The bounds of the integer type `name`. The width of `usize` and `isize` is
/// the target's, so only what every target holds is read.
pub(super) fn range(name: &str) -> Option<Range> {
    Some(match name {
        "i8" => (i8::MIN.into(), i8::MAX.into()),
        "i16" => (i16::MIN.into(), i16::MAX.into()),
        "i32" => (i32::MIN.into(), i32::MAX.into()),
        "i64" => (i64::MIN.into(), i64::MAX.into()),
        "u8" => (0, u8::MAX.into()),
        "u16" => (0, u16::MAX.into()),
        "u32" => (0, u32::MAX.into()),
        "u64" => (0, u64::MAX.into()),
        "usize" => USIZE,
        "isize" => (i16::MIN.into(), i16::MAX.into()),
        _ => return None,
    })
}

pub(super) fn compact(node: &ra_ap_syntax::SyntaxNode) -> String {
    node.text().to_string().split_whitespace().collect()
}

/// A method call whose arguments are values.
pub(super) fn plain_method(
    name: &str,
    receiver: Value,
    arguments: &[Value],
    stated: Option<&Type>,
) -> Option<Value> {
    // A copy of the value, or a view of it.
    if arguments.is_empty()
        && matches!(name, "clone" | "to_owned")
        && !matches!(receiver, Value::Items(_) | Value::Record(_))
    {
        return Some(receiver);
    }
    if let ("cmp", [other]) = (name, arguments) {
        return receiver.order(other).map(Value::Order);
    }
    match receiver {
        Value::Order(order) => match (name, arguments) {
            ("reverse", []) => Some(Value::Order(order.reverse())),
            ("then", [Value::Order(next)]) => Some(Value::Order(order.then(*next))),
            _ => None,
        },
        Value::Text(text) => text_method(name, &text, arguments),
        Value::List(items) => list_method(name, items, arguments),
        Value::Items(items) => items_method(name, items, arguments, stated),
        Value::Map(entries) => match (name, arguments) {
            ("get", [key]) => Some(Value::option(looked_up(&entries, key)?)),
            ("contains_key", [key]) => Some(Value::Bool(looked_up(&entries, key)?.is_some())),
            ("len", []) => Value::size(entries.len()),
            ("is_empty", []) => Some(Value::Bool(entries.is_empty())),
            _ => None,
        },
        Value::Int(number, ty) => match (name, arguments) {
            ("to_string", []) => Some(Value::Text(number.to_string())),
            ("abs", []) => integer(number.abs(), Some(ty?)),
            ("min" | "max", [Value::Int(other, second)]) => {
                let ty = shared(ty, *second)?;
                integer(
                    if name == "min" {
                        number.min(*other)
                    } else {
                        number.max(*other)
                    },
                    ty,
                )
            }
            ("clamp", [Value::Int(low, _), Value::Int(high, _)]) if low <= high => {
                integer(number.clamp(*low, *high), ty)
            }
            ("pow", [Value::Int(power, _)]) => {
                integer(number.checked_pow(u32::try_from(*power).ok()?)?, Some(ty?))
            }
            ("abs_diff", [Value::Int(other, second)]) if ty.is_some_and(|(low, _)| low == 0) => {
                integer((number - other).abs(), shared(ty, *second)?)
            }
            ("is_positive", []) => Some(Value::Bool(number > 0)),
            ("is_negative", []) => Some(Value::Bool(number < 0)),
            (_, [Value::Int(other, second)]) => {
                let (mode, op) = name.split_once('_')?;
                stated_overflow(mode, op, number, *other, shared(ty, *second)??)
            }
            _ => None,
        },
        Value::Bool(value) => match (name, arguments) {
            ("to_string", []) => Some(Value::Text(value.to_string())),
            _ => None,
        },
        Value::Char(value) => match (name, arguments) {
            ("to_string", []) => Some(Value::Text(value.to_string())),
            _ => char_method(name, value, arguments),
        },
        Value::Some(value) => match (name, arguments) {
            ("is_some", []) => Some(Value::Bool(true)),
            ("is_none", []) => Some(Value::Bool(false)),
            ("unwrap" | "unwrap_or_default", []) | ("expect" | "unwrap_or", [_]) => Some(*value),
            ("copied" | "cloned" | "as_ref" | "as_deref", []) => Some(Value::Some(value)),
            ("ok_or", [_]) => Some(Value::Ok(value)),
            ("or", [_]) => Some(Value::Some(value)),
            _ => None,
        },
        Value::None => match (name, arguments) {
            ("is_some", []) => Some(Value::Bool(false)),
            ("is_none", []) => Some(Value::Bool(true)),
            ("unwrap_or", [other]) | ("or", [other @ (Value::Some(_) | Value::None)]) => {
                Some(other.clone())
            }
            ("copied" | "cloned" | "as_ref" | "as_deref", []) => Some(Value::None),
            ("ok_or", [error]) => Some(Value::Err(Box::new(error.clone()))),
            _ => None,
        },
        Value::Ok(value) => match (name, arguments) {
            ("is_ok", []) => Some(Value::Bool(true)),
            ("is_err", []) => Some(Value::Bool(false)),
            ("unwrap" | "unwrap_or_default", []) | ("expect" | "unwrap_or", [_]) => Some(*value),
            ("ok", []) => Some(Value::Some(value)),
            ("err", []) => Some(Value::None),
            _ => None,
        },
        Value::Err(error) => match (name, arguments) {
            ("is_ok", []) => Some(Value::Bool(false)),
            ("is_err", []) => Some(Value::Bool(true)),
            ("unwrap_err", []) | ("expect_err", [_]) => Some(*error),
            ("unwrap_or", [other]) => Some(other.clone()),
            ("ok", []) => Some(Value::None),
            ("err", []) => Some(Value::Some(error)),
            _ => None,
        },
        Value::Record(record) => (name == "clone" && arguments.is_empty() && record.clones)
            .then_some(Value::Record(record)),
        Value::Tuple(_) => None,
    }
}

fn text_method(name: &str, text: &str, arguments: &[Value]) -> Option<Value> {
    let texts = |parts: Vec<&str>| {
        Value::Items(
            parts
                .into_iter()
                .map(|part| Value::Text(part.to_string()))
                .collect(),
        )
    };
    let view = |part: &str| Some(Value::Text(part.to_string()));
    let part = |part: Option<&str>| {
        Some(Value::option(
            part.map(|part| Value::Text(part.to_string())),
        ))
    };
    match (name, arguments) {
        ("len", []) => Value::size(text.len()),
        ("is_empty", []) => Some(Value::Bool(text.is_empty())),
        ("to_string" | "as_str" | "into_string", []) => view(text),
        ("trim", []) => view(text.trim()),
        ("trim_start", []) => view(text.trim_start()),
        ("trim_end", []) => view(text.trim_end()),
        ("to_ascii_lowercase", []) => view(&text.to_ascii_lowercase()),
        ("to_ascii_uppercase", []) => view(&text.to_ascii_uppercase()),
        // The tables for other letters depend on the standard library.
        ("to_lowercase", []) if text.is_ascii() => view(&text.to_ascii_lowercase()),
        ("to_uppercase", []) if text.is_ascii() => view(&text.to_ascii_uppercase()),
        ("eq_ignore_ascii_case", [Value::Text(other)]) => {
            Some(Value::Bool(text.eq_ignore_ascii_case(other)))
        }
        ("chars", []) => Some(Value::Items(text.chars().map(Value::Char).collect())),
        ("split_whitespace", []) => Some(texts(text.split_whitespace().collect())),
        ("lines", []) => Some(texts(text.lines().collect())),
        ("repeat", [Value::Int(count, _)]) => {
            let count = usize::try_from(*count).ok()?;
            if text.len().checked_mul(count)? > MAX_LENGTH {
                return None;
            }
            view(&text.repeat(count))
        }
        ("starts_with", [Value::Text(other)]) => {
            Some(Value::Bool(text.starts_with(other.as_str())))
        }
        ("starts_with", [Value::Char(other)]) => Some(Value::Bool(text.starts_with(*other))),
        ("ends_with", [Value::Text(other)]) => Some(Value::Bool(text.ends_with(other.as_str()))),
        ("ends_with", [Value::Char(other)]) => Some(Value::Bool(text.ends_with(*other))),
        ("contains", [Value::Text(other)]) => Some(Value::Bool(text.contains(other.as_str()))),
        ("contains", [Value::Char(other)]) => Some(Value::Bool(text.contains(*other))),
        ("strip_prefix", [Value::Text(other)]) => part(text.strip_prefix(other.as_str())),
        ("strip_prefix", [Value::Char(other)]) => part(text.strip_prefix(*other)),
        ("strip_suffix", [Value::Text(other)]) => part(text.strip_suffix(other.as_str())),
        ("strip_suffix", [Value::Char(other)]) => part(text.strip_suffix(*other)),
        ("split", [Value::Text(other)]) => Some(texts(text.split(other.as_str()).collect())),
        ("split", [Value::Char(other)]) => Some(texts(text.split(*other).collect())),
        ("replace", [Value::Text(from), Value::Text(to)]) => {
            view(&short(text.replace(from.as_str(), to))?)
        }
        ("replace", [Value::Char(from), Value::Text(to)]) => view(&short(text.replace(*from, to))?),
        _ => None,
    }
}

fn char_method(name: &str, value: char, arguments: &[Value]) -> Option<Value> {
    if !arguments.is_empty() {
        return None;
    }
    Some(match name {
        "is_ascii_digit" => Value::Bool(value.is_ascii_digit()),
        "is_ascii_alphabetic" => Value::Bool(value.is_ascii_alphabetic()),
        "is_ascii_alphanumeric" => Value::Bool(value.is_ascii_alphanumeric()),
        "is_ascii_lowercase" => Value::Bool(value.is_ascii_lowercase()),
        "is_ascii_uppercase" => Value::Bool(value.is_ascii_uppercase()),
        "is_ascii_punctuation" => Value::Bool(value.is_ascii_punctuation()),
        "is_ascii_whitespace" => Value::Bool(value.is_ascii_whitespace()),
        "to_ascii_lowercase" => Value::Char(value.to_ascii_lowercase()),
        "to_ascii_uppercase" => Value::Char(value.to_ascii_uppercase()),
        // The tables for other letters depend on the standard library.
        "is_alphabetic" if value.is_ascii() => Value::Bool(value.is_alphabetic()),
        "is_numeric" if value.is_ascii() => Value::Bool(value.is_numeric()),
        "is_alphanumeric" if value.is_ascii() => Value::Bool(value.is_alphanumeric()),
        "is_whitespace" if value.is_ascii() => Value::Bool(value.is_whitespace()),
        "is_lowercase" if value.is_ascii() => Value::Bool(value.is_lowercase()),
        "is_uppercase" if value.is_ascii() => Value::Bool(value.is_uppercase()),
        _ => return None,
    })
}

fn list_method(name: &str, items: Vec<Value>, arguments: &[Value]) -> Option<Value> {
    match (name, arguments) {
        ("len", []) => Value::size(items.len()),
        ("is_empty", []) => Some(Value::Bool(items.is_empty())),
        ("iter" | "into_iter", []) => Some(Value::Items(items)),
        ("to_vec" | "as_slice", []) => Some(Value::List(items)),
        ("first", []) => Some(Value::option(items.into_iter().next())),
        ("last", []) => Some(Value::option(items.into_iter().next_back())),
        ("get", [Value::Int(at, _)]) => {
            let at = usize::try_from(*at).ok()?;
            Some(Value::option(items.into_iter().nth(at)))
        }
        ("contains", [item]) => holds_item(&items, item).map(Value::Bool),
        ("join", [Value::Text(between)]) => {
            let parts = items
                .into_iter()
                .map(|item| match item {
                    Value::Text(text) => Some(text),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            Some(Value::Text(short(parts.join(between))?))
        }
        _ => None,
    }
}

fn holds_item(items: &[Value], item: &Value) -> Option<bool> {
    let mut held = false;
    for other in items {
        held |= other.equals(item)?;
    }
    Some(held)
}

fn items_method(
    name: &str,
    items: Vec<Value>,
    arguments: &[Value],
    stated: Option<&Type>,
) -> Option<Value> {
    match (name, arguments) {
        ("copied" | "cloned" | "into_iter" | "iter", []) => Some(Value::Items(items)),
        // Of the standard iterators only a range has this method.
        ("contains", [item @ Value::Int(..)]) => holds_item(&items, item).map(Value::Bool),
        ("chain", [Value::Items(more) | Value::List(more)]) => {
            Some(Value::Items([items, more.clone()].concat()))
        }
        ("zip", [Value::Items(more) | Value::List(more)]) => Some(Value::Items(
            items
                .into_iter()
                .zip(more)
                .map(|(left, right)| Value::Tuple(vec![left, right.clone()]))
                .collect(),
        )),
        ("rev", []) => Some(Value::Items(items.into_iter().rev().collect())),
        ("count", []) => Value::size(items.len()),
        ("last", []) => Some(Value::option(items.into_iter().next_back())),
        ("enumerate", []) => items
            .into_iter()
            .enumerate()
            .map(|(at, item)| Some(Value::Tuple(vec![Value::size(at)?, item])))
            .collect::<Option<Vec<_>>>()
            .map(Value::Items),
        ("take" | "skip", [Value::Int(count, _)]) => {
            let count = usize::try_from(*count).ok()?;
            Some(Value::Items(if name == "take" {
                items.into_iter().take(count).collect()
            } else {
                items.into_iter().skip(count).collect()
            }))
        }
        ("sum" | "product", []) => {
            let ty = match stated {
                Some(Type::Int(range)) => Some(*range),
                Some(_) => return None,
                None => None,
            };
            let mut total = Value::Int(i128::from(name == "product"), ty);
            let op = if name == "sum" {
                ArithOp::Add
            } else {
                ArithOp::Mul
            };
            for item in &items {
                total = arithmetic(op, &total, item)?;
            }
            Some(total)
        }
        // Of equal items `max` keeps the last and `min` the first; equal
        // values are the same here.
        ("max", []) => Some(Value::option(sorted(&items)?.pop())),
        ("min", []) => Some(Value::option(sorted(&items)?.into_iter().next())),
        _ => None,
    }
}

pub(super) fn sorted(items: &[Value]) -> Option<Vec<Value>> {
    for pair in items.windows(2) {
        if let [left, right] = pair {
            left.order(right)?;
        }
    }
    let mut items = items.to_vec();
    items.sort_by(|left, right| left.order(right).unwrap_or(Ordering::Equal));
    Some(items)
}

/// What `collect()` builds from `items` for the type `ty`.
pub(super) fn collected(items: Vec<Value>, ty: &Type) -> Option<Value> {
    match ty {
        Type::List(_) => ty.hold(Value::List(items)),
        Type::Text => {
            let parts = items
                .iter()
                .map(|item| match item {
                    Value::Char(_) | Value::Text(_) => item.displayed(),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            Some(Value::Text(short(parts.concat())?))
        }
        Type::Map(..) => ty.hold(mapped(items)?),
        _ => None,
    }
}

/// The map whose entries are the pairs `items`.
pub(super) fn mapped(items: Vec<Value>) -> Option<Value> {
    let mut entries = Vec::new();
    for item in items {
        let Value::Tuple(pair) = item else {
            return None;
        };
        let [key, value] = <[Value; 2]>::try_from(pair).ok()?;
        enter(&mut entries, key, value)?;
    }
    Some(Value::Map(entries))
}

/// Writes an entry; a later one with the same key replaces the earlier.
pub(super) fn enter(entries: &mut Vec<(Value, Value)>, key: Value, value: Value) -> Option<()> {
    for (held, old) in entries.iter_mut() {
        if held.equals(&key)? {
            *old = value;
            return Some(());
        }
    }
    entries.push((key, value));
    Some(())
}

/// The value at `key`, or nothing when a key cannot be compared with it.
pub(super) fn looked_up(entries: &[(Value, Value)], key: &Value) -> Option<Option<Value>> {
    for (held, value) in entries {
        if held.equals(key)? {
            return Some(Some(value.clone()));
        }
    }
    Some(None)
}

pub(super) fn short(text: String) -> Option<String> {
    (text.len() <= MAX_LENGTH).then_some(text)
}

/// The one type two integers of an operation share.
fn shared(left: Option<Range>, right: Option<Range>) -> Option<Option<Range>> {
    match (left, right) {
        (Some(left), Some(right)) => (left == right).then_some(Some(left)),
        (left, right) => Some(left.or(right)),
    }
}

/// An integer its type holds. One of no stated type must fit every type, so
/// that no width can change it.
pub(super) fn integer(number: i128, ty: Option<Range>) -> Option<Value> {
    let (low, high) = ty.unwrap_or((i8::MIN.into(), i8::MAX.into()));
    (low..=high)
        .contains(&number)
        .then_some(Value::Int(number, ty))
}

/// `checked_`, `saturating_` and `wrapping_` arithmetic in the type `ty`.
fn stated_overflow(mode: &str, op: &str, left: i128, right: i128, ty: Range) -> Option<Value> {
    let exact = match op {
        "add" => left.checked_add(right)?,
        "sub" => left.checked_sub(right)?,
        "mul" => left.checked_mul(right)?,
        "div" | "rem" if right == 0 && mode == "checked" => return Some(Value::option(None)),
        "div" if mode == "checked" => left.checked_div(right)?,
        "rem" if mode == "checked" && right != -1 => left.checked_rem(right)?,
        _ => return None,
    };
    let (low, high) = ty;
    let inside = (low..=high).contains(&exact);
    // How far `usize` and `isize` reach depends on the target. Only below zero
    // is outside every `usize`.
    if !inside && (ty == USIZE && exact > high || Some(ty) == range("isize")) {
        return None;
    }
    match mode {
        "checked" => Some(Value::option(inside.then_some(Value::Int(exact, Some(ty))))),
        "saturating" => integer(exact.clamp(low, high), Some(ty)),
        // `0usize.wrapping_sub(1)` is the target's own maximum.
        "wrapping" if inside => integer(exact, Some(ty)),
        "wrapping" if ty != USIZE => {
            integer((exact - low).rem_euclid(high - low + 1) + low, Some(ty))
        }
        _ => None,
    }
}

pub(super) fn arithmetic(op: ArithOp, left: &Value, right: &Value) -> Option<Value> {
    let (Value::Int(left, first), Value::Int(right, second)) = (left, right) else {
        return None;
    };
    let ty = shared(*first, *second)?;
    integer(
        match op {
            ArithOp::Add => left.checked_add(*right)?,
            ArithOp::Sub => left.checked_sub(*right)?,
            ArithOp::Mul => left.checked_mul(*right)?,
            ArithOp::Div => left.checked_div(*right)?,
            // `MIN % -1` overflows.
            ArithOp::Rem if *right != -1 => left.checked_rem(*right)?,
            _ => return None,
        },
        ty,
    )
}

/// The value of an integer, `bool`, `char` or text literal.
pub(super) fn literal(expression: &ast::Expr) -> Option<Value> {
    let ast::Expr::Literal(literal) = expression else {
        return None;
    };
    match literal.kind() {
        ast::LiteralKind::IntNumber(number) => {
            let ty = match number.suffix() {
                None => None,
                Some(suffix) => Some(range(suffix)?),
            };
            let number = i128::try_from(number.value().ok()?).ok()?;
            match ty {
                Some(_) => integer(number, ty),
                None => Some(Value::untyped(number)),
            }
        }
        ast::LiteralKind::Bool(value) => Some(Value::Bool(value)),
        ast::LiteralKind::Char(value) => value.value().ok().map(Value::Char),
        ast::LiteralKind::String(text) => {
            text.value().ok().map(|text| Value::Text(text.into_owned()))
        }
        _ => None,
    }
}

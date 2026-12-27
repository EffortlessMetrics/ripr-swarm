//! Values the static reader can follow through test and package source.

use super::syntax::{Ex, Kind, Lit};
use super::types::Ty;
use std::cmp::Ordering;
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
pub(super) enum Num {
    Int(i128),
    Float(f64),
}

impl Num {
    pub(super) fn float(self) -> f64 {
        match self {
            Num::Int(value) => value as f64,
            Num::Float(value) => value,
        }
    }

    pub(super) fn order(self, other: Self) -> Option<Ordering> {
        match (self, other) {
            (Num::Int(a), Num::Int(b)) => Some(a.cmp(&b)),
            _ => self.float().partial_cmp(&other.float()),
        }
    }

    pub(super) fn same(self, other: Self) -> bool {
        let both_nan = self.float().is_nan() && other.float().is_nan();
        both_nan || self.order(other) == Some(Ordering::Equal)
    }
}

/// How much of a call's result a value still carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Carry {
    Whole,
    Part,
}

#[derive(Clone, Debug)]
pub(super) enum Val {
    Unknown,
    /// The type is known and the value is not.
    Typed(Ty),
    Num(Ty, Num),
    Bool(bool),
    Str(String),
    Symbol(String),
    Type(Ty),
    /// A package function, by key.
    Package(String),
    /// Any other named function.
    Other(String),
    /// A function defined in test code, by its index in the machine.
    Local(usize),
    Tuple(Vec<Val>),
    Vector(Vec<Val>),
    /// `a:b` with integer ends.
    Range(i128, i128),
    /// The result of recorded test call `.0`.
    Traced(usize, Carry, Arc<Val>),
}

impl Val {
    pub(super) fn plain(&self) -> &Val {
        match self {
            Val::Traced(_, _, inner) => inner.plain(),
            other => other,
        }
    }

    pub(super) fn trace(&self) -> Option<(usize, Carry)> {
        match self {
            Val::Traced(id, carry, _) => Some((*id, *carry)),
            _ => None,
        }
    }

    pub(super) fn traced(self, id: usize, carry: Carry) -> Val {
        Val::Traced(id, carry, Arc::new(self.plain().clone()))
    }

    pub(super) fn num(&self) -> Option<Num> {
        match self.plain() {
            Val::Num(_, value) => Some(*value),
            Val::Bool(value) => Some(Num::Int(i128::from(*value))),
            _ => None,
        }
    }

    pub(super) fn truth(&self) -> Option<bool> {
        match self.plain() {
            Val::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub(super) fn ty(&self) -> Option<Ty> {
        Some(match self.plain() {
            Val::Unknown => return None,
            Val::Typed(ty) | Val::Num(ty, _) => ty.clone(),
            Val::Bool(_) => Ty::of("Bool"),
            Val::Str(_) => Ty::of("String"),
            Val::Symbol(_) => Ty::of("Symbol"),
            Val::Type(ty) => Ty {
                name: "Type".to_string(),
                params: vec![ty.clone()],
            },
            // An unresolved name may be bound to anything.
            Val::Other(_) => return None,
            Val::Package(_) | Val::Local(_) => Ty::of("Function"),
            Val::Tuple(_) => Ty::of("Tuple"),
            Val::Vector(items) => {
                let mut types = items.iter().map(Val::ty);
                let first = types.next();
                // Mixed elements promote; only a uniform literal is certain.
                let element = match first {
                    Some(Some(first)) if types.all(|t| t.as_ref() == Some(&first)) => Some(first),
                    _ => None,
                };
                Ty::array(element, 1)
            }
            Val::Range(..) => Ty {
                name: "UnitRange".to_string(),
                params: vec![Ty::of("Int64")],
            },
            Val::Traced(..) => return None,
        })
    }

    /// Elements a loop would visit, when all are known and there are few.
    pub(super) fn items(&self, limit: usize) -> Option<Vec<Val>> {
        match self.plain() {
            Val::Tuple(items) | Val::Vector(items) if items.len() <= limit => Some(items.clone()),
            Val::Range(first, last) => {
                let count = range_len(*first, *last)?;
                (count <= limit).then(|| {
                    (*first..=*last)
                        .map(|v| Val::Num(Ty::of("Int64"), Num::Int(v)))
                        .collect()
                })
            }
            _ => None,
        }
    }

    /// Whether two values are certainly equal (`Some(true)`), certainly
    /// different, or not comparable.
    pub(super) fn equal(&self, other: &Val) -> Option<bool> {
        match (self.plain(), other.plain()) {
            (Val::Num(_, a), Val::Num(_, b)) => Some(a.same(*b)),
            (Val::Bool(a), Val::Bool(b)) => Some(a == b),
            (Val::Range(a, b), Val::Range(c, d)) => Some(a == c && b == d),
            (Val::Str(a), Val::Str(b)) | (Val::Symbol(a), Val::Symbol(b)) => Some(a == b),
            (Val::Tuple(a), Val::Tuple(b)) | (Val::Vector(a), Val::Vector(b)) => {
                if a.len() != b.len() {
                    return Some(false);
                }
                let mut verdict = Some(true);
                for (a, b) in a.iter().zip(b) {
                    match a.equal(b) {
                        Some(true) => {}
                        Some(false) => return Some(false),
                        None => verdict = None,
                    }
                }
                verdict
            }
            _ => None,
        }
    }

    /// Julia source for this value, when one can be written.
    pub(super) fn source(&self) -> Option<String> {
        Some(match self.plain() {
            Val::Num(ty, value) => number_source(ty, *value)?,
            Val::Bool(value) => value.to_string(),
            Val::Str(value) => format!("\"{value}\""),
            Val::Symbol(value) => format!(":{value}"),
            Val::Range(first, last) => format!("{first}:{last}"),
            Val::Type(ty) if ty.params.is_empty() => ty.name.clone(),
            Val::Vector(items) => {
                let items: Option<Vec<String>> = items.iter().map(Val::source).collect();
                let items = items?;
                if items.is_empty() {
                    return None;
                }
                format!("[{}]", items.join(", "))
            }
            _ => return None,
        })
    }
}

fn number_source(ty: &Ty, value: Num) -> Option<String> {
    let float = |value: f64| -> Option<String> {
        if value.is_nan() {
            Some("NaN".to_string())
        } else if value.is_infinite() {
            Some(if value > 0.0 { "Inf" } else { "-Inf" }.to_string())
        } else {
            Some(format!("{value:?}"))
        }
    };
    Some(match (ty.name.as_str(), value) {
        ("Int64", Num::Int(value)) => value.to_string(),
        ("BigInt", Num::Int(value)) => format!("big({value})"),
        ("Float64", value) => float(value.float())?,
        ("Float32" | "Float16" | "BigFloat", value) => {
            format!("{}({})", ty.name, float(value.float())?)
        }
        (_, Num::Int(value)) if ty.params.is_empty() => format!("{}({value})", ty.name),
        _ => return None,
    })
}

pub(super) fn literal(kind: Lit, text: &str) -> Val {
    let clean = text.replace('_', "");
    match kind {
        Lit::Int => {
            let (negative, digits) = match clean.strip_prefix('-') {
                Some(rest) => (true, rest),
                None => (false, clean.as_str()),
            };
            // Hex, octal and binary literals are unsigned and sized by width.
            if digits.len() > 1
                && digits.starts_with('0')
                && !digits.bytes().all(|b| b.is_ascii_digit())
            {
                return Val::Unknown;
            }
            match digits.parse::<i64>() {
                Ok(value) => {
                    let value = i128::from(value);
                    Val::Num(
                        Ty::of("Int64"),
                        Num::Int(if negative { -value } else { value }),
                    )
                }
                Err(_) => Val::Unknown,
            }
        }
        Lit::Float => {
            // `1f0` is a Float32 literal.
            let (ty, digits) = if clean.contains('f') && !clean.contains("0x") {
                ("Float32", clean.replace('f', "e"))
            } else {
                ("Float64", clean)
            };
            match digits.parse::<f64>() {
                Ok(value) => Val::Num(Ty::of(ty), Num::Float(value)),
                Err(_) => Val::Typed(Ty::of(ty)),
            }
        }
        Lit::Str => Val::Str(text.to_string()),
        Lit::Char => Val::Typed(Ty::of("Char")),
        Lit::Bool => Val::Bool(text == "true"),
    }
}

/// Built-in constants.
pub(super) fn constant(name: &str) -> Option<Val> {
    let float = |ty: &str, value: f64| Val::Num(Ty::of(ty), Num::Float(value));
    Some(match name {
        "NaN" => float("Float64", f64::NAN),
        "Inf" => float("Float64", f64::INFINITY),
        "NaN32" => float("Float32", f64::NAN),
        "Inf32" => float("Float32", f64::INFINITY),
        "NaN16" => float("Float16", f64::NAN),
        "Inf16" => float("Float16", f64::INFINITY),
        "pi" | "π" | "ℯ" => Val::Typed(Ty::of("Irrational")),
        "im" => Val::Typed(Ty::of("Complex")),
        "missing" => Val::Typed(Ty::of("Missing")),
        "nothing" => Val::Typed(Ty::of("Nothing")),
        _ => return None,
    })
}

pub(super) fn is_type_name(name: &str) -> bool {
    matches!(
        name,
        "Int"
            | "Int8"
            | "Int16"
            | "Int32"
            | "Int64"
            | "Int128"
            | "UInt"
            | "UInt8"
            | "UInt16"
            | "UInt32"
            | "UInt64"
            | "UInt128"
            | "BigInt"
            | "BigFloat"
            | "Float16"
            | "Float32"
            | "Float64"
            | "Bool"
            | "String"
            | "Symbol"
            | "Any"
            | "Real"
            | "Integer"
            | "Number"
            | "AbstractFloat"
            | "Complex"
            | "Rational"
            | "Char"
            | "Nothing"
            | "Missing"
            | "Vector"
            | "Matrix"
            | "Array"
            | "Tuple"
            | "Dict"
            | "Set"
    )
}

fn float_rank(name: &str) -> Option<u8> {
    Some(match name {
        "Float16" => 1,
        "Float32" => 2,
        "Float64" => 3,
        "BigFloat" => 4,
        _ => return None,
    })
}

/// The type of an arithmetic result.
pub(super) fn promote(a: &Ty, b: &Ty) -> Option<Ty> {
    if a == b {
        return Some(a.clone());
    }
    match (float_rank(&a.name), float_rank(&b.name)) {
        (Some(x), Some(y)) => Some(if x >= y { a.clone() } else { b.clone() }),
        (Some(_), None) if integer(&b.name) => Some(a.clone()),
        (None, Some(_)) if integer(&a.name) => Some(b.clone()),
        (None, None) if integer(&a.name) && integer(&b.name) => {
            let wide = |n: &str| match n {
                "BigInt" => 3,
                "Int64" => 2,
                "Bool" => 0,
                _ => 1,
            };
            let (x, y) = (wide(&a.name), wide(&b.name));
            match (x, y) {
                (1, 1) => None,
                _ if x >= y => Some(a.clone()),
                _ => Some(b.clone()),
            }
        }
        _ => None,
    }
}

pub(super) fn integer(name: &str) -> bool {
    matches!(
        name,
        "Int8"
            | "Int16"
            | "Int32"
            | "Int64"
            | "Int128"
            | "UInt8"
            | "UInt16"
            | "UInt32"
            | "UInt64"
            | "UInt128"
            | "BigInt"
            | "Bool"
    )
}

/// `T(value)`, `float(value)` and friends.
pub(super) fn convert(ty: &Ty, value: &Val) -> Val {
    if !ty.params.is_empty() {
        return Val::Typed(ty.clone());
    }
    match (float_rank(&ty.name), integer(&ty.name), value.num()) {
        (Some(_), _, Some(num)) => {
            let wide = num.float();
            // Narrow types round; keep the value only when it is exact.
            let exact = match ty.name.as_str() {
                "Float16" => {
                    wide.is_nan()
                        || (wide * 2048.0).fract().abs() <= 0.0 && wide.abs() < 2.0
                        || wide.fract().abs() <= 0.0 && wide.abs() <= 2048.0
                }
                "Float32" => {
                    wide.is_nan() || Num::Float(f64::from(wide as f32)).same(Num::Float(wide))
                }
                _ => true,
            };
            if exact {
                Val::Num(ty.clone(), Num::Float(wide))
            } else {
                // A nearby value is still enough to tell which side it is on.
                Val::Num(ty.clone(), Num::Float(f64::from(wide as f32)))
            }
        }
        (Some(_), _, None) => match value.plain() {
            Val::Str(text) => match text.parse::<f64>() {
                Ok(value) => Val::Num(ty.clone(), Num::Float(value)),
                Err(_) => Val::Typed(ty.clone()),
            },
            _ => Val::Typed(ty.clone()),
        },
        (None, true, Some(Num::Int(value))) if fits(&ty.name, value) => {
            Val::Num(ty.clone(), Num::Int(value))
        }
        (None, true, Some(Num::Float(value)))
            if value.fract().abs() <= 0.0
                && value.abs() < 1e15
                && fits(&ty.name, value as i128) =>
        {
            Val::Num(ty.clone(), Num::Int(value as i128))
        }
        _ => Val::Typed(ty.clone()),
    }
}

/// Whether an integer type can hold a value without wrapping.
pub(super) fn fits(name: &str, value: i128) -> bool {
    match name {
        "Bool" => (0..=1).contains(&value),
        "Int8" => i8::try_from(value).is_ok(),
        "Int16" => i16::try_from(value).is_ok(),
        "Int32" => i32::try_from(value).is_ok(),
        "UInt8" => u8::try_from(value).is_ok(),
        "UInt16" => u16::try_from(value).is_ok(),
        "UInt32" => u32::try_from(value).is_ok(),
        "UInt64" | "UInt" => u64::try_from(value).is_ok(),
        "UInt128" => value >= 0,
        "Int128" | "BigInt" => true,
        _ => i64::try_from(value).is_ok(),
    }
}

/// Number of elements in `first:last`, when it can be counted.
fn range_len(first: i128, last: i128) -> Option<usize> {
    if last < first {
        return Some(0);
    }
    let count = last.checked_sub(first)?.checked_add(1)?;
    usize::try_from(count).ok()
}

/// `a op b` on numbers. `None` when the operator is not modelled.
pub(super) fn arithmetic(op: &str, a: &Val, b: &Val) -> Option<Val> {
    let op = op.strip_prefix('.').unwrap_or(op);
    if !matches!(op, "+" | "-" | "*" | "/" | "÷" | "%" | "^" | "//") {
        return None;
    }
    let (Some(ta), Some(tb)) = (a.ty(), b.ty()) else {
        return Some(Val::Unknown);
    };
    let Some(ty) = promote(&ta, &tb) else {
        return Some(Val::Unknown);
    };
    let ty = match op {
        "/" if integer(&ty.name) && ty.name != "BigInt" => Ty::of("Float64"),
        "/" if ty.name == "BigInt" => Ty::of("BigFloat"),
        "//" => return Some(Val::Typed(Ty::of("Rational"))),
        "+" | "-" if ty.name == "Bool" => Ty::of("Int64"),
        _ => ty,
    };
    let (Some(x), Some(y)) = (a.num(), b.num()) else {
        return Some(Val::Typed(ty));
    };
    let result = match (x, y, op) {
        (Num::Int(x), Num::Int(y), _) if op != "/" => {
            let value = match op {
                "+" => x.checked_add(y),
                "-" => x.checked_sub(y),
                "*" => x.checked_mul(y),
                "÷" => x.checked_div(y),
                "%" => x.checked_rem(y),
                _ => u32::try_from(y).ok().and_then(|y| x.checked_pow(y)),
            };
            // Fixed-width integers wrap; do not guess past their range.
            value.filter(|value| fits(&ty.name, *value)).map(Num::Int)
        }
        _ => {
            let (x, y) = (x.float(), y.float());
            let value = match op {
                "+" => x + y,
                "-" => x - y,
                "*" => x * y,
                "/" => x / y,
                "^" => x.powf(y),
                "%" => x % y,
                _ => (x / y).trunc(),
            };
            // Only Float64 rounds the way this arithmetic does.
            (ty.name == "Float64" || value.fract().abs() <= 0.0 && value.abs() < 1024.0)
                .then_some(Num::Float(value))
        }
    };
    Some(match result {
        Some(value) => Val::Num(ty, value),
        None => Val::Typed(ty),
    })
}

pub(super) fn is_comparison(op: &str) -> bool {
    matches!(op, "<" | "<=" | ">" | ">=" | "≤" | "≥")
}

pub(super) fn compare(op: &str, a: &Val, b: &Val) -> Option<bool> {
    if matches!(op, "==" | "===" | "!=" | "!==" | "≠" | "≢") {
        let mut same = a.equal(b)?;
        if op != "===" && op != "!==" {
            // `NaN == NaN` is false.
            same = same && !a.num().is_some_and(|n| n.float().is_nan());
        } else if let (Some(x), Some(y)) = (a.ty(), b.ty()) {
            same = same && x == y;
        }
        return Some(same == op.starts_with('='));
    }
    let (x, y) = (a.num()?, b.num()?);
    let order = x.order(y);
    Some(match op {
        "<" => order == Some(Ordering::Less),
        ">" => order == Some(Ordering::Greater),
        "<=" | "≤" => matches!(order, Some(Ordering::Less | Ordering::Equal)),
        ">=" | "≥" => matches!(order, Some(Ordering::Greater | Ordering::Equal)),
        _ => return None,
    })
}

/// Results of Base functions on known values.
pub(super) fn builtin(name: &str, args: &[Val]) -> Val {
    let one = args.first();
    let number = one.and_then(Val::num);
    let ty = one.and_then(Val::ty);
    let keep = |value: Num| match &ty {
        Some(ty) => Val::Num(ty.clone(), value),
        None => Val::Unknown,
    };
    match (name, args.len()) {
        ("float", 1) => match (&ty, one) {
            (Some(ty), Some(value)) if float_rank(&ty.name).is_some() => value.plain().clone(),
            (Some(ty), Some(value)) if ty.name == "BigInt" => convert(&Ty::of("BigFloat"), value),
            (Some(ty), Some(value)) if integer(&ty.name) => convert(&Ty::of("Float64"), value),
            _ => Val::Unknown,
        },
        ("big", 1) => match (&ty, one) {
            (Some(ty), Some(value)) if float_rank(&ty.name).is_some() => {
                convert(&Ty::of("BigFloat"), value)
            }
            (Some(ty), Some(value)) if integer(&ty.name) => convert(&Ty::of("BigInt"), value),
            _ => Val::Unknown,
        },
        ("oftype", 2) | ("convert", 2) => {
            let target = match (name, args) {
                ("convert", [Val::Type(ty), _]) => Some(ty.clone()),
                ("oftype", _) => ty,
                _ => None,
            };
            match (target, args.get(1)) {
                (Some(ty), Some(value)) => convert(&ty, value),
                _ => Val::Unknown,
            }
        }
        ("zero" | "one", 1) => {
            let value = Num::Int(i128::from(name == "one"));
            let target = match one.map(Val::plain) {
                Some(Val::Type(ty)) => Some(ty.clone()),
                _ => ty,
            };
            target.map_or(Val::Unknown, |ty| {
                convert(&ty, &Val::Num(Ty::of("Int64"), value))
            })
        }
        ("abs", 1) => match number {
            Some(Num::Int(value)) => keep(Num::Int(value.abs())),
            Some(Num::Float(value)) => keep(Num::Float(value.abs())),
            None => ty.map_or(Val::Unknown, Val::Typed),
        },
        ("isnan", 1) => number.map_or(Val::Unknown, |n| Val::Bool(n.float().is_nan())),
        ("isinf", 1) => number.map_or(Val::Unknown, |n| Val::Bool(n.float().is_infinite())),
        ("isfinite", 1) => number.map_or(Val::Unknown, |n| Val::Bool(n.float().is_finite())),
        ("iszero", 1) => number.map_or(Val::Unknown, |n| Val::Bool(n.same(Num::Int(0)))),
        ("isinteger", 1) => {
            number.map_or(Val::Unknown, |n| Val::Bool(n.float().fract().abs() <= 0.0))
        }
        ("iseven" | "isodd", 1) => match number {
            Some(Num::Int(value)) => Val::Bool((value % 2 == 0) == (name == "iseven")),
            _ => Val::Unknown,
        },
        ("min" | "max", 2) => match (args.first(), args.get(1)) {
            (Some(a), Some(b)) => match (a.num(), b.num(), a.ty() == b.ty()) {
                (Some(x), Some(y), true) if !x.float().is_nan() && !y.float().is_nan() => {
                    let first = (x.order(y) == Some(Ordering::Less)) == (name == "min");
                    if first {
                        a.plain().clone()
                    } else {
                        b.plain().clone()
                    }
                }
                _ => Val::Unknown,
            },
            _ => Val::Unknown,
        },
        ("div", 2) => binary("÷", args),
        ("rem", 2) => binary("%", args),
        ("isequal", 2) => match args {
            [a, b] => a.equal(b).map_or(Val::Unknown, Val::Bool),
            _ => Val::Unknown,
        },
        ("length", 1) => match one.map(Val::plain) {
            Some(Val::Vector(items) | Val::Tuple(items)) => int(items.len()),
            Some(Val::Range(a, b)) => range_len(*a, *b).map_or(Val::Unknown, int),
            Some(_) => Val::Typed(Ty::of("Int64")),
            None => Val::Unknown,
        },
        ("isempty", 1) => match one.map(Val::plain) {
            Some(Val::Vector(items) | Val::Tuple(items)) => Val::Bool(items.is_empty()),
            Some(Val::Range(a, b)) => Val::Bool(b < a),
            _ => Val::Unknown,
        },
        ("first", 1) => match one.map(Val::plain) {
            Some(Val::Vector(items) | Val::Tuple(items)) => {
                items.first().cloned().unwrap_or(Val::Unknown)
            }
            _ => Val::Unknown,
        },
        ("collect" | "copy" | "identity", 1) => {
            one.map_or(Val::Unknown, |value| value.plain().clone())
        }
        ("tuple", _) => Val::Tuple(args.to_vec()),
        ("typeof", 1) => ty.map_or(Val::Unknown, Val::Type),
        ("promote", 2) => match args {
            [a, b] => match (a.ty(), b.ty()) {
                (Some(x), Some(y)) => match promote(&x, &y) {
                    Some(ty) => Val::Tuple(vec![convert(&ty, a), convert(&ty, b)]),
                    None => Val::Unknown,
                },
                _ => Val::Unknown,
            },
            _ => Val::Unknown,
        },
        _ => Val::Unknown,
    }
}

fn binary(op: &str, args: &[Val]) -> Val {
    match args {
        [a, b] => arithmetic(op, a, b).unwrap_or(Val::Unknown),
        _ => Val::Unknown,
    }
}

pub(super) fn int(value: usize) -> Val {
    i128::try_from(value).map_or(Val::Unknown, |v| Val::Num(Ty::of("Int64"), Num::Int(v)))
}

/// A type written as an expression, when its name is plain.
pub(super) fn type_of(ex: &Ex) -> Option<Ty> {
    match &*ex.kind {
        Kind::Name(name) => Some(match name.as_str() {
            "Vector" | "Matrix" => return None,
            _ => Ty::of(name),
        }),
        Kind::Curly(base, params) => {
            let name = base.name()?;
            let params: Vec<Ty> = params
                .iter()
                .map(|p| type_of(p).unwrap_or_else(|| Ty::of("?")))
                .collect();
            Some(match name {
                "Vector" => Ty::array(params.into_iter().next(), 1),
                "Matrix" => Ty::array(params.into_iter().next(), 2),
                _ => Ty {
                    name: Ty::of(name).name,
                    params,
                },
            })
        }
        _ => None,
    }
}

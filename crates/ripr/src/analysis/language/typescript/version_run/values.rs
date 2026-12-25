//! The values the version reader computes with, and the plain conversions
//! JavaScript applies to them. A conversion that would need more than a
//! primitive gives `None`, and the reader stops there.

use super::pattern::Pattern;
use std::cmp::Ordering;
use std::rc::Rc;

/// A function of the owner's file or of the test file.
#[derive(Clone)]
pub(super) struct Func<'a> {
    pub(super) params: &'a oxc_ast::ast::FormalParameters<'a>,
    pub(super) body: &'a oxc_ast::ast::FunctionBody<'a>,
    /// `(x) => x + 1`: the body is the returned expression.
    pub(super) expression: bool,
    pub(super) is_async: bool,
    /// The frame the function was written in.
    pub(super) frame: usize,
}

#[derive(Clone)]
pub(super) enum Value<'a> {
    Undefined,
    Null,
    Bool(bool),
    Num(f64),
    /// ASCII only, so a byte is a UTF-16 unit.
    Str(Rc<str>),
    Arr(Rc<Vec<Value<'a>>>),
    Obj(Rc<Vec<(String, Value<'a>)>>),
    Regex(Rc<Pattern>),
    Func(Rc<Func<'a>>),
    /// `Symbol.for("name")`; every call with one name gives the same symbol.
    Symbol(Rc<str>),
    /// A built-in named by its global path: `Math`, `Math.max`, `String`.
    Builtin(&'static str),
    /// An object of a built-in class, known by its class alone.
    Host(&'static str),
    /// What a call threw: the class and what its constructor was given. It
    /// stands only for the outcome of a call, never for a value.
    Thrown(Rc<(String, Vec<Value<'a>>)>),
    /// A place of `new Array(n)` nothing was written to. It stands only
    /// inside an array; a read of it is `undefined`.
    Hole,
    /// What an `async` function returned; only `await` reads inside.
    Promise(Rc<Value<'a>>),
}

/// The built-ins read by name; anything else unbound is not read.
const BUILTINS: [&str; 61] = [
    "Math",
    "Math.min",
    "Math.max",
    "Math.abs",
    "Math.floor",
    "Math.ceil",
    "Math.trunc",
    "Math.round",
    "Math.sign",
    "Math.pow",
    "Math.sqrt",
    "Number",
    "Number.isInteger",
    "Number.isFinite",
    "Number.isNaN",
    "Number.parseInt",
    "Number.isSafeInteger",
    "Number.MAX_SAFE_INTEGER",
    "Number.MIN_SAFE_INTEGER",
    "Number.MAX_VALUE",
    "Number.EPSILON",
    "Number.POSITIVE_INFINITY",
    "Number.NEGATIVE_INFINITY",
    "Number.NaN",
    "String",
    "Boolean",
    "Array",
    "Array.isArray",
    "Array.from",
    "Array.of",
    "Object",
    "Object.keys",
    "Object.values",
    "Object.entries",
    "Object.freeze",
    "Object.is",
    "Object.create",
    "Object.assign",
    "Object.prototype",
    "Object.prototype.toString",
    "Object.prototype.toString.call",
    "Date",
    "Error",
    "Function",
    "Map",
    "Promise",
    "RegExp",
    "Set",
    "Symbol",
    "Symbol.for",
    "JSON",
    "JSON.stringify",
    "WeakMap",
    "WeakSet",
    "TypeError",
    "isNaN",
    "isFinite",
    "parseInt",
    "encodeURI",
    "encodeURIComponent",
    "decodeURIComponent",
];

pub(super) fn builtin(path: &str) -> Option<&'static str> {
    BUILTINS.into_iter().find(|name| *name == path)
}

/// What the name of a member under a symbol starts with.
pub(super) const SYMBOL_KEY: &str = "@@";

/// Whether JavaScript lists the members in the order they are held in: a
/// whole-number name would come first, and a symbol is left out.
pub(super) fn listed_in_order(members: &[(String, Value<'_>)]) -> bool {
    members.iter().all(|(name, _)| {
        let whole_number = !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_digit());
        !whole_number && !name.starts_with(SYMBOL_KEY)
    })
}

/// The longest string the reader builds.
const TEXT_LIMIT: usize = 10_000;

pub(super) fn text<'a>(value: impl AsRef<str>) -> Option<Value<'a>> {
    let value = value.as_ref();
    (value.is_ascii() && value.len() <= TEXT_LIMIT).then(|| Value::Str(Rc::from(value)))
}

impl<'a> Value<'a> {
    pub(super) fn array(items: Vec<Value<'a>>) -> Self {
        Value::Arr(Rc::new(items))
    }

    /// The value a read of an array's place gives.
    pub(super) fn filled(self) -> Self {
        match self {
            Value::Hole => Value::Undefined,
            value => value,
        }
    }

    pub(super) fn truthy(&self) -> bool {
        match self {
            Value::Undefined | Value::Null => false,
            Value::Bool(flag) => *flag,
            Value::Num(number) => *number != 0.0 && !number.is_nan(),
            Value::Str(text) => !text.is_empty(),
            _ => true,
        }
    }

    pub(super) fn nullish(&self) -> bool {
        matches!(self, Value::Undefined | Value::Null)
    }

    /// Whether the value has an identity a matcher or `===` can see.
    pub(super) fn has_identity(&self) -> bool {
        !matches!(
            self,
            Value::Undefined
                | Value::Null
                | Value::Bool(_)
                | Value::Num(_)
                | Value::Str(_)
                | Value::Symbol(_)
                | Value::Thrown(_)
        )
    }

    pub(super) fn kind(&self) -> &'static str {
        match self {
            Value::Undefined => "undefined",
            Value::Bool(_) => "boolean",
            Value::Num(_) => "number",
            Value::Str(_) => "string",
            Value::Symbol(_) => "symbol",
            Value::Func(_) => "function",
            Value::Builtin(name) if !matches!(*name, "Math" | "JSON" | "Object.prototype") => {
                "function"
            }
            _ => "object",
        }
    }

    /// The name under which an object holds a member written with this key.
    /// A symbol's starts with [`SYMBOL_KEY`], which no written name does.
    pub(super) fn to_key(&self) -> Option<String> {
        match self {
            Value::Symbol(name) => Some(format!("{SYMBOL_KEY}{name}")),
            Value::Str(name) if name.starts_with(SYMBOL_KEY) => None,
            Value::Str(_) | Value::Num(_) => self.to_text(),
            _ => None,
        }
    }

    /// `String(value)` of a primitive, or of an array or object that brings
    /// no text conversion of its own.
    pub(super) fn to_text(&self) -> Option<String> {
        Some(match self {
            Value::Undefined => "undefined".to_string(),
            Value::Null => "null".to_string(),
            Value::Bool(flag) => flag.to_string(),
            Value::Num(number) => number_text(*number)?,
            Value::Str(text) => text.to_string(),
            Value::Arr(items) => {
                let parts: Option<Vec<String>> = items
                    .iter()
                    .map(|item| match item {
                        Value::Undefined | Value::Null | Value::Hole => Some(String::new()),
                        item => item.to_text(),
                    })
                    .collect();
                parts?.join(",")
            }
            Value::Obj(members)
                if !members.iter().any(|(name, _)| {
                    matches!(name.as_str(), "toString" | "valueOf") || name.starts_with(SYMBOL_KEY)
                }) =>
            {
                "[object Object]".to_string()
            }
            _ => return None,
        })
    }

    /// `Number(value)` of a primitive.
    pub(super) fn to_number(&self) -> Option<f64> {
        Some(match self {
            Value::Undefined => f64::NAN,
            Value::Null => 0.0,
            Value::Bool(flag) => f64::from(u8::from(*flag)),
            Value::Num(number) => *number,
            Value::Str(text) => {
                let text = text.trim();
                let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
                if text.is_empty() {
                    0.0
                } else if digits
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || byte == b'.')
                    && digits.bytes().any(|byte| byte.is_ascii_digit())
                    && digits.matches('.').count() <= 1
                {
                    text.parse().ok()?
                } else if digits
                    .bytes()
                    .all(|byte| byte.is_ascii_alphabetic() || byte == b' ')
                    && digits != "Infinity"
                {
                    f64::NAN
                } else {
                    return None;
                }
            }
            _ => return None,
        })
    }

    /// The same value for an equality matcher: `Object.is` on primitives and
    /// member by member below that.
    pub(super) fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Value::Undefined, Value::Undefined)
            | (Value::Null, Value::Null)
            | (Value::Hole, Value::Hole) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Num(a), Value::Num(b)) => {
                (a.is_nan() && b.is_nan()) || a.to_bits() == b.to_bits()
            }
            (Value::Str(a), Value::Str(b)) | (Value::Symbol(a), Value::Symbol(b)) => a == b,
            (Value::Arr(a), Value::Arr(b)) => {
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| a.same(b))
            }
            (Value::Obj(a), Value::Obj(b)) => {
                a.len() == b.len()
                    && a.iter()
                        .zip(b.iter())
                        .all(|((name, a), (other, b))| name == other && a.same(b))
            }
            (Value::Thrown(a), Value::Thrown(b)) => {
                a.0 == b.0
                    && a.1.len() == b.1.len()
                    && a.1.iter().zip(&b.1).all(|(a, b)| a.same_content(b))
            }
            (Value::Promise(a), Value::Promise(b)) => a.same(b),
            (Value::Builtin(a), Value::Builtin(b)) => a == b,
            _ => false,
        }
    }

    /// The same value for a matcher that compares content: the order in
    /// which an object got its members does not count.
    pub(super) fn same_content(&self, other: &Self) -> bool {
        match (self, other) {
            (Value::Arr(a), Value::Arr(b)) => {
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| a.same_content(b))
            }
            (Value::Obj(a), Value::Obj(b)) => {
                a.len() == b.len()
                    && a.iter().all(|(name, a)| {
                        b.iter()
                            .any(|(other, b)| name == other && a.same_content(b))
                    })
            }
            (Value::Promise(a), Value::Promise(b)) => a.same_content(b),
            _ => self.same(other),
        }
    }

    /// `a === b`; `None` when the identities of the two are not known.
    pub(super) fn strictly_equals(&self, other: &Self) -> Option<bool> {
        Some(match (self, other) {
            (Value::Num(a), Value::Num(b)) => a.partial_cmp(b).is_some_and(Ordering::is_eq),
            // An array or an object is copied only where JavaScript makes
            // a new one.
            (Value::Arr(a), Value::Arr(b)) => Rc::ptr_eq(a, b),
            (Value::Obj(a), Value::Obj(b)) => Rc::ptr_eq(a, b),
            (Value::Arr(_), Value::Obj(_)) | (Value::Obj(_), Value::Arr(_)) => false,
            (Value::Builtin(a), Value::Builtin(b)) if a == b => true,
            (a, b) if a.has_identity() && b.has_identity() => return None,
            (a, b) => a.same(b),
        })
    }

    /// The value as the test author would write it, when it is short.
    pub(super) fn written(&self) -> Option<String> {
        Some(match self {
            Value::Str(text)
                if text.len() <= 40 && !text.contains(['\\', '\n', '\r', '\t', '`']) =>
            {
                format!("\"{}\"", text.replace('"', "\\\""))
            }
            Value::Arr(items) if items.len() <= 6 => {
                let items: Option<Vec<String>> = items.iter().map(Value::written).collect();
                format!("[{}]", items?.join(", "))
            }
            Value::Obj(members) if members.is_empty() => "{}".to_string(),
            Value::Obj(members)
                if members.len() <= 4
                    && !members.iter().any(|(name, _)| name.starts_with(SYMBOL_KEY)) =>
            {
                let members: Option<Vec<String>> = members
                    .iter()
                    .map(|(name, value)| Some(format!("{name}: {}", value.written()?)))
                    .collect();
                format!("{{ {} }}", members?.join(", "))
            }
            Value::Undefined | Value::Null | Value::Bool(_) | Value::Num(_) => self.to_text()?,
            Value::Thrown(thrown) if !thrown.0.is_empty() => format!("a thrown {}", thrown.0),
            _ => return None,
        })
    }
}

/// `String(number)` where Rust and JavaScript print the same digits.
fn number_text(number: f64) -> Option<String> {
    let size = number.abs();
    if number.is_nan() {
        Some("NaN".to_string())
    } else if size == 0.0 {
        Some("0".to_string())
    } else if (1e-6..1e21).contains(&size) {
        Some(number.to_string())
    } else {
        None
    }
}

/// A place or a length: the whole number, 0 for a negative one.
pub(super) fn whole(number: f64) -> usize {
    usize::try_from(number as i64).unwrap_or(0)
}

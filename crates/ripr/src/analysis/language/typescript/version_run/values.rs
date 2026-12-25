//! The values the version reader computes with, and the plain conversions
//! JavaScript applies to them. A conversion that would need more than a
//! primitive gives `None`, and the reader stops there.

use super::budget;
use super::classes::{ClassOf, Instance};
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
    /// `this` and `arguments` are those around it.
    pub(super) arrow: bool,
    /// The object a method was called on.
    pub(super) this: Option<Rc<Instance<'a>>>,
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
    /// A generator: the reader never runs it, but an
    /// object may hold one beside the function a test calls.
    Closed,
    Class(Rc<ClassOf<'a>>),
    /// An object made with `new` from a class of the file.
    Instance(Rc<Instance<'a>>),
    /// A built-in named by its global path: `Math`, `Math.max`, `String`.
    Builtin(&'static str),
    /// What an `async` function returned; only `await` reads inside.
    Promise(Rc<Value<'a>>),
}

/// The built-ins read by name; anything else unbound is not read.
const BUILTINS: [&str; 27] = [
    "Math",
    "Math.min",
    "Math.max",
    "Math.abs",
    "Math.floor",
    "Math.ceil",
    "Math.trunc",
    "Math.round",
    "Math.sign",
    "Number",
    "Number.isInteger",
    "Number.isFinite",
    "Number.isNaN",
    "Number.parseInt",
    "Number.MAX_SAFE_INTEGER",
    "String",
    "Boolean",
    "Array",
    "Array.isArray",
    "Object",
    "Object.keys",
    "Object.values",
    "Object.entries",
    "Object.freeze",
    "isNaN",
    "isFinite",
    "parseInt",
];

pub(super) fn builtin(path: &str) -> Option<&'static str> {
    BUILTINS.into_iter().find(|name| *name == path)
}

/// The longest string the reader builds.
pub(super) const TEXT_LIMIT: usize = 10_000;

pub(super) fn text<'a>(value: impl AsRef<str>) -> Option<Value<'a>> {
    let value = value.as_ref();
    budget::spend_letters(value.len())?;
    (value.is_ascii() && value.len() <= TEXT_LIMIT).then(|| Value::Str(Rc::from(value)))
}

impl<'a> Value<'a> {
    /// Whether a function is reachable in the value. `true` past the budget.
    pub(super) fn holds_a_function(&self) -> bool {
        if budget::spend(1).is_none() {
            return true;
        }
        match self {
            Value::Func(_) | Value::Class(_) | Value::Instance(_) => true,
            Value::Arr(items) => items.iter().any(Self::holds_a_function),
            Value::Obj(members) => members.iter().any(|(_, value)| value.holds_a_function()),
            Value::Promise(value) => value.holds_a_function(),
            _ => false,
        }
    }

    /// `None` for a value nested too deeply, or past the budget.
    pub(super) fn array(items: Vec<Value<'a>>) -> Option<Self> {
        for item in &items {
            item.fits(1)?;
        }
        Some(Value::Arr(Rc::new(items)))
    }

    /// As [`Value::array`], for the members of an object.
    pub(super) fn object(members: Vec<(String, Value<'a>)>) -> Option<Self> {
        for (_, member) in &members {
            member.fits(1)?;
        }
        Some(Value::Obj(Rc::new(members)))
    }

    /// Whether the value may be held `depth` levels deep.
    pub(super) fn fits(&self, depth: usize) -> Option<()> {
        budget::spend(1)?;
        if depth >= budget::DEPTH {
            return None;
        }
        match self {
            Value::Arr(items) => items.iter().try_for_each(|item| item.fits(depth + 1)),
            Value::Obj(members) => members
                .iter()
                .try_for_each(|(_, member)| member.fits(depth + 1)),
            Value::Promise(value) => value.fits(depth + 1),
            Value::Instance(object) => object.fits(depth),
            _ => Some(()),
        }
    }

    pub(super) fn holds_an_instance(&self) -> bool {
        // Past the budget the caller stops either way.
        budget::spend(1).is_none()
            || match self {
                Value::Instance(_) => true,
                Value::Arr(items) => items.iter().any(Value::holds_an_instance),
                Value::Obj(members) => members.iter().any(|(_, value)| value.holds_an_instance()),
                Value::Promise(value) => value.holds_an_instance(),
                _ => false,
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
            Value::Undefined | Value::Null | Value::Bool(_) | Value::Num(_) | Value::Str(_)
        )
    }

    pub(super) fn kind(&self) -> &'static str {
        match self {
            Value::Undefined => "undefined",
            Value::Bool(_) => "boolean",
            Value::Num(_) => "number",
            Value::Str(_) => "string",
            Value::Func(_) | Value::Closed | Value::Class(_) => "function",
            Value::Builtin(name) if *name != "Math" => "function",
            _ => "object",
        }
    }

    /// `String(value)` of a primitive.
    pub(super) fn to_text(&self) -> Option<String> {
        Some(match self {
            Value::Undefined => "undefined".to_string(),
            Value::Null => "null".to_string(),
            Value::Bool(flag) => flag.to_string(),
            Value::Num(number) => number_text(*number)?,
            Value::Str(text) => {
                budget::spend_letters(text.len())?;
                text.to_string()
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
                budget::spend_letters(text.len())?;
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
    /// member by member below that. Past the budget the answer is no answer.
    pub(super) fn same(&self, other: &Self) -> bool {
        if budget::spend(1).is_none() {
            return false;
        }
        match (self, other) {
            (Value::Undefined, Value::Undefined) | (Value::Null, Value::Null) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Num(a), Value::Num(b)) => {
                (a.is_nan() && b.is_nan()) || a.to_bits() == b.to_bits()
            }
            (Value::Str(a), Value::Str(b)) => {
                a.len() == b.len() && budget::spend_letters(a.len()).is_some() && a == b
            }
            (Value::Arr(a), Value::Arr(b)) => {
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| a.same(b))
            }
            (Value::Obj(a), Value::Obj(b)) => {
                a.len() == b.len()
                    && a.iter()
                        .zip(b.iter())
                        .all(|((name, a), (other, b))| name == other && a.same(b))
            }
            (Value::Promise(a), Value::Promise(b)) => a.same(b),
            (Value::Builtin(a), Value::Builtin(b)) => a == b,
            _ => false,
        }
    }

    /// Whether every equality matcher tells the two values apart. `toEqual` sees
    /// neither the order of the members nor one that holds `undefined`, and Chai's
    /// `equal` takes `0` and `-0` for the same.
    pub(super) fn always_differs(&self, other: &Self) -> bool {
        match (self, other) {
            (Value::Arr(a), Value::Arr(b)) => {
                a.len() != b.len() || a.iter().zip(b.iter()).any(|(a, b)| a.always_differs(b))
            }
            (Value::Obj(a), Value::Obj(b)) => {
                let absent = Value::Undefined;
                let differs = |from: &[(String, Value<'a>)], to: &[(String, Value<'a>)]| {
                    from.iter().any(|(name, member)| {
                        budget::spend_names(to.len()).is_some()
                            && member.always_differs(
                                to.iter()
                                    .find(|(known, _)| known == name)
                                    .map_or(&absent, |(_, member)| member),
                            )
                    })
                };
                differs(a, b) || differs(b, a)
            }
            (Value::Num(a), Value::Num(b)) if a.partial_cmp(b).is_some_and(Ordering::is_eq) => {
                false
            }
            _ => !self.same(other),
        }
    }

    /// Whether the value is, or holds, an array or object with another inside.
    pub(super) fn holds_a_reference(&self) -> bool {
        match self {
            Value::Arr(items) => items.iter().any(Value::has_identity),
            Value::Obj(members) => members.iter().any(|(_, member)| member.has_identity()),
            _ => false,
        }
    }

    /// Whether [`Value::same`] cannot compare it: it is, or holds, a function
    /// or a pattern. A promise is compared by what it holds.
    pub(super) fn is_opaque(&self) -> bool {
        match self {
            Value::Func(_)
            | Value::Closed
            | Value::Regex(_)
            | Value::Class(_)
            | Value::Instance(_) => true,
            Value::Promise(value) => value.is_opaque(),
            Value::Arr(items) => items.iter().any(Value::is_opaque),
            Value::Obj(members) => members.iter().any(|(_, member)| member.is_opaque()),
            _ => false,
        }
    }

    /// Whether the value is, or holds, a function, a pattern or a promise.
    /// [`Value::same`] calls two of them different, which proves no difference.
    pub(super) fn holds_function(&self) -> bool {
        match self {
            Value::Func(_)
            | Value::Closed
            | Value::Builtin(_)
            | Value::Regex(_)
            | Value::Class(_)
            | Value::Instance(_)
            | Value::Promise(_) => true,
            Value::Arr(items) => items.iter().any(Value::holds_function),
            Value::Obj(members) => members.iter().any(|(_, member)| member.holds_function()),
            _ => false,
        }
    }

    /// `a === b`; `None` when it would compare two identities.
    pub(super) fn strictly_equals(&self, other: &Self) -> Option<bool> {
        Some(match (self, other) {
            (Value::Num(a), Value::Num(b)) => a.partial_cmp(b).is_some_and(Ordering::is_eq),
            (a, b) if a.has_identity() && b.has_identity() => return None,
            (a, b) => a.same(b),
        })
    }

    /// The value as the test author would write it, when it is short.
    pub(super) fn written(&self) -> Option<String> {
        budget::spend(1)?;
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
            Value::Obj(members) if members.len() <= 4 => {
                let members: Option<Vec<String>> = members
                    .iter()
                    .map(|(name, value)| Some(format!("{name}: {}", value.written()?)))
                    .collect();
                format!("{{ {} }}", members?.join(", "))
            }
            Value::Undefined | Value::Null | Value::Bool(_) | Value::Num(_) => self.to_text()?,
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

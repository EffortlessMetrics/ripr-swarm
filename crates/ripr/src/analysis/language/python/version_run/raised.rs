//! How a run that raises ends.
//!
//! `raise ValueError("negative")` is an outcome a test can notice as well as a
//! returned value: its class by `pytest.raises(ValueError)`, its text by
//! `match=`. Two runs that name one class and give it equal arguments raise the
//! same exception, whatever the class makes of them.

use super::{Expr, Locals, Names, Run, Value, builtins, entry};
use rustpython_parser::ast;

/// How a call ends.
#[derive(Clone, Debug)]
pub(super) enum Answer {
    Returned(Value),
    Raised(Raised),
}

/// An exception by the name of its class and what it is given.
#[derive(Clone, Debug)]
pub(super) struct Raised {
    class: String,
    pub(super) positional: Vec<Value>,
    pub(super) keywords: Vec<(String, Value)>,
    /// What `raise ... from error` names.
    cause: Option<Box<Raised>>,
}

impl Raised {
    /// An exception of a built-in class with one argument.
    fn built_in(class: &str, given: Value) -> Self {
        Self {
            class: class.to_string(),
            positional: vec![given],
            keywords: Vec::new(),
            cause: None,
        }
    }

    /// What a failed `assert` raises.
    pub(super) fn by_assert(message: Option<Value>) -> Self {
        Self {
            class: "AssertionError".to_string(),
            positional: message.into_iter().collect(),
            keywords: Vec::new(),
            cause: None,
        }
    }

    pub(super) fn class(&self) -> &str {
        &self.class
    }

    fn alike(&self, other: &Self, alike: &impl Fn(&Value, &Value) -> bool) -> bool {
        self.class == other.class
            && self.positional.len() == other.positional.len()
            && self.keywords.len() == other.keywords.len()
            && self
                .positional
                .iter()
                .zip(&other.positional)
                .all(|(left, right)| alike(left, right))
            && self
                .keywords
                .iter()
                .zip(&other.keywords)
                .all(|(left, right)| left.0 == right.0 && alike(&left.1, &right.1))
            && match (&self.cause, &other.cause) {
                (None, None) => true,
                (Some(left), Some(right)) => left.alike(right, alike),
                _ => false,
            }
    }
}

impl Answer {
    /// Whether both are of one kind and `alike` holds for every value of theirs.
    pub(super) fn alike(&self, other: &Self, alike: impl Fn(&Value, &Value) -> bool) -> bool {
        match (self, other) {
            (Self::Returned(left), Self::Returned(right)) => alike(left, right),
            (Self::Raised(left), Self::Raised(right)) => left.alike(right, &alike),
            _ => false,
        }
    }

    pub(super) fn holds_container(&self) -> bool {
        match self {
            Self::Returned(value) => value.holds_container(),
            Self::Raised(raised) => raised
                .positional
                .iter()
                .chain(raised.keywords.iter().map(|(_, value)| value))
                .any(Value::holds_container),
        }
    }

    /// The returned value or the exception, as Python shows it.
    pub(super) fn repr(&self) -> Option<String> {
        match self {
            Self::Returned(value) => value.repr(),
            Self::Raised(raised) => {
                let given = raised
                    .positional
                    .iter()
                    .map(Value::repr)
                    .chain(
                        raised
                            .keywords
                            .iter()
                            .map(|(name, value)| Some(format!("{name}={}", value.repr()?))),
                    )
                    .collect::<Option<Vec<_>>>()?;
                Some(format!("{}({})", raised.class, given.join(", ")))
            }
        }
    }

    /// [`Self::repr`], or the class alone where the arguments take too long.
    pub(super) fn shown(&self, most: usize) -> Option<String> {
        self.repr()
            .filter(|text| text.len() <= most)
            .or_else(|| match self {
                Self::Returned(_) => None,
                Self::Raised(raised) => Some(raised.class.clone()),
            })
    }

    /// `returns` or `raises`.
    pub(super) fn verb(&self) -> &'static str {
        match self {
            Self::Returned(_) => "returns",
            Self::Raised(_) => "raises",
        }
    }
}

impl Run<'_, '_> {
    /// The exception of a `raise` that names a built-in class, or one the
    /// module defines or imports once.
    pub(super) fn exception(
        &mut self,
        raise: &ast::StmtRaise,
        names: &Names,
        locals: &Locals,
    ) -> Option<Raised> {
        // A bare `raise` gives on what the handler took.
        let Some(exc) = raise.exc.as_deref() else {
            return self.caught.last().map(|(_, raised)| raised.clone());
        };
        // `from error` gives the test another thing to read. `from None` only
        // hides what the handler took, which two runs of one `raise` share.
        let cause = match raise.cause.as_deref() {
            None => None,
            Some(Expr::Constant(none)) if none.value.is_none() => None,
            Some(Expr::Name(name)) => {
                let name = name.id.as_str();
                let (_, raised) = self
                    .caught
                    .iter()
                    .rev()
                    .find(|(bound, _)| bound.as_deref() == Some(name))
                    .filter(|_| !names.contains_key(name))?;
                Some(Box::new(raised.clone()))
            }
            Some(_) => return None,
        };
        let (class, positional, keywords) = match exc {
            Expr::Call(call) => {
                for argument in call
                    .args
                    .iter()
                    .chain(call.keywords.iter().map(|keyword| &keyword.value))
                {
                    if locals.unbound(argument, names) {
                        return None;
                    }
                }
                let positional = self.values(&call.args, names)?;
                (call.func.as_ref(), positional, self.keywords(call, names)?)
            }
            class => (class, Vec::new(), Vec::new()),
        };
        let Expr::Name(class) = class else {
            return None;
        };
        let class = class.id.as_str();
        let module = self.module;
        if names.contains_key(class)
            || locals.bound.iter().any(|bound| bound == class)
            || module.functions.contains_key(class)
            || module.constants.contains_key(class)
            || module.math.contains_key(class)
            || !(module.names.bound_once(class)
                || module.names.unbound(class) && BUILT_IN.contains(&class))
        {
            return None;
        }
        self.read.insert(class.to_string());
        Some(Raised {
            class: class.to_string(),
            positional,
            keywords,
            cause,
        })
    }
}

const BUILT_IN: &[&str] = &[
    "ArithmeticError",
    "AssertionError",
    "AttributeError",
    "BufferError",
    "Exception",
    "FileExistsError",
    "FileNotFoundError",
    "IndexError",
    "KeyError",
    "LookupError",
    "NotImplementedError",
    "OSError",
    "OverflowError",
    "PermissionError",
    "RuntimeError",
    "TimeoutError",
    "TypeError",
    "ValueError",
    "ZeroDivisionError",
];

/// Whether the name is one of the classes a run raises by itself.
pub(super) fn is_built_in(class: &str) -> bool {
    BUILT_IN.contains(&class)
}

/// The exception a built-in function raises for these arguments, where it
/// surely does: `int("min")`.
pub(super) fn by_function(name: &str, arguments: &[Value]) -> Option<Raised> {
    let [value] = arguments else {
        return None;
    };
    if !matches!(name, "int" | "float") {
        return None;
    }
    let Value::Str(text) = value else {
        let kind = match value {
            Value::None => "NoneType",
            Value::List(_) => "list",
            Value::Tuple(_) => "tuple",
            Value::Dict(_) => "dict",
            Value::Set(_) => "set",
            _ => return None,
        };
        let expected = if name == "int" {
            "int() argument must be a string, a bytes-like object or a real number"
        } else {
            "float() argument must be a string or a real number"
        };
        let message = format!("{expected}, not '{kind}'");
        return Some(Raised::built_in("TypeError", Value::Str(message)));
    };
    let bare = text.trim_matches(builtins::SPACE);
    let bare = bare.strip_prefix(['-', '+']).unwrap_or(bare);
    // `1_000` is a number, and so are `1e5`, `inf` and `nan` for `float`.
    let number = |letter: u8| match name {
        "int" => letter.is_ascii_digit() || letter == b'_',
        _ => !letter.is_ascii_alphabetic() || b"aefintyAEFINTY".contains(&letter),
    };
    if !text.is_ascii() || !bare.is_empty() && bare.bytes().all(number) {
        return None;
    }
    let text = value.repr()?;
    let message = if name == "int" {
        format!("invalid literal for int() with base 10: {text}")
    } else {
        format!("could not convert string to float: {text}")
    };
    Some(Raised::built_in("ValueError", Value::Str(message)))
}

/// The exception of `of[index]` for a key or a place that is not there.
pub(super) fn by_lookup(of: &Value, index: &Value) -> Option<Raised> {
    let (kind, length) = match (of, index) {
        (Value::Dict(entries), key) => {
            return entry(entries, key)?
                .is_none()
                .then(|| Raised::built_in("KeyError", key.clone()));
        }
        (Value::Str(text), Value::Int(_)) => ("string", text.len()),
        (Value::List(items), Value::Int(_)) => ("list", items.len()),
        (Value::Tuple(items), Value::Int(_)) => ("tuple", items.len()),
        _ => return None,
    };
    let (Value::Int(at), Ok(length)) = (index, i128::try_from(length)) else {
        return None;
    };
    let message = Value::Str(format!("{kind} index out of range"));
    (*at >= length || *at < -length).then(|| Raised::built_in("IndexError", message))
}

/// The exception of a division of numbers by zero.
pub(super) fn by_division(op: &ast::Operator, left: &Value, right: &Value) -> Option<Raised> {
    let (Value::Int(_), Value::Int(0)) = (left, right) else {
        return None;
    };
    let message = match op {
        ast::Operator::Div => "division by zero",
        ast::Operator::FloorDiv => "integer division or modulo by zero",
        ast::Operator::Mod => "integer modulo by zero",
        _ => return None,
    };
    let message = Value::Str(message.to_string());
    Some(Raised::built_in("ZeroDivisionError", message))
}

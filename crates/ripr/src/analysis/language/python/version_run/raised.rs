//! How a run that raises ends.
//!
//! `raise ValueError("negative")` is an outcome a test can notice as well as a
//! returned value: its class by `pytest.raises(ValueError)`, its text by
//! `match=`. Two runs that name one class and give it equal arguments raise the
//! same exception, whatever the class makes of them.

use super::{Expr, Locals, Names, Run, Value};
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
}

impl Answer {
    /// Whether both are of one kind and `alike` holds for every value of theirs.
    pub(super) fn alike(&self, other: &Self, alike: impl Fn(&Value, &Value) -> bool) -> bool {
        match (self, other) {
            (Self::Returned(left), Self::Returned(right)) => alike(left, right),
            (Self::Raised(left), Self::Raised(right)) => {
                left.class == right.class
                    && left.positional.len() == right.positional.len()
                    && left.keywords.len() == right.keywords.len()
                    && left
                        .positional
                        .iter()
                        .zip(&right.positional)
                        .all(|(left, right)| alike(left, right))
                    && left
                        .keywords
                        .iter()
                        .zip(&right.keywords)
                        .all(|(left, right)| left.0 == right.0 && alike(&left.1, &right.1))
            }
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
        // `from error` gives the test another thing to read; `from None` hides
        // the context, which a run without `except` does not have.
        if raise
            .cause
            .as_deref()
            .is_some_and(|cause| !matches!(cause, Expr::Constant(none) if none.value.is_none()))
        {
            return None;
        }
        let (class, positional, keywords) = match raise.exc.as_deref()? {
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
        })
    }
}

/// The `KeyError` of `of[index]` where the dict surely lacks the key.
pub(super) fn by_item(of: &Value, index: &Value) -> Option<Raised> {
    let Value::Dict(entries) = of else {
        return None;
    };
    super::entry(entries, index)?.is_none().then(|| Raised {
        class: "KeyError".to_string(),
        positional: vec![index.clone()],
        keywords: Vec::new(),
    })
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

/// The exception a built-in function raises for these arguments, where it
/// surely does: `int("min")`.
pub(super) fn by_function(name: &str, arguments: &[Value]) -> Option<Raised> {
    let [Value::Str(text)] = arguments else {
        return None;
    };
    // `int("1_000")` reads a number, and so do other digits than these.
    if name != "int" || !text.is_ascii() || text.bytes().any(|letter| letter.is_ascii_digit()) {
        return None;
    }
    let text = arguments.first()?.repr()?;
    Some(Raised {
        class: "ValueError".to_string(),
        positional: vec![Value::Str(format!(
            "invalid literal for int() with base 10: {text}"
        ))],
        keywords: Vec::new(),
    })
}

//! A raised error kept in a local before it is compared (#20586).
//!
//! `message = str(exc.value)` then `assert message == "text"` pins the changed
//! raise only when `"text"` is what that raise gives, before or after the
//! edit, in the part of the error the local reads. `err.args[0] == 404` says
//! nothing about a changed second argument, and a text that belongs to another
//! raise of the function says nothing about this one.

use super::{HOLE, changed_message};
use crate::analysis::language::python::module_constants::visit_statements;
use crate::analysis::language::python::related_tests::builtin_is_shadowed;
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::language::python::{PythonAssertion, PythonOwner, PythonTest};
use rustpython_parser::ast::{self, Constant, Expr, Mod, Ranged, Stmt};
use std::path::Path;

/// The part of the raised error a local comparison reads.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in crate::analysis::language::python) enum ErrorRead {
    /// `str(error)`.
    Text,
    /// `error.args`.
    Args,
    /// `error.args[0]`.
    Arg(usize),
}

impl ErrorRead {
    /// From the read itself: `str(N.value)`, `N.value.args`, `N.value.args[0]`.
    fn of(read: &str) -> Option<Self> {
        if read.starts_with("str(") {
            return Some(Self::Text);
        }
        if read.ends_with(".args") {
            return Some(Self::Args);
        }
        let (_, index) = read.strip_suffix(']')?.rsplit_once('[')?;
        index.trim().parse().ok().map(Self::Arg)
    }
}

/// One comparison of such a read with a literal.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in crate::analysis::language::python) struct LocalPin {
    /// `assert str(N.value) == "text"`, with the local replaced by its read.
    pub(in crate::analysis::language::python) comparison: String,
    read: ErrorRead,
    /// The literal, as [`Given`] spells it.
    value: String,
    /// The literal's characters when it is a string.
    text: Option<String>,
}

impl LocalPin {
    pub(in crate::analysis::language::python) fn new(
        comparison: String,
        read: &str,
        literal: &Expr,
    ) -> Option<Self> {
        let text = match literal {
            Expr::Constant(ast::ExprConstant {
                value: Constant::Str(text),
                ..
            }) => Some(text.clone()),
            _ => None,
        };
        Some(Self {
            comparison,
            read: ErrorRead::of(read)?,
            value: spelled(literal)?,
            text,
        })
    }
}

/// A literal in one fixed spelling. A list equals no tuple.
fn spelled(literal: &Expr) -> Option<String> {
    match literal {
        Expr::Constant(constant) => Some(format!("{:?}", constant.value)),
        Expr::Tuple(tuple) => {
            let parts: Option<Vec<String>> = tuple.elts.iter().map(spelled).collect();
            Some(format!("({})", parts?.join(", ")))
        }
        _ => None,
    }
}

/// One positional argument of a `raise`.
enum Given {
    Literal {
        value: String,
        text: Option<String>,
    },
    /// The literal runs of an f-string, with one [`HOLE`] for each value.
    Template(String),
}

/// What a `raise` gives.
struct Raised {
    class: String,
    /// `None` for an argument that is no literal.
    args: Vec<Option<Given>>,
}

/// The changed raise before and after the edit.
pub(super) struct RaiseChange {
    /// `None` when the edit adds the raise.
    old: Option<Raised>,
    new: Raised,
}

impl RaiseChange {
    pub(super) fn read(
        line_text: &str,
        old_line_text: Option<&str>,
        owner: &PythonOwner,
        owner_source: Option<&str>,
        line: usize,
    ) -> Option<Self> {
        let source = owner_source?;
        if let Some(new) = raised_at(source, line) {
            let old = match old_line_text {
                None => None,
                Some(old_line) => {
                    let before: Vec<&str> = source
                        .lines()
                        .enumerate()
                        .map(|(at, text)| if at + 1 == line { old_line } else { text })
                        .collect();
                    Some(raised_at(&before.join("\n"), line)?)
                }
            };
            return Some(Self { old, new });
        }
        // `message = "text"` then `raise Error(message)`.
        let (class, old, new) =
            changed_message(line_text, old_line_text?, owner, Some(source), line)?;
        let given = |text: String| Raised {
            class: class.clone(),
            args: vec![Some(if text.contains(HOLE) {
                Given::Template(text)
            } else {
                Given::Literal {
                    value: format!("{:?}", Constant::Str(text.clone())),
                    text: Some(text),
                }
            })],
        };
        Some(Self {
            old: Some(given(old)),
            new: given(new),
        })
    }

    /// Whether the comparison holds for the error before and after the edit.
    /// `None` where either is not known, or the edit adds the `raise`.
    pub(super) fn holds(&self, test: &PythonTest, pin: &LocalPin) -> Option<(bool, bool)> {
        if str_is_replaced(test) {
            return None;
        }
        Some((self.old.as_ref()?.gives(pin)?, self.new.gives(pin)?))
    }

    /// The comparison that tells the old error from the new one, if any.
    pub(super) fn pinned_by<'t>(
        &self,
        test: &PythonTest,
        assertion: &'t PythonAssertion,
    ) -> Option<&'t LocalPin> {
        if str_is_replaced(test) {
            return None;
        }
        assertion.exception_local_pins.iter().find(|pin| {
            let Some(new) = self.new.gives(pin) else {
                return false;
            };
            match &self.old {
                None => new,
                Some(old) => old.gives(pin).is_some_and(|old| old != new),
            }
        })
    }
}

/// Whether the test's file may give the name `str` another meaning.
fn str_is_replaced(test: &PythonTest) -> bool {
    builtin_is_shadowed(test, "str")
        || test
            .constant_rebinding
            .helper_names
            .iter()
            .any(|name| name == "str")
}

impl Raised {
    /// Whether the read shows the pinned literal; `None` when that is not
    /// known.
    fn gives(&self, pin: &LocalPin) -> Option<bool> {
        match (&pin.read, self.args.as_slice()) {
            (ErrorRead::Text, [Some(given)]) => given.shown_as(pin, self.class == "KeyError"),
            (ErrorRead::Text, _) => None,
            (ErrorRead::Arg(at), args) => match args.get(*at) {
                Some(given) => given.as_ref()?.shown_as(pin, false),
                None => Some(false),
            },
            (ErrorRead::Args, args) => {
                let values: Option<Vec<&str>> = args
                    .iter()
                    .map(|given| match given {
                        Some(Given::Literal { value, .. }) => Some(value.as_str()),
                        _ => None,
                    })
                    .collect();
                Some(format!("({})", values?.join(", ")) == pin.value)
            }
        }
    }
}

impl Given {
    /// `quoted`: `str(KeyError("a"))` shows `'a'`.
    fn shown_as(&self, pin: &LocalPin, quoted: bool) -> Option<bool> {
        match self {
            Self::Literal {
                text: Some(text), ..
            } if quoted => {
                if text.contains(['\'', '\\']) {
                    return None;
                }
                Some(pin.text.as_deref() == Some(format!("'{text}'").as_str()))
            }
            Self::Literal {
                text: Some(text), ..
            } => Some(pin.text.as_ref() == Some(text)),
            Self::Literal { value, .. } if pin.read != ErrorRead::Text => Some(*value == pin.value),
            Self::Literal { .. } => None,
            Self::Template(_) if quoted => None,
            Self::Template(template) => Some(
                pin.text
                    .as_deref()
                    .is_some_and(|text| fits_template(text, template)),
            ),
        }
    }
}

/// Whether `text` can be `template` with some text in place of each hole.
fn fits_template(text: &str, template: &str) -> bool {
    let mut runs = template.split(HOLE);
    let first = runs.next().unwrap_or_default();
    let Some(mut rest) = text.strip_prefix(first) else {
        return false;
    };
    let mut runs: Vec<&str> = runs.collect();
    let Some(last) = runs.pop() else {
        return rest.is_empty();
    };
    for run in runs {
        let Some(at) = rest.find(run) else {
            return false;
        };
        rest = &rest[at + run.len()..];
    }
    rest.ends_with(last)
}

/// The narrowest `raise` that spans `line` of `source`.
fn raised_at(source: &str, line: usize) -> Option<Raised> {
    let Mod::Module(module) = parse_module_result(Path::new("<module>"), source).ok()? else {
        return None;
    };
    let line_of = |offset: usize| 1 + source[..offset.min(source.len())].matches('\n').count();
    let mut raised = None;
    visit_statements(&module.body, &mut |stmt| {
        if let Stmt::Raise(raise) = stmt
            && line_of(raise.range().start().into()) <= line
            && line <= line_of(raise.range().end().into())
        {
            raised = raise.exc.as_deref().and_then(raised_by);
        }
    });
    raised
}

fn raised_by(raised: &Expr) -> Option<Raised> {
    let (class, args) = match raised {
        Expr::Call(call) if call.keywords.is_empty() => {
            (call.func.as_ref(), call.args.iter().map(given).collect())
        }
        Expr::Call(_) => return None,
        class => (class, Vec::new()),
    };
    let class = match class {
        Expr::Name(name) => name.id.to_string(),
        Expr::Attribute(attribute) => attribute.attr.to_string(),
        _ => return None,
    };
    Some(Raised { class, args })
}

fn given(argument: &Expr) -> Option<Given> {
    if let Expr::JoinedStr(template) = argument {
        let mut text = String::new();
        for part in &template.values {
            match part {
                Expr::Constant(ast::ExprConstant {
                    value: Constant::Str(run),
                    ..
                }) => text.push_str(run),
                _ => text.push(HOLE),
            }
        }
        return Some(Given::Template(text));
    }
    Some(Given::Literal {
        value: spelled(argument)?,
        text: match argument {
            Expr::Constant(ast::ExprConstant {
                value: Constant::Str(text),
                ..
            }) => Some(text.clone()),
            _ => None,
        },
    })
}

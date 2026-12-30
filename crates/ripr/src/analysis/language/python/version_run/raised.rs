//! What a run raises, for a test that expects it (#22250).
//!
//! `with pytest.raises(ValueError, match="neg"): fee(-1)` is a check like any
//! other: it holds when the block raises that error. A raise ends the run like
//! code that is not modelled, and leaves here what was raised. Only a plain
//! `raise ValueError(...)` of a built-in error counts. An error Python itself
//! raises (`{}["a"]`) is not told from unread code.

use super::super::PythonTest;
use super::{Locals, Names, Run, Value};
use rustpython_parser::ast::{self, Expr, Stmt};

/// The errors read. One is expected only by its own name: a `LookupError` that
/// may be a `KeyError` is not.
const ERRORS: [&str; 12] = [
    "ArithmeticError",
    "AssertionError",
    "AttributeError",
    "ImportError",
    "IndexError",
    "KeyError",
    "LookupError",
    "NotImplementedError",
    "OverflowError",
    "RuntimeError",
    "TypeError",
    "ValueError",
];

#[derive(Clone, Debug)]
pub(super) struct Raised {
    pub(super) name: String,
    /// The message, where it is one text.
    message: Option<String>,
}

/// The error a `with` block of a test expects.
pub(super) struct Expected {
    name: String,
    message: Option<String>,
}

impl Expected {
    /// `None` unless `raised` is surely what the block waits for.
    pub(super) fn holds(&self, raised: &Raised) -> Option<()> {
        (self.name == raised.name).then_some(())?;
        let Some(wanted) = &self.message else {
            return Some(());
        };
        raised.message.as_ref()?.contains(wanted).then_some(())
    }
}

impl Run<'_, '_> {
    /// Records `raise ValueError(...)`. The run ends there, so this has no
    /// value to give.
    pub(super) fn raise(&mut self, raise: &ast::StmtRaise, names: &Names, locals: &Locals) {
        let (Some(error), None) = (&raise.exc, &raise.cause) else {
            return;
        };
        let (name, message) = match error.as_ref() {
            Expr::Name(name) => (name.id.as_str(), None),
            Expr::Call(call) if call.keywords.is_empty() => {
                let Expr::Name(name) = call.func.as_ref() else {
                    return;
                };
                let mut given = Vec::new();
                for argument in &call.args {
                    let Some(value) = self.local_value(argument, names, locals) else {
                        return;
                    };
                    given.push(value);
                }
                let message = match given.as_slice() {
                    // `str(KeyError("a"))` is `'a'`, in quotes.
                    [Value::Str(text)] if name.id.as_str() != "KeyError" => Some(text.clone()),
                    _ => None,
                };
                (name.id.as_str(), message)
            }
            _ => return,
        };
        if ERRORS.contains(&name) && self.is_builtin(name, names) {
            self.read.insert(name.to_string());
            self.raised = Some(Raised {
                name: name.to_string(),
                message,
            });
        }
    }

    /// The error of `pytest.raises(ValueError, match="...")` and
    /// `self.assertRaises(ValueError)`.
    pub(super) fn expected_error(
        &mut self,
        test: &PythonTest,
        item: &ast::WithItem,
        names: &Names,
    ) -> Option<Expected> {
        let Expr::Call(call) = &item.context_expr else {
            return None;
        };
        let Expr::Attribute(method) = call.func.as_ref() else {
            return None;
        };
        let Expr::Name(receiver) = method.value.as_ref() else {
            return None;
        };
        let receiver = receiver.id.as_str();
        if names.contains_key(receiver) {
            return None;
        }
        let (error, message) = match (receiver, method.attr.as_str()) {
            ("pytest", "raises") => {
                let rebinding = &test.constant_rebinding;
                let own = |name: &str| {
                    !rebinding.module_rebinds(name)
                        && test
                            .imports
                            .iter()
                            .filter(|import| import.alias == name)
                            .all(|import| {
                                import.source_module.is_empty() && import.imported == name
                            })
                        && test.imports.iter().any(|import| import.alias == name)
                };
                if !own("pytest") || rebinding.assigns_attribute("raises") {
                    return None;
                }
                let [error] = call.args.as_slice() else {
                    return None;
                };
                let message = match call.keywords.as_slice() {
                    [] => None,
                    [pattern] if pattern.arg.as_deref() == Some("match") => {
                        let Value::Str(text) = self.value(&pattern.value, names)? else {
                            return None;
                        };
                        // A dot matches itself; any other sign may mean more.
                        if text.contains([
                            '\\', '^', '$', '*', '+', '?', '{', '}', '[', ']', '|', '(', ')',
                        ]) {
                            return None;
                        }
                        Some(text)
                    }
                    _ => return None,
                };
                (error, message)
            }
            ("self", "assertRaises") if call.keywords.is_empty() => {
                let [error] = call.args.as_slice() else {
                    return None;
                };
                let own = test
                    .constant_rebinding
                    .outside_test_names
                    .as_deref()?
                    .iter()
                    .any(|name| name == "assertRaises");
                if own {
                    return None;
                }
                (error, None)
            }
            _ => return None,
        };
        let Expr::Name(name) = error else {
            return None;
        };
        let name = name.id.as_str();
        (ERRORS.contains(&name) && self.is_builtin(name, names)).then(|| {
            self.read.insert(name.to_string());
            Expected {
                name: name.to_string(),
                message,
            }
        })
    }
}

/// The one item of a plain `with`.
pub(super) fn only_item(with: &ast::StmtWith) -> Option<(&ast::WithItem, &[Stmt])> {
    let [item] = with.items.as_slice() else {
        return None;
    };
    Some((item, &with.body))
}

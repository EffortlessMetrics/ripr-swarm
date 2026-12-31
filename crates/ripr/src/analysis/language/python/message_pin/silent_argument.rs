//! An argument of a `raise` that only sets an attribute of the error (#21907).
//!
//! ```python
//! class NotFound(Exception):
//!     def __init__(self, msg, status=404):
//!         super().__init__(msg)
//!         self.status = status
//! ```
//!
//! `raise NotFound("no key", status=404)` changed to `status=410` leaves the
//! class, `str()`, `repr()` and `args` of the error as they were. A test that
//! reads nothing else of it (`match="no key"`) passes before and after.
//!
//! The gate only withholds, and only when it reads the class, both versions
//! of the `raise`, and every use the tests make of the caught error.

use super::argument_raise::exception_body_statements;
use super::{
    MessagePinGap, is_strong_error_variant, owner_raise_unwrapped, plain_message_class,
    related_tests_may_rebind, test_side_may_translate,
};
use crate::analysis::language::python::assertion_selection::PythonAssertionFocus;
use crate::analysis::language::python::constant_arithmetic::RunOwnersAndTests;
use crate::analysis::language::python::exception_variant::{
    builtin_exception_ancestors, builtin_exception_parent, owner_scope_leaves_unbound,
};
use crate::analysis::language::python::module_constants::{
    ModuleBindingFacts, visit_exprs_in_statements, visit_statements,
};
use crate::analysis::language::python::raising_calls::is_wrapped;
use crate::analysis::language::python::related_tests::{
    PythonRelatedCandidate, cross_module_callers_exceed_cap, helper_caller_walk_incomplete,
    helper_owner_call_candidates,
};
use crate::analysis::language::python::route_client::mentions_word;
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::language::python::source_utils::text_for_range;
use crate::analysis::language::python::{PythonAssertion, PythonOwner, PythonTest, expr_full_name};
use crate::domain::OracleStrength;
use rustpython_parser::ast::{self, Expr, ExprContext, Mod, Ranged, Stmt};
use std::collections::BTreeSet;
use std::path::Path;

/// Evidence that every strong assertion on the changed `raise` reads parts of
/// the error that the edit leaves alone.
pub(in crate::analysis::language::python) fn python_silent_argument_gap(
    (line_text, old_line_text): (&str, Option<&str>),
    owner: &PythonOwner,
    owner_source: Option<&str>,
    line: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    (owners, all_tests): RunOwnersAndTests<'_>,
) -> Option<MessagePinGap> {
    let source = owner_source?;
    let before: Vec<&str> = source
        .lines()
        .enumerate()
        .map(|(at, text)| {
            if at + 1 == line {
                old_line_text
            } else {
                Some(text)
            }
        })
        .collect::<Option<_>>()?;
    if source.lines().nth(line.checked_sub(1)?)?.trim() != line_text.trim() {
        return None;
    }
    let new = Raised::at(source, line)?;
    let old = Raised::at(&before.join("\n"), line)?;
    let module = module(source)?;
    let facts = ModuleBindingFacts::of(source, &module);
    let class = StoringClass::read(&new.class, source, &module, &facts, 0)?;
    let attributes = class.attributes_set_apart(&old, &new)?;
    if !owner_scope_leaves_unbound(Some(source), owner, &[&new.class])
        || is_wrapped(owner)
        || !owner_raise_unwrapped(owner, owner_source, line)
        || related_tests_may_rebind(related_candidates, &new.class)
    {
        return None;
    }
    let mut seen = false;
    for candidate in related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        let test = candidate.test;
        for assertion in test
            .assertions
            .iter()
            .filter(|assertion| focus.admits(assertion))
        {
            if !is_strong_error_variant(assertion) {
                // A value the owner returned came past no `raise`. Any other
                // value may come from a caller that reads the error.
                if assertion.oracle_strength == OracleStrength::Strong
                    && !mentions_word(&assertion.gate_text, &owner.name)
                {
                    return None;
                }
                continue;
            }
            if !block_is_one_call(owner, assertion)
                || !checks_text_only(assertion)
                || test_side_may_translate(candidate, assertion)
            {
                return None;
            }
            seen = true;
        }
        if !reads_only_unchanged_parts(test, &class, &attributes) {
            return None;
        }
    }
    // A test of a function that calls the owner may see what that function
    // makes of the attribute (`except NotFound as err: return err.status`).
    if !seen
        || helper_caller_walk_incomplete(owner, owners)
        || cross_module_callers_exceed_cap(owner, owners)
        || !helper_owner_call_candidates(owner, owners, all_tests).is_empty()
    {
        return None;
    }
    let names: Vec<String> = attributes.iter().map(|name| format!("`{name}`")).collect();
    let names = names.join(", ");
    Some(MessagePinGap {
        action: "Assert the exact value of that attribute on the caught error.",
        discriminator: format!("exception attribute {names}"),
        reason: format!(
            "the edit changes only what `{}` stores as {names}, and every strong related error assertion reads the class or the message, which stay the same",
            new.class
        ),
        matches_neither_only: false,
    })
}

fn module(source: &str) -> Option<Vec<Stmt>> {
    match parse_module_result(Path::new("<module>"), source) {
        Ok(Mod::Module(module)) => Some(module.body),
        _ => None,
    }
}

/// One `raise Class(...)`, as written.
struct Raised {
    class: String,
    cause: Option<String>,
    positional: Vec<Argument>,
    keywords: Vec<(String, Argument)>,
}

#[derive(PartialEq, Eq)]
struct Argument {
    text: String,
    /// Reading it can neither raise nor do anything else.
    plain: bool,
}

impl Argument {
    fn of(source: &str, value: &Expr) -> Self {
        Self {
            text: text_for_range(source, value.range()),
            plain: is_plain(value),
        }
    }
}

fn is_plain(value: &Expr) -> bool {
    match value {
        Expr::Constant(_) | Expr::Name(_) => true,
        Expr::UnaryOp(unary) => matches!(unary.operand.as_ref(), Expr::Constant(_)),
        Expr::Tuple(tuple) => tuple.elts.iter().all(is_plain),
        Expr::List(list) => list.elts.iter().all(is_plain),
        _ => false,
    }
}

impl Raised {
    fn at(source: &str, line: usize) -> Option<Self> {
        let module = module(source)?;
        let mut start = 0;
        let mut end = source.len();
        for (at, text) in source.split_inclusive('\n').enumerate() {
            if at + 1 == line {
                end = start + text.trim_end().len();
                start += text.len() - text.trim_start().len();
                break;
            }
            start += text.len();
        }
        let mut found = None;
        visit_statements(&module, &mut |statement| {
            if let Stmt::Raise(raise) = statement
                && usize::from(raise.range.start()) <= start
                && end <= usize::from(raise.range.end())
            {
                found = Self::of(source, raise);
            }
        });
        found
    }

    fn of(source: &str, raise: &ast::StmtRaise) -> Option<Self> {
        let Expr::Call(call) = raise.exc.as_deref()? else {
            return None;
        };
        let Expr::Name(class) = call.func.as_ref() else {
            return None;
        };
        if call.args.iter().any(|arg| matches!(arg, Expr::Starred(_))) {
            return None;
        }
        Some(Self {
            class: class.id.to_string(),
            cause: raise
                .cause
                .as_ref()
                .map(|cause| text_for_range(source, cause.range())),
            positional: call
                .args
                .iter()
                .map(|value| Argument::of(source, value))
                .collect(),
            keywords: call
                .keywords
                .iter()
                .map(|keyword| {
                    Some((
                        keyword.arg.as_ref()?.to_string(),
                        Argument::of(source, &keyword.value),
                    ))
                })
                .collect::<Option<_>>()?,
        })
    }

    /// The argument given for each parameter.
    fn given(&self, parameters: &[String], positional: usize) -> Option<Vec<(String, &Argument)>> {
        if self.positional.len() > positional {
            return None;
        }
        let given: Vec<(String, &Argument)> = parameters
            .iter()
            .cloned()
            .zip(&self.positional)
            .chain(
                self.keywords
                    .iter()
                    .map(|(name, value)| (name.clone(), value)),
            )
            .collect();
        let names: BTreeSet<&String> = given.iter().map(|(name, _)| name).collect();
        (names.len() == given.len() && names.iter().all(|name| parameters.contains(name)))
            .then_some(given)
    }
}

/// An exception class whose `__init__` keeps some parameters as attributes
/// and passes others to its base.
struct StoringClass {
    parameters: Vec<String>,
    /// How many of them take a positional argument.
    positional: usize,
    /// The default of each parameter that has one.
    defaults: Vec<(String, Argument)>,
    /// `(parameter, attribute)` of each `self.attribute = parameter` that is
    /// all the class does with either.
    kept: Vec<(String, String)>,
    /// Every attribute `__init__` sets.
    set: BTreeSet<String>,
}

impl StoringClass {
    fn read(
        name: &str,
        source: &str,
        module: &[Stmt],
        facts: &ModuleBindingFacts,
        depth: usize,
    ) -> Option<Self> {
        if depth >= 4 || !facts.bound_once(name) || facts.assigns_dunder() {
            return None;
        }
        let class = module.iter().find_map(|statement| match statement {
            Stmt::ClassDef(class) if class.name.as_str() == name => Some(class),
            _ => None,
        })?;
        let [Expr::Name(base)] = class.bases.as_slice() else {
            return None;
        };
        if !class.decorator_list.is_empty() || !class.keywords.is_empty() {
            return None;
        }
        let base = base.id.as_str();
        let initializer = class.body.iter().find_map(|statement| match statement {
            Stmt::FunctionDef(function) if function.name.as_str() == "__init__" => Some(function),
            _ => None,
        });
        let Some(initializer) = initializer else {
            // A class that only names its base raises the same way.
            return class
                .body
                .iter()
                .all(says_nothing)
                .then(|| Self::read(base, source, module, facts, depth + 1))?;
        };
        let base_keeps_nothing = if builtin_exception_parent(base).is_some() {
            facts.unbound(base) && holds_args_only(base)
        } else {
            plain_message_class(base, module, facts, 0)
        };
        if !base_keeps_nothing || !initializer.decorator_list.is_empty() {
            return None;
        }
        Self::of(source, class, initializer)
    }

    fn of(
        source: &str,
        class: &ast::StmtClassDef,
        initializer: &ast::StmtFunctionDef,
    ) -> Option<Self> {
        let arguments = &initializer.args;
        if arguments.vararg.is_some() || arguments.kwarg.is_some() {
            return None;
        }
        let mut taken = arguments
            .posonlyargs
            .iter()
            .chain(&arguments.args)
            .map(|argument| argument.def.arg.to_string());
        let receiver = taken.next()?;
        let mut parameters: Vec<String> = taken.collect();
        let positional = parameters.len();
        parameters.extend(
            arguments
                .kwonlyargs
                .iter()
                .map(|argument| argument.def.arg.to_string()),
        );
        let defaults = arguments
            .posonlyargs
            .iter()
            .chain(&arguments.args)
            .chain(&arguments.kwonlyargs)
            .filter_map(|argument| {
                let default = argument.default.as_deref()?;
                Some((argument.def.arg.to_string(), Argument::of(source, default)))
            })
            .collect();
        // Each name the class uses. Whatever may see every attribute at once
        // (`vars(self)`, `self.__dict__`) ends the reading.
        let mut words: Vec<String> = Vec::new();
        let mut opaque = false;
        // `self` as such, and `self` read for one attribute.
        let (mut receivers, mut read_apart) = (0usize, 0usize);
        visit_exprs_in_statements(&class.body, &mut |expr| match expr {
            Expr::Name(name) => {
                let name = name.id.as_str();
                opaque |= matches!(
                    name,
                    "vars" | "getattr" | "setattr" | "locals" | "eval" | "exec"
                );
                receivers += usize::from(name == receiver || name == "self");
                words.push(name.to_string());
            }
            Expr::Attribute(attribute) => {
                let attr = attribute.attr.as_str();
                opaque |= attr.starts_with("__")
                    && !matches!(attr, "__init__" | "__class__" | "__name__");
                if matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == receiver || name.id.as_str() == "self")
                {
                    read_apart += 1;
                }
                words.push(format!(".{attr}"));
            }
            _ => {}
        });
        // A property or method of the class may stand behind an attribute.
        let mut defined: BTreeSet<String> = BTreeSet::new();
        for statement in &class.body {
            match statement {
                Stmt::FunctionDef(function) => {
                    let name = function.name.as_str();
                    opaque |= name.starts_with("__")
                        && !matches!(name, "__init__" | "__str__" | "__repr__");
                    defined.insert(name.to_string());
                }
                Stmt::AsyncFunctionDef(function) => {
                    defined.insert(function.name.to_string());
                }
                Stmt::AnnAssign(_) => {}
                statement if says_nothing(statement) => {}
                _ => return None,
            }
        }
        let mut kept = Vec::new();
        let mut set = BTreeSet::new();
        let mut calls_base = false;
        for statement in &initializer.body {
            if let Some(uses_receiver) = base_call(statement, &receiver) {
                calls_base = true;
                read_apart += usize::from(uses_receiver);
                continue;
            }
            let (target, value) = match statement {
                Stmt::Assign(assign) => match assign.targets.as_slice() {
                    [target] => (target, assign.value.as_ref()),
                    _ => continue,
                },
                Stmt::AnnAssign(assign) => match assign.value.as_deref() {
                    Some(value) => (assign.target.as_ref(), value),
                    None => continue,
                },
                _ => continue,
            };
            let Expr::Attribute(target) = target else {
                continue;
            };
            if !matches!(target.value.as_ref(), Expr::Name(name) if name.id.as_str() == receiver) {
                continue;
            }
            let attribute = target.attr.to_string();
            set.insert(attribute.clone());
            if let Expr::Name(value) = value {
                kept.push((value.id.to_string(), attribute));
            }
        }
        // Without the call, `args` holds every argument of the `raise`.
        if opaque || !calls_base || receivers > read_apart {
            return None;
        }
        let uses = |word: &str| words.iter().filter(|used| used.as_str() == word).count();
        kept.retain(|(parameter, attribute)| {
            uses(parameter) == 1
                && uses(&format!(".{attribute}")) == 1
                && !defined.contains(attribute)
                && attribute != "args"
                && !attribute.starts_with("__")
        });
        Some(Self {
            parameters,
            positional,
            defaults,
            kept,
            set,
        })
    }

    /// The attributes that differ between the two errors, when nothing else
    /// of them does.
    fn attributes_set_apart(&self, old: &Raised, new: &Raised) -> Option<BTreeSet<String>> {
        if old.class != new.class || old.cause != new.cause {
            return None;
        }
        let before = old.given(&self.parameters, self.positional)?;
        let after = new.given(&self.parameters, self.positional)?;
        let mut attributes = BTreeSet::new();
        for parameter in &self.parameters {
            let find = |given: &[(String, &Argument)]| {
                given
                    .iter()
                    .find(|(name, _)| name == parameter)
                    .map(|(_, argument)| *argument)
                    .or_else(|| {
                        self.defaults
                            .iter()
                            .find(|(name, _)| name == parameter)
                            .map(|(_, default)| default)
                    })
                    .map(|argument| (argument.text.clone(), argument.plain))
            };
            let (old, new) = (find(&before), find(&after));
            if old == new {
                continue;
            }
            if [&old, &new]
                .iter()
                .any(|side| side.as_ref().is_some_and(|(_, plain)| !plain))
            {
                return None;
            }
            let (_, attribute) = self.kept.iter().find(|(name, _)| name == parameter)?;
            attributes.insert(attribute.clone());
        }
        (!attributes.is_empty()).then_some(attributes)
    }
}

/// A docstring, `pass` or `...`.
fn says_nothing(statement: &Stmt) -> bool {
    match statement {
        Stmt::Pass(_) => true,
        Stmt::Expr(expr) => matches!(expr.value.as_ref(), Expr::Constant(_)),
        _ => false,
    }
}

/// Whether errors of this builtin class hold `args` and nothing else.
fn holds_args_only(name: &str) -> bool {
    let has_more = |name: &str| matches!(name, "AttributeError" | "ImportError" | "NameError");
    matches!(name, "Exception" | "BaseException")
        || builtin_exception_ancestors(name).is_some_and(|ancestors| {
            !has_more(name) && !ancestors.iter().any(|ancestor| has_more(ancestor))
        })
}

/// Whether `statement` is `super().__init__(...)` (`Some(false)`) or
/// `Base.__init__(self, ...)` (`Some(true)`).
fn base_call(statement: &Stmt, receiver: &str) -> Option<bool> {
    let Stmt::Expr(statement) = statement else {
        return None;
    };
    let Expr::Call(call) = statement.value.as_ref() else {
        return None;
    };
    let Expr::Attribute(function) = call.func.as_ref() else {
        return None;
    };
    if function.attr.as_str() != "__init__" {
        return None;
    }
    match function.value.as_ref() {
        Expr::Call(base) => (base.args.is_empty()
            && matches!(base.func.as_ref(), Expr::Name(name) if name.id.as_str() == "super"))
        .then_some(false),
        Expr::Name(_) => {
            matches!(call.args.first(), Some(Expr::Name(name)) if name.id.as_str() == receiver)
                .then_some(true)
        }
        _ => None,
    }
}

/// Whether the block of `assertion` is one call of the owner.
fn block_is_one_call(owner: &PythonOwner, assertion: &PythonAssertion) -> bool {
    let Some(body) = exception_body_statements(assertion) else {
        return false;
    };
    let value = match body.as_slice() {
        [Stmt::Expr(statement)] => &statement.value,
        [Stmt::Assign(statement)] => &statement.value,
        _ => return false,
    };
    let call = match value.as_ref() {
        Expr::Await(awaited) => awaited.value.as_ref(),
        value => value,
    };
    matches!(call, Expr::Call(call) if match call.func.as_ref() {
        Expr::Name(name) => name.id.as_str() == owner.name,
        Expr::Attribute(attribute) => attribute.attr.as_str() == owner.name,
        _ => false,
    })
}

/// Whether the call that expects the error is given nothing but classes and a
/// pattern. `check=` may read anything.
fn checks_text_only(assertion: &PythonAssertion) -> bool {
    let Some(body) = module(&assertion.text) else {
        return false;
    };
    let [Stmt::Expr(statement)] = body.as_slice() else {
        return false;
    };
    matches!(statement.value.as_ref(), Expr::Call(call) if call.keywords.iter().all(|keyword| {
        keyword.arg.as_ref().is_some_and(|name| {
            matches!(name.as_str(), "match" | "expected_exception" | "expected_regex" | "msg")
        })
    }))
}

/// Whether every use the test makes of a caught error reads a part of it that
/// the edit leaves alone.
fn reads_only_unchanged_parts(
    test: &PythonTest,
    class: &StoringClass,
    changed: &BTreeSet<String>,
) -> bool {
    let Some(module) = module(&test.body_text) else {
        return false;
    };
    let mut caught: BTreeSet<String> = BTreeSet::new();
    let mut readable = true;
    let mut bind = |target: &Expr| match target {
        Expr::Name(name) => {
            caught.insert(name.id.to_string());
        }
        _ => readable = false,
    };
    visit_statements(&module, &mut |statement| match statement {
        Stmt::With(with) => with
            .items
            .iter()
            .filter_map(|item| item.optional_vars.as_deref())
            .for_each(&mut bind),
        Stmt::AsyncWith(with) => with
            .items
            .iter()
            .filter_map(|item| item.optional_vars.as_deref())
            .for_each(&mut bind),
        Stmt::Assign(assign) if expects_error(&assign.value) => {
            assign.targets.iter().for_each(&mut bind);
        }
        _ => {}
    });
    let is_error = |expr: &Expr| {
        matches!(expr, Expr::Attribute(attribute)
            if matches!(attribute.attr.as_str(), "value" | "exception")
                && matches!(attribute.value.as_ref(), Expr::Name(name) if caught.contains(name.id.as_str())))
    };
    let mut loads = 0usize;
    let mut read = 0usize;
    visit_exprs_in_statements(&module, &mut |expr| match expr {
        Expr::Name(name) if name.ctx == ExprContext::Load && caught.contains(name.id.as_str()) => {
            loads += 1;
        }
        Expr::Lambda(_) => readable = false,
        Expr::Call(call) => {
            // `isinstance(error.value, NotFound)`, `str(error.value)`.
            if let Expr::Name(function) = call.func.as_ref()
                && matches!(function.id.as_str(), "str" | "repr" | "isinstance" | "type")
                && call.args.first().is_some_and(is_error)
            {
                read += 1;
            }
        }
        Expr::Attribute(attribute) => {
            let attr = attribute.attr.as_str();
            let harmless = attr == "args" || (class.set.contains(attr) && !changed.contains(attr));
            let of_the_check = matches!(attr, "type" | "typename" | "match")
                && matches!(attribute.value.as_ref(), Expr::Name(name) if caught.contains(name.id.as_str()));
            read += usize::from((is_error(&attribute.value) && harmless) || of_the_check);
        }
        _ => {}
    });
    readable && loads == read
}

fn expects_error(value: &Expr) -> bool {
    matches!(value, Expr::Call(call) if expr_full_name(&call.func).is_some_and(|name| {
        name.rsplit('.').next().is_some_and(|name| {
            name == "raises" || name.starts_with("assertRaises")
        })
    }))
}

#[cfg(test)]
mod tests;

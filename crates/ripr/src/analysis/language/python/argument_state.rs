//! A test that reads what the function did to the object it was given (#23296).
//!
//! ```python
//! def f(o, n):
//!     o.append(n + 1)      # was: n
//!
//! def test_b():
//!     o = []
//!     f(o, 1)
//!     assert o == [2]
//! ```
//!
//! The function writes one part of the object: a field, an item under a known
//! key, or an appended item. The write is a statement of the body itself with
//! no `return` before it, so each call runs it, and nothing after it writes
//! that part again. The test binds the object once, hands it to its one call of
//! the function and then only reads it. An assertion counts when it compares
//! that part, and the two lines write different values for the input of the
//! test ([`super::argument_values`]).

use super::argument_values::{Names, Value, value_of};
use super::effect_alignment::{owner_call_arguments, owner_call_names_by_class};
use super::mock_call_checks::{
    OwnerNames, bound_once, branches, is_name, is_pinned, repeats, stores, values_differ,
};
use super::module_constants::{visit_exprs_in_statements, visit_statements, walk_expr};
use super::related_tests::import_source_module_matches_owner;
use super::result_unread_store::module_classes;
use super::sink_alignment::{dedent_python, parse_test_function_scope};
use super::source_facts::parse_module_result;
use super::source_utils::{SourceText, line_for_range_start};
use super::{PythonOwner, PythonTest, expr_full_name};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, CmpOp, Expr, ExprContext, Mod, Operator, Ranged, Stmt};
use rustpython_parser::text_size::TextRange;
use std::path::Path;

/// The changed line writes a part of the owner's parameter.
#[derive(Clone, Debug)]
pub(super) struct ArgumentWrite {
    parameter: String,
    old: Written,
    new: Written,
    names: OwnerNames,
    /// The line is the owner's only use of the parameter that may add or move
    /// an item.
    only_change: bool,
    /// The plain classes of the owner's module, with the attributes whose store
    /// runs code of the class.
    classes: Vec<(String, Vec<String>)>,
}

/// One write: `p.a = value`, `p[key] += value`, `p.append(value)`.
#[derive(Clone, Debug)]
struct Written {
    parameter: String,
    place: Place,
    /// `+=` and `-=`.
    step: Option<Operator>,
    value: String,
}

#[derive(Clone, Debug)]
enum Place {
    Field(String),
    Item(Expr),
    End,
}

impl Place {
    fn is(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Field(left), Self::Field(right)) => left == right,
            (Self::Item(left), Self::Item(right)) => match (left, right) {
                (Expr::Name(left), Expr::Name(right)) => left.id == right.id,
                _ => {
                    let none = Names::new();
                    matches!((value_of(left, &none), value_of(right, &none)),
                        (Some(left), Some(right)) if left.equals(&right))
                }
            },
            (Self::End, Self::End) => true,
            _ => false,
        }
    }
}

impl Written {
    fn of(line: &str) -> Option<Self> {
        let line = line.trim();
        let (_, statements) = parse_test_function_scope(line)?;
        let [statement] = statements.as_slice() else {
            return None;
        };
        let text = |expr: &Expr| {
            let range = expr.range();
            line.get(usize::from(range.start())..usize::from(range.end()))
                .map(str::to_string)
        };
        let (target, step, value) = match statement {
            Stmt::Assign(assign) => {
                let [target] = assign.targets.as_slice() else {
                    return None;
                };
                (target, None, &assign.value)
            }
            Stmt::AugAssign(assign) if matches!(assign.op, Operator::Add | Operator::Sub) => {
                (assign.target.as_ref(), Some(assign.op), &assign.value)
            }
            Stmt::Expr(expr) => {
                let Expr::Call(call) = expr.value.as_ref() else {
                    return None;
                };
                let (Expr::Attribute(method), [value], []) = (
                    call.func.as_ref(),
                    call.args.as_slice(),
                    call.keywords.as_slice(),
                ) else {
                    return None;
                };
                let Expr::Name(parameter) = method.value.as_ref() else {
                    return None;
                };
                return (method.attr.as_str() == "append" && !matches!(value, Expr::Starred(_)))
                    .then(|| {
                        Some(Self {
                            parameter: parameter.id.to_string(),
                            place: Place::End,
                            step: None,
                            value: text(value)?,
                        })
                    })
                    .flatten();
            }
            _ => return None,
        };
        let (object, place) = match target {
            Expr::Attribute(field) => (&field.value, Place::Field(field.attr.to_string())),
            Expr::Subscript(item)
                if matches!(item.slice.as_ref(), Expr::Constant(_) | Expr::Name(_)) =>
            {
                (&item.value, Place::Item(item.slice.as_ref().clone()))
            }
            _ => return None,
        };
        let Expr::Name(parameter) = object.as_ref() else {
            return None;
        };
        Some(Self {
            parameter: parameter.id.to_string(),
            place,
            step,
            value: text(value)?,
        })
    }
}

impl ArgumentWrite {
    pub(super) fn of(
        source: &str,
        owner: &PythonOwner,
        line: usize,
        old_line: Option<&str>,
    ) -> Option<Self> {
        let new_line = source.lines().nth(line.checked_sub(1)?)?;
        let (old, new) = (Written::of(old_line?)?, Written::of(new_line)?);
        if old.parameter != new.parameter || !old.place.is(&new.place) {
            return None;
        }
        let plain = owner
            .decorators
            .iter()
            .all(|name| matches!(name.as_str(), "staticmethod" | "classmethod"));
        let receiver = usize::from(
            matches!(
                owner.owner_kind,
                Some(OwnerKind::Method | OwnerKind::ClassMethod)
            ) && !owner.decorators.iter().any(|name| name == "staticmethod"),
        );
        if !plain
            || !owner
                .parameters
                .iter()
                .skip(receiver)
                .any(|parameter| parameter.name == new.parameter)
        {
            return None;
        }
        let first = owner.start_line.checked_sub(1)?;
        let lines: Vec<&str> = source.lines().take(owner.end_line).skip(first).collect();
        let text = dedent_python(&lines.join("\n"));
        let Ok(Mod::Module(module)) = parse_module_result(Path::new("<argument>"), &text) else {
            return None;
        };
        let [Stmt::FunctionDef(function)] = module.body.as_slice() else {
            return None;
        };
        let body = function.body.as_slice();
        let places = SourceText::new(&text);
        let at = body.iter().position(|statement| {
            line_for_range_start(&places, statement.range()) + first == line
        })?;
        let parameter = new.parameter.as_str();
        if stores(body).contains_key(parameter)
            || suspends(body)
            || returns(&body[..at])
            || keeps(body, parameter)
        {
            return None;
        }
        let after = Uses::of(&body[at + 1..], parameter, &new.place);
        let (before, whole) = (
            Uses::of(&body[..at], parameter, &new.place),
            Uses::of(body, parameter, &new.place),
        );
        // A later append leaves the item where it is.
        let later = match new.place {
            Place::End => after.other_calls + after.stores,
            _ => after.other_calls + after.appends + after.same_place + after.stores,
        };
        if later + after.handed > 0 {
            return None;
        }
        Some(Self {
            parameter: new.parameter.clone(),
            only_change: before.handed == 0
                && whole.other_calls == 0
                && whole.appends <= 1
                && whole.stores <= usize::from(!matches!(new.place, Place::End)),
            names: OwnerNames::of(source, body),
            classes: match new.place {
                Place::Field(_) => module_classes(source),
                _ => Vec::new(),
            },
            old,
            new,
        })
    }

    fn values_differ(&self, names: &Names) -> bool {
        let (old, new) = (&self.old, &self.new);
        if old.step == new.step {
            return old.value != new.value && values_differ(&old.value, &new.value, names);
        }
        // `+= 1` made `-= 1`: the same step the other way.
        old.value == new.value
            && old.step.is_some()
            && new.step.is_some()
            && self
                .value(&new.value, names)
                .and_then(|value| value.integer())
                .is_some_and(|step| step != 0)
    }

    /// Whether the object `made` builds holds the very value the line writes.
    /// A class that is not read here, or that has a setter, `__setattr__` or a
    /// base class, may store another one.
    fn keeps_what_it_is_given(&self, test: &PythonTest, owner: &PythonOwner, made: &Expr) -> bool {
        let call = match (made, &self.new.place) {
            (Expr::List(_), Place::End | Place::Item(_)) | (Expr::Dict(_), Place::Item(_)) => {
                return true;
            }
            (Expr::Call(call), _) => call,
            _ => return false,
        };
        let Some(name) = expr_full_name(&call.func) else {
            return false;
        };
        let known: &[&str] = match &self.new.place {
            Place::End => &["list", "collections.deque"],
            Place::Item(_) => &[
                "dict",
                "list",
                "collections.OrderedDict",
                "collections.defaultdict",
            ],
            Place::Field(_) => &[
                "types.SimpleNamespace",
                "unittest.mock.MagicMock",
                "unittest.mock.Mock",
            ],
        };
        if known.contains(&imported_path(test, &name).as_str()) {
            return true;
        }
        let Place::Field(field) = &self.new.place else {
            return false;
        };
        let from_owner = || {
            let imported = test.imports.iter().any(|import| {
                (import.imported == "*" || import.imported == name)
                    && import_source_module_matches_owner(import, owner, &test.file)
            });
            let class = self.classes.iter().find(|(known, _)| *known == name)?;
            imported.then_some(&class.1)
        };
        test.module_classes
            .iter()
            .find(|class| class.name == name)
            .map(|class| &class.intercepted)
            .or_else(from_owner)
            .is_some_and(|intercepted| !intercepted.iter().any(|name| name == "*" || name == field))
    }

    fn value(&self, text: &str, names: &Names) -> Option<Value> {
        value_of(&super::approx_band::parse_expression(text)?, names)
    }
}

/// What one test reads of the written part.
pub(super) struct ArgumentReads {
    local: String,
    place: ReadPlace,
    /// The truth of the written value on the old and on the new line.
    truth: Option<(bool, bool)>,
    /// Where the test's call of the owner ends.
    call_end: usize,
}

enum ReadPlace {
    Field(String),
    Item(Value),
    /// The appended item, with its index when the list starts out known.
    End(Option<usize>),
}

impl ArgumentReads {
    pub(super) fn of(
        write: &ArgumentWrite,
        test: &PythonTest,
        owner: &PythonOwner,
    ) -> Option<Self> {
        let calls = owner_call_arguments(test, owner, &write.parameter, true);
        let [(call_end, Some(local))] = calls.as_slice() else {
            return None;
        };
        let names = write.names.values(owner, test, 0);
        if !write.values_differ(&names) {
            return None;
        }
        let (parameters, body) = parse_test_function_scope(&test.body_text)?;
        if repeats(&body) || branches(&body) || parameters.iter().any(|name| name == local) {
            return None;
        }
        let callees = owner_call_names_by_class(test, owner);
        let at = body.iter().position(|statement| {
            matches!(statement, Stmt::Expr(_) | Stmt::Assign(_) | Stmt::Assert(_))
                && calls_owner(std::slice::from_ref(statement), &callees)
        })?;
        let (before, after) = (&body[..at], &body[at + 1..]);
        let bound = bound_once(before, &stores(&body))
            .into_iter()
            .find(|(name, _)| name == local)?
            .1;
        if keeps(&body, local)
            || !only_reads(after, local)
            || !write.keeps_what_it_is_given(test, owner, &bound)
        {
            return None;
        }
        let place = match &write.new.place {
            Place::Field(name) => ReadPlace::Field(name.clone()),
            Place::Item(key) => ReadPlace::Item(value_of(key, &names)?),
            Place::End => ReadPlace::End(
                (write.only_change && only_reads(before, local))
                    .then(|| match &bound {
                        Expr::List(list) => Some(list.elts.len()),
                        Expr::Call(call) => (call.args.is_empty()
                            && call.keywords.is_empty()
                            && is_name(&call.func, "list"))
                        .then_some(0),
                        _ => None,
                    })
                    .flatten(),
            ),
        };
        let truth = (write.old.step.is_none() && write.new.step.is_none())
            .then(|| {
                Some((
                    write.value(&write.old.value, &names)?.truthy(),
                    write.value(&write.new.value, &names)?.truthy(),
                ))
            })
            .flatten();
        Some(Self {
            local: (*local).to_string(),
            place,
            truth,
            call_end: *call_end,
        })
    }

    pub(super) fn observed_by(&self, assertion: &str, range: Option<TextRange>) -> bool {
        if range.is_none_or(|range| usize::from(range.start()) < self.call_end) {
            return false;
        }
        let Some((_, statements)) = parse_test_function_scope(assertion) else {
            return false;
        };
        match statements.as_slice() {
            [Stmt::Assert(assert)] => self.condition_observes(&assert.test),
            [Stmt::Expr(expr)] => {
                let Expr::Call(call) = expr.value.as_ref() else {
                    return false;
                };
                let Expr::Attribute(check) = call.func.as_ref() else {
                    return false;
                };
                is_name(&check.value, "self")
                    && match (check.attr.as_str(), call.args.as_slice()) {
                        (
                            "assertEqual" | "assertDictEqual" | "assertListEqual" | "assertIs",
                            [left, right, ..],
                        ) => self.equality_observes(left, right),
                        ("assertTrue" | "assertFalse", [read, ..]) => self.truth_observes(read),
                        _ => false,
                    }
            }
            _ => false,
        }
    }

    fn condition_observes(&self, condition: &Expr) -> bool {
        match condition {
            Expr::BoolOp(both) if matches!(both.op, ast::BoolOp::And) => both
                .values
                .iter()
                .any(|value| self.condition_observes(value)),
            Expr::UnaryOp(unary) if matches!(unary.op, ast::UnaryOp::Not) => {
                self.truth_observes(&unary.operand)
            }
            Expr::Compare(compare) => {
                match (compare.ops.as_slice(), compare.comparators.as_slice()) {
                    ([CmpOp::Eq], [right]) => self.equality_observes(&compare.left, right),
                    ([CmpOp::Is], [right @ Expr::Constant(_)]) => {
                        self.equality_observes(&compare.left, right)
                    }
                    _ => false,
                }
            }
            read => self.truth_observes(read),
        }
    }

    fn truth_observes(&self, read: &Expr) -> bool {
        self.truth.is_some_and(|(old, new)| old != new) && self.reads_part(read)
    }

    fn equality_observes(&self, left: &Expr, right: &Expr) -> bool {
        self.compared_to(left, right) || self.compared_to(right, left)
    }

    fn compared_to(&self, read: &Expr, expected: &Expr) -> bool {
        let mut own_value = is_pinned(expected);
        walk_expr(expected, &mut |inner| {
            own_value &= !is_name(inner, &self.local);
        });
        own_value
            && (self.reads_part(read)
                || is_name(read, &self.local)
                    && match (&self.place, expected) {
                        (ReadPlace::Item(_), Expr::Dict(dict)) => {
                            dict.keys.iter().all(Option::is_some)
                        }
                        (ReadPlace::End(_), Expr::List(_)) => true,
                        _ => false,
                    })
    }

    /// `o.b`, `o["b"]`, `o.get("b")`, `o[-1]`.
    fn reads_part(&self, read: &Expr) -> bool {
        let known = |key: &Expr| value_of(key, &Names::new());
        match (&self.place, read) {
            (ReadPlace::Field(name), Expr::Attribute(field)) => {
                field.attr.as_str() == name && is_name(&field.value, &self.local)
            }
            (ReadPlace::Item(key), Expr::Subscript(item)) => {
                is_name(&item.value, &self.local)
                    && known(&item.slice).is_some_and(|read| read.equals(key))
            }
            (ReadPlace::Item(key), Expr::Call(call)) => {
                let Expr::Attribute(get) = call.func.as_ref() else {
                    return false;
                };
                get.attr.as_str() == "get"
                    && is_name(&get.value, &self.local)
                    && call
                        .args
                        .first()
                        .and_then(known)
                        .is_some_and(|read| read.equals(key))
            }
            (ReadPlace::End(Some(index)), Expr::Subscript(item)) => {
                is_name(&item.value, &self.local)
                    && known(&item.slice)
                        .and_then(|read| read.integer())
                        .is_some_and(|read| read == -1 || usize::try_from(read) == Ok(*index))
            }
            _ => false,
        }
    }
}

/// `name` as the test's import spells it in full: `Mock` or `mock.Mock` is
/// `unittest.mock.Mock`. Empty for a name the test file binds again.
fn imported_path(test: &PythonTest, name: &str) -> String {
    let (first, rest) = name.split_once('.').unwrap_or((name, ""));
    if test.constant_rebinding.rebinds(first)
        || test.module_classes.iter().any(|class| class.name == first)
    {
        return String::new();
    }
    let import = test.imports.iter().find(|import| import.alias == first);
    let full = match import {
        Some(import) if import.source_module.is_empty() => import.imported.clone(),
        Some(import) => format!("{}.{}", import.source_module, import.imported),
        None => first.to_string(),
    };
    if rest.is_empty() {
        full
    } else {
        format!("{full}.{rest}")
    }
}

fn calls_owner(statements: &[Stmt], callees: &[String]) -> bool {
    let mut found = false;
    visit_exprs_in_statements(statements, &mut |expr| {
        if let Expr::Call(call) = expr {
            found |= expr_full_name(&call.func).is_some_and(|name| callees.contains(&name));
        }
    });
    found
}

fn returns(body: &[Stmt]) -> bool {
    let mut found = false;
    visit_statements(body, &mut |statement| {
        found |= matches!(statement, Stmt::Return(_));
    });
    found
}

/// A generator or a coroutine: a call alone does not run the body.
fn suspends(body: &[Stmt]) -> bool {
    let mut found = false;
    visit_exprs_in_statements(body, &mut |expr| {
        found |= matches!(expr, Expr::Yield(_) | Expr::YieldFrom(_) | Expr::Await(_));
    });
    found
}

/// Another name may stand for the object: `q = o`, `self.items = o`.
fn keeps(body: &[Stmt], name: &str) -> bool {
    let mut found = false;
    visit_statements(body, &mut |statement| {
        let value = match statement {
            Stmt::Assign(assign) => Some(&assign.value),
            Stmt::AnnAssign(assign) => assign.value.as_ref(),
            _ => None,
        };
        found |= value.is_some_and(|value| may_be(value, name));
    });
    visit_exprs_in_statements(body, &mut |expr| {
        found |= matches!(expr, Expr::NamedExpr(named) if may_be(&named.value, name));
    });
    found
}

/// Whether `expr` may hold the object itself: `o`, `(o, 1)`, `o or {}`.
fn may_be(expr: &Expr, name: &str) -> bool {
    match expr {
        Expr::Tuple(tuple) => tuple.elts.iter().any(|item| may_be(item, name)),
        Expr::List(list) => list.elts.iter().any(|item| may_be(item, name)),
        Expr::Dict(dict) => dict.values.iter().any(|item| may_be(item, name)),
        Expr::BoolOp(both) => both.values.iter().any(|item| may_be(item, name)),
        Expr::IfExp(choice) => may_be(&choice.body, name) || may_be(&choice.orelse, name),
        expr => is_name(expr, name),
    }
}

/// How the owner uses its parameter.
#[derive(Default)]
struct Uses {
    /// `p.append(..)`, `p.extend(..)`.
    appends: usize,
    /// Any other method call on it.
    other_calls: usize,
    /// Writes to the changed part, or to one that is not known to be another.
    same_place: usize,
    /// Writes through a subscript or a slice, for an appended item.
    stores: usize,
    /// The object is an argument of a call that may change it.
    handed: usize,
}

impl Uses {
    fn of(body: &[Stmt], name: &str, place: &Place) -> Self {
        let mut uses = Self::default();
        visit_exprs_in_statements(body, &mut |expr| match expr {
            Expr::Call(call) => {
                if let Expr::Attribute(method) = call.func.as_ref()
                    && is_name(&method.value, name)
                {
                    match method.attr.as_str() {
                        "append" | "extend" => uses.appends += 1,
                        method if READS.contains(&method) => {}
                        _ => uses.other_calls += 1,
                    }
                }
                uses.handed += usize::from(hands_on(call, name));
            }
            // `p.__dict__["b"] = 7`
            Expr::Attribute(field)
                if is_name(&field.value, name) && field.attr.as_str() == "__dict__" =>
            {
                uses.handed += 1;
            }
            Expr::Attribute(field)
                if is_name(&field.value, name) && !matches!(field.ctx, ExprContext::Load) =>
            {
                uses.same_place += usize::from(match place {
                    Place::Field(written) => written == field.attr.as_str(),
                    _ => false,
                });
            }
            Expr::Subscript(item)
                if is_name(&item.value, name) && !matches!(item.ctx, ExprContext::Load) =>
            {
                match place {
                    Place::End => uses.stores += 1,
                    Place::Item(written) => {
                        let none = Names::new();
                        let another = matches!(
                            (value_of(written, &none), value_of(&item.slice, &none)),
                            (Some(written), Some(other)) if !written.equals(&other)
                        );
                        uses.same_place += usize::from(!another);
                    }
                    Place::Field(_) => {}
                }
            }
            _ => {}
        });
        uses
    }
}

/// Methods of a list or dict that change nothing.
const READS: &[&str] = &["copy", "count", "get", "index", "items", "keys", "values"];

/// Builtins that change nothing they are given.
const READERS: &[&str] = &[
    "all",
    "any",
    "bool",
    "dict",
    "enumerate",
    "id",
    "isinstance",
    "len",
    "list",
    "max",
    "min",
    "print",
    "repr",
    "reversed",
    "set",
    "sorted",
    "str",
    "sum",
    "tuple",
    "type",
    "zip",
];

fn hands_on(call: &ast::ExprCall, name: &str) -> bool {
    let given = call.args.iter().any(|argument| match argument {
        Expr::Starred(starred) => is_name(&starred.value, name),
        argument => may_be(argument, name),
    }) || call
        .keywords
        .iter()
        .any(|keyword| may_be(&keyword.value, name));
    let reader = match call.func.as_ref() {
        Expr::Name(callee) => READERS.contains(&callee.id.as_str()),
        Expr::Attribute(method) => {
            method.attr.as_str().starts_with("assert") && is_name(&method.value, "self")
        }
        _ => false,
    };
    given && !reader
}

/// Whether these statements of the test leave the object `name` as it is.
fn only_reads(body: &[Stmt], name: &str) -> bool {
    let mut reads = true;
    visit_exprs_in_statements(body, &mut |expr| {
        reads &= match expr {
            Expr::Call(call) => {
                let own_call = matches!(call.func.as_ref(), Expr::Attribute(method)
                    if starts_at(&method.value, name)
                        && !READS.contains(&method.attr.as_str()));
                !own_call && !hands_on(call, name)
            }
            Expr::Attribute(field) => {
                matches!(field.ctx, ExprContext::Load) || !starts_at(&field.value, name)
            }
            Expr::Subscript(item) => {
                matches!(item.ctx, ExprContext::Load) || !starts_at(&item.value, name)
            }
            _ => true,
        };
    });
    reads
}

fn starts_at(expr: &Expr, name: &str) -> bool {
    match expr {
        Expr::Attribute(read) => starts_at(&read.value, name),
        Expr::Subscript(read) => starts_at(&read.value, name),
        expr => is_name(expr, name),
    }
}

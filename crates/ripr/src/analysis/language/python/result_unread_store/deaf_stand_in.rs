//! A changed argument of a call on a stand-in that ignores it (#23305).
//!
//! ```python
//! def load(c, x):
//!     return c.get(x + 1)      # was: c.get(x)
//!
//! c = Mock()
//! c.get.return_value = 5
//! assert load(c, 1) == 5
//! ```
//!
//! The mock answers 5 whatever it is given, so the assertion holds on both
//! versions. [`DeafStandIn::of`] reads from the owner's source which call
//! takes the changed argument, and [`DeafStandIn::is_passed_by_all`] whether
//! every call of the owner in its tests passes a stand-in that ignores it
//! ([`stand_in`]).
//!
//! The change may only be in the arguments of that call, or in a local whose
//! every read is such an argument. The call has to be made on a parameter
//! (`c.get(...)`, `get(...)`) or on a field that `__init__` fills from one
//! (`self.c.get(...)`). Both versions have to raise on the same inputs, and to
//! pass the same number of arguments under the same names unless a mock takes
//! them. Anything else keeps the credit.

pub(in crate::analysis::language::python) mod stand_in;

use super::super::bool_oracle::count_bindings;
use super::super::sink_alignment::field_apart::with_old_line;
use super::super::source_utils::{SourceText, line_for_range_start};
use super::{
    Argument, OwnerCall, TestView, UnreadStore, bind_arguments, callers_of, dotted,
    expressions_raise_alike, names_in, owner_calls,
};
use crate::analysis::language::python::module_constants::{
    body_bound_names, mentions_identifier, visit_exprs_in_statements, visit_statements,
};
use crate::analysis::language::python::related_tests::{
    PythonRelatedCandidate, PythonRelationKind,
};
use crate::analysis::language::python::sink_alignment::parse_test_function_scope;
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::language::python::{PythonOwner, PythonTest};
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use rustpython_parser::text_size::TextRange;
use stand_in::StandIns;
use std::path::Path;

/// Calls of the owner that take the changed argument, all on one object.
#[derive(Clone, Debug)]
pub(in crate::analysis::language::python) struct DeafStandIn {
    held_by: Holder,
    /// The attributes from that object to each called function (`["get"]`).
    paths: Vec<Vec<String>>,
    /// The first call as the owner spells it (`c.get`).
    callee: String,
    /// Parameters that must hold a number, or one version raises alone.
    numeric: Vec<String>,
    /// Both versions pass as many arguments under the same names.
    same_shape: bool,
    /// Functions of the owner's module that call the owner.
    callers: Vec<String>,
}

/// How a test hands the called object to the owner.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Holder {
    Parameter(String),
    /// `self.<field>`, which `<class>(...)` fills from one argument.
    Field {
        class: String,
        field: String,
        parameter: String,
        position: Option<usize>,
    },
}

/// A change that moves nothing a test asserts of the result: an argument that
/// no stand-in reads, or a store that nobody reads.
pub(in crate::analysis::language::python) enum UnreadChange {
    Argument(DeafStandIn),
    Store(UnreadStore),
}

impl UnreadChange {
    pub(in crate::analysis::language::python) fn of(
        argument: Option<DeafStandIn>,
        store: Option<UnreadStore>,
    ) -> Option<Self> {
        argument
            .map(Self::Argument)
            .or_else(|| store.map(Self::Store))
    }

    pub(in crate::analysis::language::python) fn missing_summary(&self, owner: &str) -> String {
        match self {
            Self::Argument(stand_in) => stand_in.missing_summary(owner),
            Self::Store(store) => store.missing_summary(owner),
        }
    }
}

impl DeafStandIn {
    pub(in crate::analysis::language::python) fn of(
        source: &str,
        owner: &PythonOwner,
        line: usize,
        old_line_text: Option<&str>,
    ) -> Option<Self> {
        if owner.term_facts.may_yield()
            || owner
                .decorators
                .iter()
                .any(|name| !matches!(name.as_str(), "async_def" | "staticmethod" | "classmethod"))
            // Code that reads a mock's record may show the argument.
            || ["call_args", "mock_calls", "method_calls"]
                .iter()
                .any(|record| source.contains(record))
        {
            return None;
        }
        let old_source = with_old_line(source, line, Some(old_line_text?))?;
        let (new, old) = (parse(source)?, parse(&old_source)?);
        let (body, class) = function_of(&new, source, owner)?;
        let (old_body, _) = function_of(&old, &old_source, owner)?;
        let versions = Versions {
            new: source,
            old: &old_source,
        };
        let mut read = Vec::new();
        let (calls, same_shape) = match versions.changed_call(body, old_body, &mut read) {
            Some((call, same_shape)) => (vec![call], same_shape),
            None => {
                read.clear();
                let calls = versions.calls_given_changed_local(body, old_body, &mut read)?;
                (calls, true)
            }
        };
        let is_parameter = |name: &str| {
            owner.parameters.iter().any(|p| p.name == name) && count_bindings(body, name) == 0
        };
        // `read` holds first the names that need numbers, then the names only
        // one version reads.
        let (numeric, one_sided): (Vec<_>, Vec<_>) =
            read.into_iter().partition(|(_, needs)| *needs);
        if !numeric.iter().all(|(name, _)| is_parameter(name))
            || !one_sided
                .iter()
                .all(|(name, _)| is_parameter(name) || module_binds(&new, name))
        {
            return None;
        }
        let callee = calls.first()?.clone();
        let mut held_by = None;
        let mut paths = Vec::new();
        for call in &calls {
            let mut parts = call.split('.');
            let root = parts.next()?;
            let holder = if root == "self" {
                Holder::field(class?, parts.next()?)?
            } else if is_parameter(root) || defaults_when_left_out(body, root, owner) {
                Holder::Parameter(root.to_string())
            } else {
                return None;
            };
            if *held_by.get_or_insert_with(|| holder.clone()) != holder {
                return None;
            }
            paths.push(parts.map(str::to_string).collect());
        }
        // The owner may put another function in the called place.
        let mut replaced = false;
        visit_exprs_in_statements(body, &mut |expr| {
            if let Expr::Attribute(attribute) = expr
                && !attribute.ctx.is_load()
            {
                replaced |= dotted(expr).is_none_or(|target| {
                    calls
                        .iter()
                        .any(|call| *call == target || call.starts_with(&format!("{target}.")))
                });
            }
        });
        (!replaced).then_some(Self {
            held_by: held_by?,
            paths,
            callee,
            numeric: numeric.into_iter().map(|(name, _)| name).collect(),
            same_shape,
            callers: callers_of(source, owner),
        })
    }

    /// Whether every one of the owner's `related` tests passes such a
    /// stand-in. One that does not may notice the argument, credited or not.
    pub(in crate::analysis::language::python) fn is_passed_by_all(
        &self,
        related: &[PythonRelatedCandidate<'_>],
        owner: &PythonOwner,
    ) -> bool {
        related.iter().all(|candidate| {
            // A test related by file or test name alone never runs the owner
            // unless it names it.
            (matches!(
                candidate.relation,
                PythonRelationKind::SameStem | PythonRelationKind::TestNameSimilarity
            ) && !mentions_identifier(&candidate.test.body_text, &owner.name)
                && !candidate
                    .test
                    .replacing_helpers
                    .iter()
                    .any(|helper| mentions_identifier(helper, &owner.name)))
                || self.ignored_in(candidate.test, owner).is_some()
        })
    }

    /// `Some(())` when every call of the owner in `test` gets a stand-in that
    /// ignores its arguments, and nothing else in the test may see the
    /// argument.
    fn ignored_in(&self, test: &PythonTest, owner: &PythonOwner) -> Option<()> {
        let reached_otherwise = test.replacing_helpers.iter().any(|helper| {
            mentions_identifier(helper, &owner.name)
                || self
                    .callers
                    .iter()
                    .any(|caller| mentions_identifier(helper, caller))
        }) || self
            .callers
            .iter()
            .any(|caller| mentions_identifier(&test.body_text, caller));
        if reached_otherwise {
            return None;
        }
        let (parameters, body) = parse_test_function_scope(&test.body_text)?;
        let stand_ins = StandIns {
            test,
            parameters: &parameters,
            body: &body,
            paths: &self.paths,
            same_shape: self.same_shape,
        };
        let (calls, given) = match &self.held_by {
            Holder::Parameter(name) => {
                let calls = owner_calls(test, owner, &body);
                let mut given = Vec::new();
                for call in &calls {
                    match call.argument(name)? {
                        Argument::Given(value) => given.push(value.clone()),
                        Argument::Default => return None,
                    }
                }
                (calls, given)
            }
            field @ Holder::Field { .. } => field.calls_and_arguments(&body, owner)?,
        };
        // The owner handed on as a value may be called by anyone.
        let mut named = 0_usize;
        visit_exprs_in_statements(&body, &mut |expr| {
            named += usize::from(match expr {
                Expr::Name(name) => name.id.as_str() == owner.name,
                Expr::Attribute(attribute) => attribute.attr.as_str() == owner.name,
                _ => false,
            });
        });
        if calls.is_empty() || named != calls.len() {
            return None;
        }
        TestView {
            test,
            bound: body_bound_names(&body),
            body: &body,
            calls: &calls,
        }
        .numbers_passed(owner, &self.numeric)?;
        given
            .iter()
            .all(|value| stand_ins.ignore(value, &given))
            .then_some(())
    }

    /// The missing-check text for tests that pass such a stand-in.
    pub(in crate::analysis::language::python) fn missing_summary(&self, owner: &str) -> String {
        format!(
            "A strong Python oracle reaches `{owner}`, but its test passes a stand-in for `{callee}` that gives the same answer whatever it is called with, so no assertion on the result of `{owner}` can tell the two versions apart. Add an assertion on the argument `{callee}` receives (with a mock, `assert_called_once_with(...)`).",
            callee = self.callee
        )
    }
}

impl Holder {
    /// `self.<field>` when `__init__` fills it from one of its arguments and
    /// nothing else in the class sets it.
    fn field(class: &ast::StmtClassDef, field: &str) -> Option<Self> {
        let plain_base = |base: &Expr| dotted(base).as_deref() == Some("object");
        if !class.bases.iter().all(plain_base)
            || !class.keywords.is_empty()
            || !class.decorator_list.is_empty()
            || count_bindings(&class.body, "__setattr__") > 0
            || count_bindings(&class.body, "__getattribute__") > 0
            || count_bindings(&class.body, "__new__") > 0
        {
            return None;
        }
        let mut init = None;
        for statement in &class.body {
            match statement {
                Stmt::FunctionDef(function) if function.name.as_str() == "__init__" => {
                    if init.replace(function).is_some() || !function.decorator_list.is_empty() {
                        return None;
                    }
                }
                Stmt::FunctionDef(function) if function.name.as_str() == field => return None,
                _ => {}
            }
        }
        let init = init?;
        let mut stores = 0_usize;
        visit_exprs_in_statements(&class.body, &mut |expr| {
            stores += usize::from(matches!(expr, Expr::Attribute(attribute)
                if attribute.attr.as_str() == field && !attribute.ctx.is_load()));
        });
        let value = init.body.iter().find_map(|statement| {
            let (target, value) = match statement {
                Stmt::Assign(assign) => match assign.targets.as_slice() {
                    [target] => (target, assign.value.as_ref()),
                    _ => return None,
                },
                Stmt::AnnAssign(assign) => (assign.target.as_ref(), assign.value.as_deref()?),
                _ => return None,
            };
            (dotted(target)? == format!("self.{field}")).then_some(value)
        })?;
        // `self.c = c or Client()`: a mock and a function are both true.
        let given = match value {
            Expr::BoolOp(either) if either.op == ast::BoolOp::Or => either.values.first()?,
            value => value,
        };
        let Expr::Name(given) = given else {
            return None;
        };
        let parameter = given.id.to_string();
        let places: Vec<&str> = init
            .args
            .posonlyargs
            .iter()
            .chain(&init.args.args)
            .skip(1)
            .map(|argument| argument.def.arg.as_str())
            .collect();
        let position = places.iter().position(|place| *place == parameter);
        let by_name = init
            .args
            .kwonlyargs
            .iter()
            .any(|argument| argument.def.arg.as_str() == parameter);
        (stores == 1
            // The count takes in the one store to `self.c`.
            && count_bindings(&init.body, &parameter) == usize::from(parameter == field)
            && (position.is_some() || by_name))
            .then(|| Self::Field {
                class: class.name.to_string(),
                field: field.to_string(),
                parameter,
                position,
            })
    }

    /// The owner calls of a test and what each built receiver holds in the
    /// field. `None` when a receiver is not visibly built, or may be changed.
    fn calls_and_arguments(
        &self,
        body: &[Stmt],
        owner: &PythonOwner,
    ) -> Option<(Vec<OwnerCall>, Vec<Expr>)> {
        let Self::Field {
            class,
            field,
            parameter,
            position,
        } = self
        else {
            return None;
        };
        if count_bindings(body, class) > 0 {
            return None;
        }
        let builds = |value: &Expr| -> Option<Expr> {
            let Expr::Call(call) = value else {
                return None;
            };
            if dotted(&call.func)?.rsplit('.').next()? != class
                || call
                    .args
                    .iter()
                    .any(|value| matches!(value, Expr::Starred(_)))
                || call.keywords.iter().any(|keyword| keyword.arg.is_none())
            {
                return None;
            }
            position
                .and_then(|at| call.args.get(at))
                .or_else(|| {
                    call.keywords
                        .iter()
                        .find(|keyword| keyword.arg.as_deref() == Some(parameter))
                        .map(|keyword| &keyword.value)
                })
                .cloned()
        };
        let mut calls = Vec::new();
        let mut given = Vec::new();
        let mut clear = true;
        let mut receivers: Vec<String> = Vec::new();
        visit_exprs_in_statements(body, &mut |expr| match expr {
            Expr::Attribute(attribute) if !attribute.ctx.is_load() => {
                clear &= attribute.attr.as_str() != field;
            }
            Expr::Call(call) => {
                let Expr::Attribute(method) = call.func.as_ref() else {
                    return;
                };
                if method.attr.as_str() != owner.name {
                    return;
                }
                let built = match method.value.as_ref() {
                    Expr::Name(local) => {
                        receivers.push(local.id.to_string());
                        assigned_once(body, local.id.as_str()).and_then(builds)
                    }
                    value => builds(value),
                };
                clear &= built.is_some();
                given.extend(built);
                calls.push(OwnerCall {
                    range: call.range(),
                    arguments: bind_arguments(call, owner),
                });
            }
            _ => {}
        });
        // A receiver used as more than `name.attribute` may be called, or
        // given another field, by whatever takes it. One whose field is read
        // may show what the stand-in was given.
        let mut whole = 0_usize;
        let mut read_from = 0_usize;
        let is_receiver = |expr: &Expr| {
            matches!(expr, Expr::Name(name)
                if name.ctx.is_load() && receivers.iter().any(|other| other == name.id.as_str()))
        };
        visit_exprs_in_statements(body, &mut |expr| {
            whole += usize::from(is_receiver(expr));
            if let Expr::Attribute(attribute) = expr {
                read_from +=
                    usize::from(attribute.attr.as_str() != field && is_receiver(&attribute.value));
            }
        });
        (clear && whole == read_from).then_some((calls, given))
    }
}

/// Whether the owner's one store to its parameter `name` is a default taken
/// when no object was given: `c = c or DEFAULT`, `if c is None: c = DEFAULT`.
/// What a test passes is true ([`stand_in`]) and stays.
fn defaults_when_left_out(body: &[Stmt], name: &str, owner: &PythonOwner) -> bool {
    let is_name = |expr: &Expr| matches!(expr, Expr::Name(other) if other.id.as_str() == name);
    let left_out = |test: &Expr| match test {
        Expr::UnaryOp(unary) => unary.op == ast::UnaryOp::Not && is_name(&unary.operand),
        Expr::Compare(compare) => {
            is_name(&compare.left)
                && compare.ops == [ast::CmpOp::Is]
                && matches!(compare.comparators.as_slice(),
                    [Expr::Constant(none)] if none.value == ast::Constant::None)
        }
        _ => false,
    };
    let stores = |statement: &Stmt| {
        matches!(statement, Stmt::Assign(assign)
            if matches!(assign.targets.as_slice(), [target] if is_name(target)))
    };
    owner.parameters.iter().any(|p| p.name == name)
        && count_bindings(body, name) == 1
        && body.iter().any(|statement| match statement {
            Stmt::Assign(assign) if stores(statement) => match assign.value.as_ref() {
                Expr::BoolOp(either) => {
                    either.op == ast::BoolOp::Or && either.values.first().is_some_and(is_name)
                }
                Expr::IfExp(choice) => left_out(&choice.test) && is_name(&choice.orelse),
                _ => false,
            },
            Stmt::If(branch) => left_out(&branch.test) && branch.body.iter().any(stores),
            _ => false,
        })
}

/// The two versions of the owner's file, which differ on one line.
struct Versions<'a> {
    new: &'a str,
    old: &'a str,
}

/// A name the arguments read, and whether it has to hold a number.
type Read = (String, bool);

impl Versions<'_> {
    fn text(source: &str, range: TextRange) -> Option<&str> {
        source.get(usize::from(range.start())..usize::from(range.end()))
    }

    /// Whether the files are the same outside `new` and `old`.
    fn same_around(&self, new: TextRange, old: TextRange) -> bool {
        self.new.get(..usize::from(new.start())) == self.old.get(..usize::from(old.start()))
            && self.new.get(usize::from(new.end())..).map(str::trim_end)
                == self.old.get(usize::from(old.end())..).map(str::trim_end)
    }

    /// The callee of the innermost call whose arguments hold the whole change,
    /// and whether both versions pass as many under the same names.
    fn changed_call(
        &self,
        new: &[Stmt],
        old: &[Stmt],
        read: &mut Vec<Read>,
    ) -> Option<(String, bool)> {
        let calls = |body: &[Stmt]| {
            let mut calls = Vec::new();
            visit_exprs_in_statements(body, &mut |expr| {
                if let Expr::Call(call) = expr {
                    calls.push(call.clone());
                }
            });
            calls
        };
        let before = calls(old);
        let mut pairs: Vec<_> = calls(new)
            .into_iter()
            .filter_map(|call| {
                let other = before.iter().find(|other| {
                    other.func.range() == call.func.range()
                        && Self::text(self.old, other.func.range())
                            == Self::text(self.new, call.func.range())
                        && self.same_around(call.range(), other.range())
                })?;
                Some((call, other))
            })
            .collect();
        pairs.sort_by_key(|(call, _)| call.range().len());
        let (call, other) = pairs.first()?;
        let same_shape = self.arguments_raise_alike(call, other, read)?;
        Some((dotted(&call.func)?, same_shape))
    }

    /// Whether both calls pass as many arguments under the same names; `None`
    /// when evaluating the arguments may raise on one version alone.
    fn arguments_raise_alike(
        &self,
        new: &ast::ExprCall,
        old: &ast::ExprCall,
        read: &mut Vec<Read>,
    ) -> Option<bool> {
        for (value, before) in new.args.iter().zip(&old.args) {
            self.values_raise_alike(value, before, read)?;
        }
        let mut same_shape = new.args.len() == old.args.len();
        let mut alone: Vec<&Expr> = new.args.iter().skip(old.args.len()).collect();
        alone.extend(old.args.iter().skip(new.args.len()));
        let named = |call: &ast::ExprCall, name: &ast::Identifier| {
            call.keywords
                .iter()
                .position(|other| other.arg.as_ref() == Some(name))
        };
        for (one, other, is_new) in [(new, old, true), (old, new, false)] {
            for keyword in &one.keywords {
                let name = keyword.arg.as_ref()?;
                match named(other, name).and_then(|at| other.keywords.get(at)) {
                    Some(before) if is_new => {
                        self.values_raise_alike(&keyword.value, &before.value, read)?;
                    }
                    Some(_) => {}
                    None => {
                        same_shape = false;
                        alone.push(&keyword.value);
                    }
                }
            }
        }
        // An argument of one version only may not raise at all.
        for value in alone {
            let nothing = Expr::Constant(ast::ExprConstant {
                range: value.range(),
                value: ast::Constant::None,
                kind: None,
            });
            Self::read_alike(value, &nothing, read)?;
        }
        Some(same_shape)
    }

    fn values_raise_alike(&self, new: &Expr, old: &Expr, read: &mut Vec<Read>) -> Option<()> {
        if Self::text(self.new, new.range())? == Self::text(self.old, old.range())? {
            return Some(());
        }
        Self::read_alike(new, old, read)
    }

    /// `Some(())` when both values raise on the same inputs, once the names
    /// added to `read` hold what it says.
    fn read_alike(new: &Expr, old: &Expr, read: &mut Vec<Read>) -> Option<()> {
        let numeric = expressions_raise_alike(old, new)?;
        read.extend(numeric.into_iter().map(|name| (name, true)));
        let names = |expr: &Expr| {
            let mut names = Vec::new();
            names_in(expr, &mut names);
            names
        };
        let (new, old) = (names(new), names(old));
        for (names, others) in [(&new, &old), (&old, &new)] {
            read.extend(
                names
                    .iter()
                    .filter(|name| !others.contains(name))
                    .map(|name| (name.clone(), false)),
            );
        }
        Some(())
    }

    /// The calls that take a local whose value is the whole change
    /// (`key = x + 1`, then `c.get(key)`), when nothing else reads it.
    fn calls_given_changed_local(
        &self,
        new: &[Stmt],
        old: &[Stmt],
        read: &mut Vec<Read>,
    ) -> Option<Vec<String>> {
        let stores = |body: &[Stmt]| {
            let mut stores = Vec::new();
            visit_statements(body, &mut |statement| {
                if let Stmt::Assign(assign) = statement
                    && let [Expr::Name(target)] = assign.targets.as_slice()
                {
                    stores.push((target.clone(), assign.value.as_ref().clone()));
                }
            });
            stores
        };
        let before = stores(old);
        let (name, value, old_value) = stores(new).into_iter().find_map(|(target, value)| {
            before.iter().find_map(|(other, old_value)| {
                (target.range() == other.range()
                    && target.id == other.id
                    && self.same_around(value.range(), old_value.range()))
                .then(|| (target.id.to_string(), value.clone(), old_value.clone()))
            })
        })?;
        self.values_raise_alike(&value, &old_value, read)?;
        let is_it = |expr: &Expr| matches!(expr, Expr::Name(other) if other.id.as_str() == name);
        let mut reads = 0_usize;
        let mut passed = 0_usize;
        let mut hidden = false;
        let mut callees: Vec<Option<String>> = Vec::new();
        visit_exprs_in_statements(new, &mut |expr| match expr {
            Expr::Name(other) => {
                reads += usize::from(is_it(expr) && other.ctx.is_load());
                hidden |= matches!(other.id.as_str(), "locals" | "vars" | "eval" | "exec");
            }
            Expr::Call(call) => {
                let taken = call.args.iter().filter(|value| is_it(value)).count()
                    + call
                        .keywords
                        .iter()
                        .filter(|keyword| is_it(&keyword.value))
                        .count();
                if taken > 0 {
                    passed += taken;
                    callees.push(dotted(&call.func));
                }
            }
            _ => {}
        });
        (count_bindings(new, &name) == 1 && !hidden && reads == passed).then_some(())?;
        let callees: Option<Vec<String>> = callees.into_iter().collect();
        callees.filter(|callees| !callees.is_empty())
    }
}

/// The value of the one statement of `body` that binds `name`.
fn assigned_once<'a>(body: &'a [Stmt], name: &str) -> Option<&'a Expr> {
    if count_bindings(body, name) != 1 {
        return None;
    }
    body.iter().find_map(|statement| match statement {
        Stmt::Assign(assign) => match assign.targets.as_slice() {
            [Expr::Name(target)] if target.id.as_str() == name => Some(assign.value.as_ref()),
            _ => None,
        },
        // `with pytest.raises(...)` and the like around the whole test.
        Stmt::With(with) => assigned_once(&with.body, name),
        _ => None,
    })
}

/// Whether a plain statement at the top of the module binds `name`.
fn module_binds(module: &[Stmt], name: &str) -> bool {
    module.iter().any(|statement| {
        matches!(
            statement,
            Stmt::Assign(_) | Stmt::AnnAssign(_) | Stmt::Import(_)
        ) && count_bindings(std::slice::from_ref(statement), name) > 0
    })
}

fn parse(source: &str) -> Option<Vec<Stmt>> {
    match parse_module_result(Path::new("<stand-in>"), source) {
        Ok(Mod::Module(module)) => Some(module.body),
        _ => None,
    }
}

/// The owner's body, and its class when it is a method.
fn function_of<'a>(
    module: &'a [Stmt],
    source: &str,
    owner: &PythonOwner,
) -> Option<(&'a [Stmt], Option<&'a ast::StmtClassDef>)> {
    let text = SourceText::new(source);
    let body_of = |statement: &'a Stmt| {
        let (name, range, body) = match statement {
            Stmt::FunctionDef(function) => (&function.name, function.range, &function.body),
            Stmt::AsyncFunctionDef(function) => (&function.name, function.range, &function.body),
            _ => return None,
        };
        (name.as_str() == owner.name && line_for_range_start(&text, range) == owner.start_line)
            .then_some(body.as_slice())
    };
    module.iter().find_map(|statement| match statement {
        Stmt::ClassDef(class) => class
            .body
            .iter()
            .find_map(body_of)
            .map(|body| (body, Some(class))),
        statement => body_of(statement).map(|body| (body, None)),
    })
}

#[cfg(test)]
mod called_tests;
#[cfg(test)]
mod class_tests;
#[cfg(test)]
mod form_tests;
#[cfg(test)]
mod module_tests;
#[cfg(test)]
mod tests;

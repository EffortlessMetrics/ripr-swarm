//! A changed store the owner's result cannot carry (#17962).
//!
//! `def put(d, n): d["a"] = n + 1; return n` changes what `put` leaves in
//! `d`, never what it returns, so `assert put({}, 3) == 3` passes on both
//! versions. This module reads such a store from the owner's source
//! ([`UnreadStore::of`]) and answers, per test, whether that test may see it
//! some other way ([`UnreadStore::may_be_read_by`]). A test that may see it
//! keeps the credit it had.
//!
//! The store is one plain statement of the owner's body, or of an `if`, `try`
//! or `with` block in it, on one line, whose old line stored to the same target
//! (or to another string key of the same dict), into:
//!
//! - an item or attribute of a parameter (`d["a"]`, `d.a`, `d["a"]["b"]`);
//! - an item or attribute of a module-level object, or a name the owner
//!   declares `global`;
//! - a plain local that nothing after the store mentions, except a
//!   `print(...)` whose text no result can carry (`stream_write`).
//!
//! A parameter the owner first gives an empty default (`d = d or {}`, `if d is
//! None: d = {}`) still counts as the parameter: an object the owner builds
//! itself is one no test holds.
//!
//! Neither value may run code, and the edit may not make the statement raise
//! on one version only: an operator that only one version applies needs
//! numbers, which each test must pass (`n` to `n + 1` under `put({}, "x")`
//! raises on the new code, so that test does notice it).
//!
//! `d["a"] += n` changes the held object in place when that object defines
//! `__iadd__` (an array, a list), and then every other name of the object sees
//! the change. An augmented store is read only when the value it adds to is a
//! number on every call: one the owner assigned itself, or one the test wrote
//! into the object it hands over.
//!
//! The owner may read another slot of the same object (`p.n = 2; return p.x`)
//! when the object is plain (`sibling_slot`).
//!
//! The reading holds only when no test can see the store
//! ([`UnreadStore::unseen_by`]). A dict, list or plain namespace the test
//! builds for the call is followed by name; for any other object nothing
//! after the call may run code or name more than plain values, and the
//! object's class must be one whose body shows no setter. A test that names a
//! same-module caller of the owner may see the store through it. Every
//! unknown keeps the existing credit.

use super::effect_alignment::owner_call_names_by_class;
use super::module_constants::{
    body_bound_names, visit_exprs_in_statements, visit_statements, walk_expr,
};
use super::related_tests::{PythonRelatedCandidate, PythonRelationKind};
use super::sink_alignment::parse_test_function_scope;
use super::{PythonOwner, PythonTest};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, Constant, Expr, Mod, Operator, Ranged, Stmt};
use rustpython_parser::text_size::TextRange;
use std::collections::{HashMap, HashSet};
use std::path::Path;

mod sibling_slot;

use sibling_slot::Slot;

/// Where the changed statement stores its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Root {
    Parameter,
    Module,
    Local,
}

/// A changed store that no value the owner returns can carry.
#[derive(Clone, Debug)]
pub(super) struct UnreadStore {
    root: Root,
    name: String,
    /// The store's target as written (`d["a"]`).
    target: String,
    /// The top-level string keys the two versions store under; empty when
    /// the store is not under a string key.
    keys: Vec<String>,
    /// For an augmented store (`d["a"] += n`), the steps to the value it adds
    /// to, which must be a number in the object each call hands over.
    added_to: Option<Vec<Step>>,
    /// The attribute written directly on the root (`d.a`).
    attribute: Option<String>,
    /// The store goes through an object the root holds (`d["a"]["b"]`).
    nested: bool,
    /// Parameters an operator of only one version reads; each must be a
    /// number in every call, or one version raises.
    numeric: Vec<String>,
    /// The rest of the owner's body runs no code and names only its own
    /// parameters and locals, so no other route leads back to the object.
    isolated: bool,
    /// The owner gives the parameter an empty default before the store.
    defaulted: bool,
    /// The local is read only by `print(...)` statements, so a test that
    /// reads the output may see it.
    printed: bool,
    /// The owner reads the object before storing into it, so a second call
    /// on the same object returns what the first one stored.
    read_before: bool,
    /// Functions of the owner's module that call the owner, directly or
    /// through one another. A test of one may see the store through it.
    callers: Vec<String>,
    /// The plain classes of the owner's module.
    classes: Vec<ModuleClass>,
    /// Other attributes of the same object the owner reads (`p.x` beside a
    /// store to `p.n`).
    read_beside: Vec<String>,
    /// The owner reads another attribute or key of the same object.
    reads_beside: bool,
}

/// A class of the owner's module, as far as a store to its object needs it.
#[derive(Clone, Debug)]
struct ModuleClass {
    name: String,
    /// Attributes whose store runs code.
    intercepted: Vec<String>,
    /// Attributes whose read may show another attribute.
    leads_back: Vec<String>,
}

impl UnreadStore {
    /// The unread store on the changed `line` (1-based) of `owner`, or
    /// `None` when the line is another statement or its value may reach the
    /// owner's result.
    pub(super) fn of(
        source: &str,
        owner: &PythonOwner,
        line: usize,
        line_text: &str,
        old_line_text: Option<&str>,
    ) -> Option<Self> {
        let old = old_line_text?;
        if !line_text.contains('=')
            || !old.contains('=')
            || owner.start_line == 0
            || line <= owner.start_line
            || line > owner.end_line
            || owner.term_facts.may_yield()
            || !matches!(
                owner.owner_kind,
                Some(OwnerKind::Function | OwnerKind::Method | OwnerKind::ClassMethod)
            )
            || owner
                .decorators
                .iter()
                .any(|name| !matches!(name.as_str(), "async_def" | "staticmethod" | "classmethod"))
        {
            return None;
        }
        let new_store = Store::parse(line_text)?;
        let old_store = Store::parse(old)?;
        let span = source
            .lines()
            .skip(owner.start_line - 1)
            .take(owner.end_line - owner.start_line + 1)
            .collect::<Vec<_>>()
            .join("\n");
        // `if 1:` keeps a method's indentation valid; either form adds one
        // line.
        let head = if span.starts_with(char::is_whitespace) {
            "if 1:"
        } else {
            ""
        };
        let wrapped = format!("{head}\n{span}");
        let body = owner_body(&wrapped)?;
        // `wrapped` has one line before the owner's first.
        let text = super::source_utils::SourceText::new(&wrapped);
        let line_of = |offset: usize| owner.start_line + text.line_for_offset(offset) - 2;
        let changed = statement_run_once(&body, &|statement| {
            line_of(usize::from(statement.range().start())) == line
                && line_of(usize::from(statement.range().end())) == line
        })?;
        if !matches!(
            changed,
            Stmt::Assign(_) | Stmt::AugAssign(_) | Stmt::AnnAssign(_)
        ) {
            return None;
        }
        let changed = changed.range();
        let (name, steps) = new_store.path()?;
        let (old_name, old_steps) = old_store.path()?;
        if name != old_name || matches!(name.as_str(), "self" | "cls") {
            return None;
        }
        let keys: Vec<String> = [&steps, &old_steps]
            .into_iter()
            .filter_map(|steps| match steps.first() {
                Some(Step::Key(key)) => Some(key.clone()),
                _ => None,
            })
            .collect();
        let same_target = steps == old_steps;
        // Another key of a dict: only a plain store straight into it, which
        // raises for neither key.
        let moved_key = matches!(
            (&steps[..], &old_steps[..]),
            ([Step::Key(_)], [Step::Key(_)])
        ) && new_store.operator.is_none();
        if new_store.operator != old_store.operator || !(same_target || moved_key) {
            return None;
        }
        let bound = body_bound_names(&body)?;
        let is_bound = |name: &str| bound.iter().any(|other| other == name);
        let is_parameter = |name: &str| owner.parameters.iter().any(|p| p.name == name);
        let mut numeric = values_raise_alike(
            &old_store,
            &new_store,
            matches!(steps.last(), Some(Step::Slice(_))),
        )?;
        if numeric
            .iter()
            .any(|name| !is_parameter(name) || is_bound(name))
        {
            return None;
        }
        let mut globals = Vec::new();
        let mut opaque = false;
        visit_statements(&body, &mut |statement| match statement {
            Stmt::Global(stmt) => globals.extend(stmt.names.iter().map(ToString::to_string)),
            // An enclosing function may read a `nonlocal` name.
            Stmt::Nonlocal(_) | Stmt::Delete(_) => opaque = true,
            _ => {}
        });
        // A name only one version reads must be bound whenever the line runs.
        let other_names = |store: &Store, other: &Store| {
            let mut read = Vec::new();
            names_in(&store.value, &mut read);
            let mut shared = Vec::new();
            names_in(&other.value, &mut shared);
            read.iter()
                .any(|name| !shared.contains(name) && !is_parameter(name))
        };
        if opaque || other_names(&new_store, &old_store) || other_names(&old_store, &new_store) {
            return None;
        }
        let declared_global = globals.contains(&name);
        let default = default_statement(&body, &name, changed)
            .filter(|_| bound.iter().filter(|other| **other == name).count() == 1);
        let root = if steps.is_empty() {
            if declared_global {
                Root::Module
            } else {
                Root::Local
            }
        } else if is_parameter(&name) && (default.is_some() || !is_bound(&name)) {
            Root::Parameter
        } else if !is_parameter(&name) && !is_bound(&name) {
            Root::Module
        } else {
            return None;
        };
        let augmented = new_store.operator.is_some();
        match root {
            Root::Module => {
                if owner.owner_kind != Some(OwnerKind::Function) || names_elsewhere(source, &name) {
                    return None;
                }
                let value = module_plain_object(source, &name, declared_global, owner)?;
                if augmented && !slot_is_number(&value, &steps) {
                    return None;
                }
            }
            Root::Local if augmented => {
                let bindings = bound.iter().filter(|other| **other == name).count();
                if is_parameter(&name) && bindings == 1 {
                    // Only the changed line rebinds the parameter.
                    numeric.push(name.clone());
                } else if is_parameter(&name)
                    || bindings < 2
                    || number_assignments(&body, &name) + 1 != bindings
                {
                    return None;
                }
            }
            Root::Local | Root::Parameter => {}
        }
        let printed = if root == Root::Local {
            printing_statements(&body, &name, changed)
                .into_iter()
                .filter(|statement| {
                    let line = line_of(usize::from(statement.start()));
                    super::stream_write::prints_unread(source, owner, |from, to| {
                        from == line && to == line
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        // Printing a value runs its `__str__`, so where the versions print
        // different values each name in them has to hold a number.
        if !printed.is_empty() && shape(&old_store.value, false) != shape(&new_store.value, false) {
            names_in(&old_store.value, &mut numeric);
            names_in(&new_store.value, &mut numeric);
            if numeric
                .iter()
                .any(|name| !is_parameter(name) || is_bound(name))
            {
                return None;
            }
        }
        let rest = Rest {
            set_aside: printed.iter().copied().chain(default).collect(),
            body: &body,
            changed,
            name: &name,
            single_item: matches!(steps[..], [Step::Key(_) | Step::Index(_)]),
            same_length: same_target && !matches!(steps.last(), Some(Step::Slice(_))),
            slot: Slot::of(&steps, &keys).filter(|_| root == Root::Parameter),
        };
        let read_before = rest.reads_around_store(root, source)?;
        let isolated = rest.isolated(root, owner, &bound);
        let reads_beside = rest.reads_beside_store();
        if !isolated && (root == Root::Module || reads_beside)
            || root == Root::Module && read_before
        {
            return None;
        }
        Some(Self {
            root,
            name: name.clone(),
            target: new_store.target_text(line_text),
            keys,
            added_to: augmented.then(|| steps.clone()),
            attribute: match steps.first() {
                Some(Step::Attribute(attribute)) => Some(attribute.clone()),
                _ => None,
            },
            nested: steps.len() > 1,
            numeric,
            isolated,
            defaulted: default.is_some(),
            printed: !printed.is_empty(),
            read_before,
            callers: callers_of(source, owner),
            classes: module_classes(source),
            read_beside: rest
                .slot
                .as_ref()
                .map(|slot| slot.attributes_beside(&body, &name))
                .unwrap_or_default(),
            reads_beside,
        })
    }

    /// The missing-check text for a test whose result assertion this store
    /// leaves unchanged.
    pub(super) fn missing_summary(&self, owner: &str) -> String {
        match self.root {
            Root::Local if self.printed => format!(
                "A strong Python oracle reaches `{owner}`, but `{owner}` only prints the changed value of `{}`, so no assertion on its result can tell the two versions apart. Add an assertion on the captured output (`capsys.readouterr().out`).",
                self.target
            ),
            Root::Local => format!(
                "A strong Python oracle reaches `{owner}`, but `{owner}` never reads the changed value of `{}`, so no assertion on its output can tell the two versions apart. Check whether the changed line still does anything, and remove it if not.",
                self.target
            ),
            Root::Parameter | Root::Module => format!(
                "A strong Python oracle reaches `{owner}`, but the changed value is stored in `{}`, which the result of `{owner}` does not carry, so no assertion on that result can tell the two versions apart. Add an assertion that reads `{}` after the call.",
                self.target, self.target
            ),
        }
    }

    /// Whether no test can see the store: none of the owner's `related`
    /// tests, and none of `tests` through a caller of the owner or through
    /// the module object's own name.
    pub(super) fn unseen_by(
        &self,
        related: &[PythonRelatedCandidate<'_>],
        tests: &[PythonTest],
        owner: &PythonOwner,
        source: &str,
    ) -> bool {
        if self.printed
            && !super::print_readers::no_test_reads_output(source, owner, related, tests, true)
        {
            return false;
        }
        let mentions = super::module_constants::mentions_identifier;
        // In the test's own body or in a same-file helper it calls.
        let names = |test: &PythonTest, name: &str| {
            mentions(&test.body_text, name)
                || test
                    .replacing_helpers
                    .iter()
                    .any(|helper| mentions(helper, name))
        };
        // Nothing reads an unused local, whoever calls the owner.
        let elsewhere = self.root != Root::Local
            && tests.iter().any(|test| {
                // A helper that calls the owner may read the object itself.
                test.replacing_helpers
                    .iter()
                    .any(|helper| mentions(helper, &owner.name))
                    || self.callers.iter().any(|caller| names(test, caller))
                    || (self.root == Root::Module && names(test, &self.name))
            });
        !elsewhere
            && related.iter().all(|candidate| {
                // A test related by file or test name alone never runs the
                // owner unless it names it.
                (matches!(
                    candidate.relation,
                    PythonRelationKind::SameStem | PythonRelationKind::TestNameSimilarity
                ) && !names(candidate.test, &owner.name))
                    || !self.may_be_read_by(candidate.test, owner)
            })
    }

    /// Whether `test` may tell the two stored values apart some way other
    /// than the result of its owner calls. Unknown reads `true`.
    fn may_be_read_by(&self, test: &PythonTest, owner: &PythonOwner) -> bool {
        self.unread_in(test, owner).is_none()
    }

    /// `Some(())` when nothing in `test` can see the store.
    fn unread_in(&self, test: &PythonTest, owner: &PythonOwner) -> Option<()> {
        let (_, body) = parse_test_function_scope(&test.body_text)?;
        let calls = owner_calls(test, owner, &body);
        if calls.is_empty() {
            return None;
        }
        let view = TestView {
            test,
            bound: body_bound_names(&body),
            body: &body,
            calls: &calls,
        };
        view.numbers_passed(owner, &self.numeric)?;
        match self.root {
            Root::Local => Some(()),
            Root::Module => {
                // Any spelling of the name, a patch target string included.
                let runs_inert_fixtures = test.fixtures.iter().all(|fixture| {
                    super::effect_alignment::NON_CAPTURING_FIXTURES.contains(&fixture.as_str())
                        || test.takes_parametrize_value(fixture)
                });
                let setup_may_read = setup_may_read(test, owner);
                (runs_inert_fixtures
                    && !setup_may_read
                    && !super::module_constants::mentions_identifier(&test.body_text, &self.name)
                    && calls
                        .iter()
                        .all(|call| view.nothing_reads_after(call, None)))
                .then_some(())
            }
            Root::Parameter => calls
                .iter()
                .all(|call| self.argument_unread(call, &view, owner))
                .then_some(()),
        }
    }

    /// Whether the object `call` hands over for the stored-into parameter is
    /// read by nothing else in the test.
    fn argument_unread(&self, call: &OwnerCall, view: &TestView<'_>, owner: &PythonOwner) -> bool {
        let is_none = |value: &Expr| matches!(value, Expr::Constant(constant) if matches!(constant.value, Constant::None));
        // The owner builds the object itself, and an empty one holds no
        // number to add to.
        let fresh = self.defaulted && self.added_to.is_none();
        let argument = match call.argument(&self.name) {
            Some(Argument::Given(argument)) if fresh && is_none(argument) => return true,
            Some(Argument::Given(argument)) => argument,
            Some(Argument::Default) => {
                return fresh && default_of(owner, &self.name).is_some_and(|value| is_none(&value));
            }
            None => return false,
        };
        if let Some(steps) = &self.added_to {
            let handed_over = match argument {
                Expr::Name(name) => view.single_binding(name.id.as_str()),
                other => Some(other),
            };
            if !handed_over.is_some_and(|value| slot_is_number(value, steps)) {
                return false;
            }
        }
        if self.builds_unshared(argument) {
            return true;
        }
        let local = match argument {
            Expr::Name(name) => Some(name.id.as_str()),
            _ => None,
        };
        if self.read_before && !view.passed_once(argument, call) {
            return false;
        }
        if let Some(local) = local
            && let Some(value) = view.single_binding(local)
            && self.builds_unshared(value)
            && self.only_other_parts_read(local, value, view)
        {
            return true;
        }
        // An object this test did not visibly build may be shared: nothing
        // after the call may run code or read it. Its slot may no longer hold
        // the number it was built with, either.
        if self.added_to.is_some() {
            return false;
        }
        let own = match argument {
            Expr::Name(name) => {
                let name = name.id.as_str();
                view.single_binding(name).is_some() || view.literal_on_every_row(name)
            }
            Expr::Call(construction) => {
                construction.args.iter().all(is_plain_literal)
                    && construction
                        .keywords
                        .iter()
                        .all(|keyword| is_plain_literal(&keyword.value))
                    && dotted(&construction.func).is_some()
            }
            _ => false,
        };
        // `d["b"] = d` before the call puts the object into its own slot.
        own && self.isolated
            && !(self.reads_beside && local.is_some_and(|local| view.named_beside_calls(local)))
            && !self.runs_code_on_store(argument, view, owner)
            && view.nothing_reads_after(call, local)
    }

    /// Whether an expression builds a new builtin container or plain
    /// namespace that nothing else holds.
    fn builds_unshared(&self, value: &Expr) -> bool {
        // A store through a held object changes that object, so its parts
        // must be literals too; otherwise only the outer object changes.
        let part = |expr: &Expr| {
            if self.nested {
                is_plain_literal(expr)
            } else {
                let mut plain = true;
                walk_expr(expr, &mut |inner| {
                    plain &= !matches!(inner, Expr::NamedExpr(_));
                });
                plain
            }
        };
        match value {
            Expr::Dict(dict) => {
                dict.keys.iter().all(Option::is_some) && dict.values.iter().all(part)
            }
            Expr::List(list) => list.elts.iter().all(part),
            Expr::Call(call) => {
                matches!(
                    dotted(&call.func).as_deref(),
                    Some(
                        "dict"
                            | "list"
                            | "SimpleNamespace"
                            | "types.SimpleNamespace"
                            | "Mock"
                            | "MagicMock"
                            | "mock.Mock"
                            | "mock.MagicMock"
                    )
                ) && call.args.iter().all(is_plain_literal)
                    && call
                        .keywords
                        .iter()
                        .all(|keyword| keyword.arg.is_some() && is_plain_literal(&keyword.value))
            }
            _ => false,
        }
    }

    /// Whether every mention of `local` in the test hands it to the owner or
    /// reads a part the store does not touch (`d["b"]` for a store under
    /// `"a"`, `o.b` for a store to `o.a` on a plain namespace).
    fn only_other_parts_read(&self, local: &str, value: &Expr, view: &TestView<'_>) -> bool {
        let namespace = matches!(value, Expr::Call(call)
            if dotted(&call.func).is_some_and(|name| name.ends_with("SimpleNamespace")));
        let mut other = Vec::new();
        for call in view.calls {
            if let Some(Argument::Given(argument)) = call.argument(&self.name) {
                other.push(argument.range());
            }
        }
        let mut mentions = Vec::new();
        visit_exprs_in_statements(view.body, &mut |expr| match expr {
            Expr::Name(name) if name.id.as_str() == local && !name.ctx.is_store() => {
                mentions.push(name.range());
            }
            Expr::Subscript(subscript) => {
                if let Expr::Constant(key) = subscript.slice.as_ref()
                    && let Constant::Str(key) = &key.value
                    && !self.keys.is_empty()
                    && !self.keys.contains(key)
                {
                    other.push(subscript.value.range());
                }
            }
            Expr::Attribute(attribute)
                if namespace
                    && self
                        .attribute
                        .as_deref()
                        .is_some_and(|stored| stored != attribute.attr.as_str())
                    && !attribute.attr.starts_with("__") =>
            {
                other.push(attribute.value.range());
            }
            _ => {}
        });
        mentions.iter().all(|mention| other.contains(mention))
    }

    /// Whether storing on the object `argument` builds may run code of its
    /// class (a property setter, `__setattr__`, `__setitem__`), or an attribute
    /// the owner reads beside it may show the stored one.
    fn runs_code_on_store(
        &self,
        argument: &Expr,
        view: &TestView<'_>,
        owner: &PythonOwner,
    ) -> bool {
        let built = match argument {
            Expr::Name(name) => view.single_binding(name.id.as_str()),
            other => Some(other),
        };
        let Some(built) = built else {
            // A parametrize literal.
            return false;
        };
        let Expr::Call(call) = built else {
            return !is_plain_literal(built);
        };
        let Some(class) = dotted(&call.func) else {
            return true;
        };
        // Only the owner module's own classes are read for what an attribute
        // leads to.
        let leads_back = |class: &ModuleClass| {
            self.read_beside.iter().any(|read| {
                class
                    .leads_back
                    .iter()
                    .chain(&class.intercepted)
                    .any(|name| name == "*" || name == read)
            })
        };
        if !self.read_beside.is_empty() && sibling_slot::is_rewritten(view.body, &class) {
            return true;
        }
        let intercepts = |attributes: &[String]| {
            attributes
                .iter()
                .any(|name| name == "*" || self.attribute.as_deref() == Some(name))
        };
        let known = view
            .test
            .module_classes
            .iter()
            .find(|known| known.name == class)
            .map(|known| !self.read_beside.is_empty() || intercepts(&known.intercepted))
            .or_else(|| {
                // The owner module's class only when the test takes the name
                // from that module.
                view.test
                    .imports
                    .iter()
                    .any(|import| {
                        (import.imported == "*" || import.imported == class)
                            && super::related_tests::import_source_module_matches_owner(
                                import,
                                owner,
                                &view.test.file,
                            )
                    })
                    .then_some(&self.classes)?
                    .iter()
                    .find(|known| known.name == class)
                    .map(|known| leads_back(known) || intercepts(&known.intercepted))
            });
        // A class whose body is not read here may run code.
        known.unwrap_or(true)
    }
}

/// Whether code outside the test may run around it. A star import of the
/// owner's own module counts as setup only for the fixtures it might bring.
pub(super) fn setup_may_read(test: &PythonTest, owner: &PythonOwner) -> bool {
    test.constant_rebinding.setup_reach
        && !test.imports.iter().any(|import| {
            import.imported == "*"
                && super::related_tests::import_source_module_matches_owner(
                    import, owner, &test.file,
                )
        })
}

/// One step from the stored-into name to the stored slot.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    /// `["key"]`.
    Key(String),
    /// Any other index the reader can follow, as rendered.
    Index(String),
    /// `[a:b]`, as rendered.
    Slice(String),
    /// `.attribute`.
    Attribute(String),
}

/// One assignment statement: target, optional augmenting operator, value.
struct Store {
    target: Expr,
    operator: Option<Operator>,
    value: Expr,
}

impl Store {
    fn parse(line: &str) -> Option<Self> {
        let Ok(Mod::Module(module)) =
            super::source_facts::parse_module_result(Path::new("<store>"), line.trim())
        else {
            return None;
        };
        let mut statements = module.body.into_iter();
        let (Some(statement), None) = (statements.next(), statements.next()) else {
            return None;
        };
        match statement {
            Stmt::Assign(mut stmt) if stmt.targets.len() == 1 => Some(Self {
                target: stmt.targets.pop()?,
                operator: None,
                value: *stmt.value,
            }),
            Stmt::AugAssign(stmt) => Some(Self {
                target: *stmt.target,
                operator: Some(stmt.op),
                value: *stmt.value,
            }),
            Stmt::AnnAssign(stmt) => Some(Self {
                target: *stmt.target,
                operator: None,
                value: *stmt.value?,
            }),
            _ => None,
        }
    }

    /// The name the target starts from and the steps to the stored slot.
    fn path(&self) -> Option<(String, Vec<Step>)> {
        let mut steps = Vec::new();
        let mut node = &self.target;
        loop {
            match node {
                Expr::Name(name) => {
                    steps.reverse();
                    return Some((name.id.to_string(), steps));
                }
                Expr::Attribute(attribute) => {
                    if attribute.attr.starts_with("__") {
                        return None;
                    }
                    steps.push(Step::Attribute(attribute.attr.to_string()));
                    node = &attribute.value;
                }
                Expr::Subscript(subscript) => {
                    steps.push(match subscript.slice.as_ref() {
                        Expr::Constant(ast::ExprConstant {
                            value: Constant::Str(key),
                            ..
                        }) => Step::Key(key.clone()),
                        slice @ Expr::Slice(_) => Step::Slice(shape(slice, true)?),
                        index => Step::Index(shape(index, true)?),
                    });
                    node = &subscript.value;
                }
                _ => return None,
            }
        }
    }

    fn target_text(&self, line: &str) -> String {
        let line = line.trim();
        line.get(usize::from(self.target.range().start())..usize::from(self.target.range().end()))
            .unwrap_or(line)
            .to_string()
    }
}

/// The parsed statements of the one function in `wrapped`.
fn owner_body(wrapped: &str) -> Option<Vec<Stmt>> {
    let Ok(Mod::Module(module)) =
        super::source_facts::parse_module_result(Path::new("<owner>"), wrapped)
    else {
        return None;
    };
    let function = match module.body.into_iter().next()? {
        Stmt::If(wrapper) => wrapper.body.into_iter().next()?,
        function => function,
    };
    match function {
        Stmt::FunctionDef(function) => Some(function.body),
        Stmt::AsyncFunctionDef(function) => Some(function.body),
        _ => None,
    }
}

/// The statement `is_changed` picks, when it runs at most once per call: it
/// stands in the body or in an `if`, `try` or `with` block, not in a loop or a
/// nested function.
fn statement_run_once<'a>(
    body: &'a [Stmt],
    is_changed: &impl Fn(&Stmt) -> bool,
) -> Option<&'a Stmt> {
    body.iter().find_map(|statement| {
        let within = |blocks: &[&'a [Stmt]]| {
            blocks
                .iter()
                .find_map(|block| statement_run_once(block, is_changed))
        };
        match statement {
            Stmt::If(branch) => within(&[&branch.body, &branch.orelse]),
            Stmt::With(with) => within(&[&with.body]),
            Stmt::Try(guarded) => within(&[&guarded.body, &guarded.orelse, &guarded.finalbody]),
            statement => is_changed(statement).then_some(statement),
        }
    })
}

/// The owner's body around the changed statement.
struct Rest<'a> {
    body: &'a [Stmt],
    changed: TextRange,
    /// Statements whose reads of the name reach no result: a print, or the
    /// empty default given to the parameter.
    set_aside: Vec<TextRange>,
    name: &'a str,
    /// The store replaces one item of the object itself.
    single_item: bool,
    /// The store writes the same slot on both versions, so the object's
    /// length does not tell them apart.
    same_length: bool,
    /// The one slot the store writes, when reads of another are told apart.
    slot: Option<Slot>,
}

impl Rest<'_> {
    /// The object's name in `expr` when it reads a slot the store leaves alone.
    fn beside_store(&self, expr: &Expr) -> Option<TextRange> {
        self.slot.as_ref()?.read_beside(expr, self.name)
    }

    /// Whether the owner reads another slot of the object (`return p.x`).
    fn reads_beside_store(&self) -> bool {
        let mut reads = false;
        visit_exprs_in_statements(self.body, &mut |expr| {
            reads |= self.beside_store(expr).is_some();
        });
        reads
    }

    /// Whether the owner reads the object before the store, or `None` when a
    /// statement of the owner may read the changed value back.
    fn reads_around_store(&self, root: Root, source: &str) -> Option<bool> {
        let mut opaque = false;
        let mut mentions = Vec::new();
        let mut harmless = Vec::new();
        let mut beside = Vec::new();
        let earlier = |range: TextRange| range.end() <= self.changed.start();
        let is_root =
            |expr: &Expr| matches!(expr, Expr::Name(name) if name.id.as_str() == self.name);
        visit_exprs_in_statements(self.body, &mut |expr| {
            if self.changed.contains_range(expr.range()) {
                return;
            }
            beside.extend(self.beside_store(expr));
            match expr {
                Expr::Name(name) => {
                    opaque |= matches!(
                        name.id.as_str(),
                        "locals"
                            | "vars"
                            | "globals"
                            | "eval"
                            | "exec"
                            | "_getframe"
                            | "currentframe"
                    );
                    if name.id.as_str() == self.name {
                        mentions.push(name.range());
                    }
                }
                // A frame hands out its locals.
                Expr::Attribute(attribute) => {
                    opaque |= matches!(attribute.attr.as_str(), "_getframe" | "currentframe");
                }
                Expr::Lambda(_) => opaque = true,
                // `len(d)` is the same after either store to one slot.
                Expr::Call(call)
                    if self.same_length
                        && matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == "len")
                        && call.keywords.is_empty()
                        && matches!(&call.args[..], [only] if is_root(only))
                        && !rebinds_len(source) =>
                {
                    harmless.extend(call.args.iter().map(Ranged::range));
                }
                // An item read before the store holds the old item, which a
                // store straight into the object replaces, not mutates.
                Expr::Subscript(subscript)
                    if self.single_item
                        && subscript.ctx.is_load()
                        && earlier(subscript.range())
                        && is_root(&subscript.value) =>
                {
                    harmless.push(subscript.value.range());
                }
                Expr::Call(call)
                    if self.single_item
                        && earlier(call.range())
                        && matches!(call.func.as_ref(), Expr::Attribute(attribute)
                            if attribute.attr.as_str() == "get" && is_root(&attribute.value)) =>
                {
                    if let Expr::Attribute(attribute) = call.func.as_ref() {
                        harmless.push(attribute.value.range());
                    }
                }
                Expr::Compare(compare)
                    if self.single_item
                        && earlier(compare.range())
                        && matches!(compare.ops[..], [ast::CmpOp::In | ast::CmpOp::NotIn]) =>
                {
                    harmless.extend(
                        compare
                            .comparators
                            .iter()
                            .filter(|operand| is_root(operand))
                            .map(Ranged::range),
                    );
                }
                _ => {}
            }
        });
        (!opaque
            && mentions.iter().all(|mention| {
                harmless.contains(mention)
                    || beside.contains(mention)
                    || self
                        .set_aside
                        .iter()
                        .any(|statement| statement.contains_range(*mention))
                    || (root == Root::Local && earlier(*mention))
            }))
        .then(|| {
            mentions.iter().any(|mention| {
                earlier(*mention)
                    && !beside.contains(mention)
                    && !self
                        .set_aside
                        .iter()
                        .any(|statement| statement.contains_range(*mention))
            })
        })
    }

    /// Whether the rest of the body runs no code of anyone else and names
    /// only its own parameters and locals, so it cannot find the stored
    /// object under another name.
    fn isolated(&self, root: Root, owner: &PythonOwner, bound: &[String]) -> bool {
        let mut isolated = true;
        visit_exprs_in_statements(self.body, &mut |expr| {
            if self.changed.contains_range(expr.range()) {
                return;
            }
            isolated &= match expr {
                Expr::Call(call) => {
                    matches!(call.func.as_ref(), Expr::Name(name)
                        if matches!(name.id.as_str(), "len" | "print"))
                        || (self.single_item
                            && matches!(call.func.as_ref(), Expr::Attribute(attribute)
                                if attribute.attr.as_str() == "get"
                                    && matches!(attribute.value.as_ref(), Expr::Name(name)
                                        if name.id.as_str() == self.name)))
                }
                Expr::Attribute(_) if self.beside_store(expr).is_some() => true,
                Expr::Attribute(attribute) => {
                    matches!(attribute.value.as_ref(), Expr::Name(name)
                        if (name.id.as_str() == "self"
                            && root != Root::Module
                            && !attribute.attr.starts_with("__")
                            && !owner
                                .class_facts
                                .methods
                                .iter()
                                .any(|method| method == attribute.attr.as_str()))
                            || (name.id.as_str() == self.name && attribute.attr.as_str() == "get"))
                }
                Expr::Name(name) => {
                    let name = name.id.as_str();
                    matches!(name, "len" | "print")
                        || bound.iter().any(|other| other == name)
                        || owner.parameters.iter().any(|p| p.name == name)
                }
                Expr::Await(_) => false,
                _ => true,
            };
        });
        isolated
    }
}

/// The statement of the owner's own body, before the store, that gives the
/// parameter an empty default: `d = d or {}`, or `if d is None: d = {}`.
fn default_statement(body: &[Stmt], name: &str, changed: TextRange) -> Option<TextRange> {
    let is_name = |expr: &Expr| matches!(expr, Expr::Name(other) if other.id.as_str() == name);
    let is_empty = |expr: &Expr| match expr {
        Expr::Dict(dict) => dict.keys.is_empty(),
        Expr::List(list) => list.elts.is_empty(),
        _ => false,
    };
    let assigned = |statement: &Stmt| match statement {
        Stmt::Assign(assign) => match &assign.targets[..] {
            [target] if is_name(target) => Some(assign.value.as_ref().clone()),
            _ => None,
        },
        _ => None,
    };
    body.iter()
        .take_while(|statement| statement.range().end() <= changed.start())
        .find(|statement| match statement {
            Stmt::If(branch) => {
                matches!(branch.test.as_ref(), Expr::Compare(compare)
                    if is_name(&compare.left)
                        && matches!(compare.ops[..], [ast::CmpOp::Is])
                        && matches!(&compare.comparators[..], [Expr::Constant(none)]
                            if matches!(none.value, Constant::None)))
                    && branch.orelse.is_empty()
                    && matches!(&branch.body[..], [only]
                        if assigned(only).is_some_and(|value| is_empty(&value)))
            }
            statement => assigned(statement).is_some_and(|value| {
                matches!(&value, Expr::BoolOp(either)
                    if either.op == ast::BoolOp::Or
                        && matches!(&either.values[..], [given, fallback]
                            if is_name(given) && is_empty(fallback)))
            }),
        })
        .map(Ranged::range)
}

/// The `print(...)` statements after the store that name the local and
/// evaluate nothing that could run code or raise for one value only.
fn printing_statements(body: &[Stmt], name: &str, changed: TextRange) -> Vec<TextRange> {
    let mut statements = Vec::new();
    visit_statements(body, &mut |statement| {
        if let Stmt::Expr(expression) = statement
            && statement.range().start() >= changed.end()
            && let Expr::Call(call) = expression.value.as_ref()
            && matches!(call.func.as_ref(), Expr::Name(callee) if callee.id.as_str() == "print")
            && call.keywords.is_empty()
            && call.args.iter().all(|argument| match argument {
                Expr::Name(_) | Expr::Constant(_) => true,
                // Fields that are plain names, with no format spec.
                Expr::JoinedStr(joined) => joined.values.iter().all(|part| match part {
                    Expr::FormattedValue(field) => {
                        field.format_spec.is_none() && matches!(*field.value, Expr::Name(_))
                    }
                    part => matches!(part, Expr::Constant(_)),
                }),
                _ => false,
            })
        {
            let mut names = Vec::new();
            names_in(&expression.value, &mut names);
            if names.iter().any(|other| other == name) {
                statements.push(statement.range());
            }
        }
    });
    statements
}

/// Every function and method of the module that names the owner, or names
/// another such function.
pub(super) fn callers_of(source: &str, owner: &PythonOwner) -> Vec<String> {
    let Ok(module) = super::module_parse::parse_module_shared(Path::new("<module>"), source) else {
        return Vec::new();
    };
    let Mod::Module(module) = module.as_ref() else {
        return Vec::new();
    };
    let mut functions: Vec<(String, Vec<String>)> = Vec::new();
    visit_statements(&module.body, &mut |statement| {
        let (name, body) = match statement {
            Stmt::FunctionDef(function) => (&function.name, &function.body),
            Stmt::AsyncFunctionDef(function) => (&function.name, &function.body),
            _ => return,
        };
        let mut named = Vec::new();
        visit_exprs_in_statements(body, &mut |expr| match expr {
            Expr::Name(name) => named.push(name.id.to_string()),
            Expr::Attribute(attribute) => named.push(attribute.attr.to_string()),
            _ => {}
        });
        functions.push((name.to_string(), named));
    });
    let mut named_by: HashMap<&str, Vec<&str>> = HashMap::new();
    for (name, named) in &functions {
        for other in named {
            named_by.entry(other).or_default().push(name);
        }
    }
    let mut seen: HashSet<&str> = HashSet::from([owner.name.as_str()]);
    let mut waiting = vec![owner.name.as_str()];
    let mut callers = Vec::new();
    while let Some(name) = waiting.pop() {
        for caller in named_by.get(name).into_iter().flatten() {
            if seen.insert(caller) {
                waiting.push(caller);
                callers.push((*caller).to_string());
            }
        }
    }
    callers
}

/// The module's own classes with no decorator but `dataclass`, no base and no
/// class keyword.
fn module_classes(source: &str) -> Vec<ModuleClass> {
    let Ok(module) = super::module_parse::parse_module_shared(Path::new("<module>"), source) else {
        return Vec::new();
    };
    let Mod::Module(module) = module.as_ref() else {
        return Vec::new();
    };
    module
        .body
        .iter()
        .filter_map(|statement| match statement {
            Stmt::ClassDef(class)
                if class.bases.is_empty()
                    && class.keywords.is_empty()
                    && class.decorator_list.iter().all(|decorator| {
                        matches!(
                            dotted(decorator).as_deref(),
                            Some("dataclass" | "dataclasses.dataclass")
                        )
                    }) =>
            {
                Some(ModuleClass {
                    name: class.name.to_string(),
                    intercepted: super::local_receivers::intercepted_attributes(&class.body),
                    leads_back: sibling_slot::attributes_that_may_lead_back(
                        &class.body,
                        sibling_slot::is_rewritten(&module.body, class.name.as_str()),
                    ),
                })
            }
            _ => None,
        })
        .collect()
}

/// Whether the module names `name` anywhere but in its one definition and the
/// one changed store, so another function may hand the stored value to a
/// test.
fn names_elsewhere(source: &str, name: &str) -> bool {
    let Ok(module) = super::module_parse::parse_module_shared(Path::new("<module>"), source) else {
        return true;
    };
    let Mod::Module(module) = module.as_ref() else {
        return true;
    };
    let mut names = 0usize;
    visit_exprs_in_statements(&module.body, &mut |expr| {
        names += usize::from(matches!(expr, Expr::Name(other) if other.id.as_str() == name));
    });
    names != 2
}

/// Whether the file may bind its own `len`.
fn rebinds_len(source: &str) -> bool {
    ["def len", "len =", "len=", "import len", "as len"]
        .iter()
        .any(|spelling| source.contains(spelling))
}

/// The value of `name` when the module binds it exactly once at its top level,
/// to a new builtin container or, for a name the owner declares `global`, to a
/// plain literal.
fn module_plain_object(
    source: &str,
    name: &str,
    declared_global: bool,
    owner: &PythonOwner,
) -> Option<Expr> {
    if !declared_global
        && owner
            .class_facts
            .module_rebound_names
            .iter()
            .any(|rebound| rebound == name || rebound == "*")
    {
        return None;
    }
    let Ok(module) = super::module_parse::parse_module_shared(Path::new("<module>"), source) else {
        return None;
    };
    let Mod::Module(module) = module.as_ref() else {
        return None;
    };
    let mut values = Vec::new();
    for statement in &module.body {
        let (target, value) = match statement {
            Stmt::Assign(stmt) => match &stmt.targets[..] {
                [target] => (target, Some(stmt.value.as_ref())),
                _ => continue,
            },
            Stmt::AnnAssign(stmt) => (stmt.target.as_ref(), stmt.value.as_deref()),
            _ => continue,
        };
        if matches!(target, Expr::Name(bound) if bound.id.as_str() == name) {
            values.push(value);
        }
    }
    let [Some(value)] = values[..] else {
        return None;
    };
    let plain = match value {
        Expr::Dict(_) | Expr::List(_) => true,
        Expr::Call(call) => {
            matches!(
                dotted(&call.func).as_deref(),
                Some("dict" | "list" | "SimpleNamespace" | "types.SimpleNamespace")
            )
        }
        other => declared_global && is_plain_literal(other),
    };
    plain.then(|| value.clone())
}

/// How many statements of the body assign a number literal to `name`.
fn number_assignments(body: &[Stmt], name: &str) -> usize {
    let mut count = 0;
    visit_statements(body, &mut |statement| {
        let (target, value) = match statement {
            Stmt::Assign(stmt) => match &stmt.targets[..] {
                [target] => (target, Some(stmt.value.as_ref())),
                _ => return,
            },
            Stmt::AnnAssign(stmt) => (stmt.target.as_ref(), stmt.value.as_deref()),
            _ => return,
        };
        count += usize::from(
            matches!(target, Expr::Name(bound) if bound.id.as_str() == name)
                && value.is_some_and(is_number),
        );
    });
    count
}

/// Whether the slot `steps` lead to in a freshly written `value` holds a
/// number (`["a"]` in `{"a": 0}`). An index of a list or a computed key of a
/// dict may be any element, so each must be one.
fn slot_is_number(value: &Expr, steps: &[Step]) -> bool {
    let Some((step, rest)) = steps.split_first() else {
        return is_number(value);
    };
    let every = |values: &[Expr]| {
        !values.is_empty() && values.iter().all(|value| slot_is_number(value, rest))
    };
    match (value, step) {
        (Expr::List(list), Step::Index(_)) => every(&list.elts),
        (Expr::Dict(dict), Step::Key(_) | Step::Index(_)) => {
            dict.keys
                .iter()
                .all(|key| matches!(key, Some(Expr::Constant(_))))
                && match step {
                    // The last of two equal keys wins.
                    Step::Key(stored) => dict
                        .keys
                        .iter()
                        .zip(&dict.values)
                        .rfind(|(key, _)| {
                            matches!(key, Some(Expr::Constant(key))
                                if matches!(&key.value, Constant::Str(text) if text == stored))
                        })
                        .is_some_and(|(_, value)| slot_is_number(value, rest)),
                    _ => every(&dict.values),
                }
        }
        (Expr::Call(call), Step::Key(stored) | Step::Attribute(stored)) => {
            let builder = dotted(&call.func);
            let builds_slot = match step {
                Step::Key(_) => builder.as_deref() == Some("dict"),
                _ => matches!(
                    builder.as_deref(),
                    Some("SimpleNamespace" | "types.SimpleNamespace")
                ),
            };
            builds_slot
                && call.args.is_empty()
                && call
                    .keywords
                    .iter()
                    .find(|keyword| keyword.arg.as_deref() == Some(stored.as_str()))
                    .is_some_and(|keyword| slot_is_number(&keyword.value, rest))
        }
        _ => false,
    }
}

/// Whether every call of the owner in `test` passes a written-out number for
/// each of `parameters`. `false` when the test makes no such call.
pub(super) fn passes_numbers(
    test: &PythonTest,
    owner: &PythonOwner,
    parameters: &[String],
) -> bool {
    let Some((_, body)) = parse_test_function_scope(&test.body_text) else {
        return false;
    };
    let calls = owner_calls(test, owner, &body);
    let view = TestView {
        test,
        bound: body_bound_names(&body),
        body: &body,
        calls: &calls,
    };
    !calls.is_empty() && view.numbers_passed(owner, parameters).is_some()
}

/// The calls `body` makes on the owner, with the parameters they bind.
fn owner_calls(test: &PythonTest, owner: &PythonOwner, body: &[Stmt]) -> Vec<OwnerCall> {
    // A call on a receiver the test rebuilds is credited as an owner call, so
    // it is one here too (#20533).
    let names = owner_call_names_by_class(test, owner);
    let mut calls = Vec::new();
    visit_exprs_in_statements(body, &mut |expr| {
        if let Expr::Call(call) = expr
            && dotted(&call.func).is_some_and(|callee| names.contains(&callee))
        {
            calls.push(OwnerCall {
                range: call.range(),
                arguments: bind_arguments(call, owner),
            });
        }
    });
    calls
}

/// How one owner call binds a parameter.
enum Argument<'a> {
    Given(&'a Expr),
    Default,
}

struct OwnerCall {
    range: TextRange,
    /// `None` when the call spreads arguments.
    arguments: Option<Vec<(String, Expr)>>,
}

impl OwnerCall {
    fn argument(&self, parameter: &str) -> Option<Argument<'_>> {
        let arguments = self.arguments.as_ref()?;
        Some(
            arguments
                .iter()
                .find(|(name, _)| name == parameter)
                .map_or(Argument::Default, |(_, value)| Argument::Given(value)),
        )
    }
}

/// The parameter each argument of an owner call binds, after the implicit
/// receiver; `None` for a spread or an argument no parameter takes.
fn bind_arguments(call: &ast::ExprCall, owner: &PythonOwner) -> Option<Vec<(String, Expr)>> {
    let skip = usize::from(
        matches!(
            owner.owner_kind,
            Some(OwnerKind::Method | OwnerKind::ClassMethod)
        ) && !owner.decorators.iter().any(|name| name == "staticmethod"),
    );
    let mut positional = owner
        .parameters
        .iter()
        .filter(|parameter| !parameter.keyword_only)
        .skip(skip);
    let mut bound = Vec::new();
    for argument in &call.args {
        if matches!(argument, Expr::Starred(_)) {
            return None;
        }
        bound.push((positional.next()?.name.clone(), argument.clone()));
    }
    for keyword in &call.keywords {
        bound.push((keyword.arg.as_ref()?.to_string(), keyword.value.clone()));
    }
    Some(bound)
}

fn default_of(owner: &PythonOwner, parameter: &str) -> Option<Expr> {
    let default = owner
        .parameters
        .iter()
        .find(|candidate| candidate.name == parameter)?
        .default
        .as_deref()?;
    parse_expression(default)
}

fn parse_expression(text: &str) -> Option<Expr> {
    let Ok(Mod::Module(module)) =
        super::source_facts::parse_module_result(Path::new("<expression>"), text.trim())
    else {
        return None;
    };
    let mut statements = module.body.into_iter();
    match (statements.next(), statements.next()) {
        (Some(Stmt::Expr(expression)), None) => Some(*expression.value),
        _ => None,
    }
}

/// One related test, as the store reader sees it.
struct TestView<'a> {
    test: &'a PythonTest,
    body: &'a [Stmt],
    /// The names the body binds; `None` when they cannot be enumerated.
    bound: Option<Vec<String>>,
    calls: &'a [OwnerCall],
}

impl TestView<'_> {
    fn binds(&self, name: &str) -> bool {
        self.bound
            .as_ref()
            .is_some_and(|bound| bound.iter().any(|other| other == name))
    }

    /// Whether the object `argument` names is a local of this test that only
    /// `call` receives, and `call` runs once.
    fn passed_once(&self, argument: &Expr, call: &OwnerCall) -> bool {
        let Expr::Name(local) = argument else {
            return false;
        };
        let mut looped = false;
        visit_statements(self.body, &mut |statement| {
            looped |= matches!(statement, Stmt::For(_) | Stmt::AsyncFor(_) | Stmt::While(_))
                && statement.range().contains_range(call.range);
        });
        let mut named_by_others = false;
        visit_exprs_in_statements(self.body, &mut |expr| match expr {
            Expr::ListComp(_)
            | Expr::SetComp(_)
            | Expr::DictComp(_)
            | Expr::GeneratorExp(_)
            | Expr::Lambda(_) => looped |= expr.range().contains_range(call.range),
            Expr::Name(name) if name.id == local.id => {
                named_by_others |= self.calls.iter().any(|other| {
                    other.range != call.range && other.range.contains_range(name.range())
                });
            }
            _ => {}
        });
        self.binds(local.id.as_str()) && !looped && !named_by_others
    }

    /// Whether the test names `local` anywhere but in its owner calls and the
    /// place that binds it.
    fn named_beside_calls(&self, local: &str) -> bool {
        let mut named = false;
        visit_exprs_in_statements(self.body, &mut |expr| {
            named |= matches!(expr, Expr::Name(name)
                if name.id.as_str() == local
                    && !name.ctx.is_store()
                    && !self.calls.iter().any(|call| call.range.contains_range(name.range())));
        });
        named
    }

    /// The value of the one plain assignment that binds `name`.
    fn single_binding(&self, name: &str) -> Option<&Expr> {
        let count = self
            .bound
            .as_ref()?
            .iter()
            .filter(|other| *other == name)
            .count();
        if count != 1 {
            return None;
        }
        self.body.iter().find_map(|statement| match statement {
            Stmt::Assign(stmt) => match &stmt.targets[..] {
                [Expr::Name(target)] if target.id.as_str() == name => Some(stmt.value.as_ref()),
                _ => None,
            },
            _ => None,
        })
    }

    /// `Some(())` when each owner call passes a number for each parameter.
    fn numbers_passed(&self, owner: &PythonOwner, parameters: &[String]) -> Option<()> {
        for call in self.calls {
            for name in parameters {
                let argument = match call.argument(name)? {
                    Argument::Given(expr) => expr.clone(),
                    Argument::Default => default_of(owner, name)?,
                };
                self.always_number(&argument).then_some(())?;
            }
        }
        Some(())
    }

    /// Whether `value` is a number on every run of the test.
    fn always_number(&self, value: &Expr) -> bool {
        if is_number(value) {
            return true;
        }
        let Expr::Name(name) = value else {
            return false;
        };
        let name = name.id.as_str();
        if self.binds(name) {
            return self.single_binding(name).is_some_and(is_number);
        }
        self.every_row(name, is_number)
    }

    /// Whether `name` is a parametrize argument that every row writes as a
    /// literal of its own, so no two names share one object.
    fn literal_on_every_row(&self, name: &str) -> bool {
        !self.binds(name) && self.every_row(name, is_plain_literal)
    }

    fn every_row(&self, name: &str, accepts: impl Fn(&Expr) -> bool) -> bool {
        self.test.parametrize.as_ref().is_some_and(|rows| {
            rows.binds(name)
                && rows.cases.iter().all(|row| {
                    row.get(name)
                        .and_then(|text| parse_expression(text))
                        .is_some_and(|value| accepts(&value))
                })
        })
    }

    /// Whether nothing that runs once `call` has returned can read state it
    /// left behind: only plain values and further owner calls follow it, and
    /// no code around it takes its result. `shared` is the local handed to
    /// the owner, which must not be named again either.
    fn nothing_reads_after(&self, call: &OwnerCall, shared: Option<&str>) -> bool {
        let mut from = call.range.end();
        let mut quiet = true;
        visit_statements(self.body, &mut |statement| {
            let around = statement.range().contains_range(call.range);
            match statement {
                // The next round runs the whole loop body again.
                Stmt::For(_) | Stmt::AsyncFor(_) | Stmt::While(_) if around => {
                    from = from.min(statement.range().start());
                }
                // A context manager or a local function may read it.
                Stmt::With(_) | Stmt::AsyncWith(_) if around => quiet = false,
                Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) => quiet = false,
                _ => {}
            }
        });
        let inside_call = |range: TextRange| {
            self.calls
                .iter()
                .any(|call| call.range.contains_range(range))
        };
        let handed_over = |range: TextRange| {
            self.calls.iter().any(|call| {
                call.arguments.as_ref().is_some_and(|arguments| {
                    arguments.iter().any(|(_, value)| value.range() == range)
                })
            })
        };
        visit_exprs_in_statements(self.body, &mut |expr| {
            let range = expr.range();
            if inside_call(range) {
                // The same object under a second parameter, or inside
                // another argument, may reach the result.
                if let Expr::Name(name) = expr
                    && Some(name.id.as_str()) == shared
                    && !handed_over(range)
                {
                    quiet = false;
                }
                return;
            }
            if range.contains_range(call.range) {
                quiet &= match expr {
                    Expr::Call(outer) => reads_only_its_arguments(&outer.func),
                    Expr::Lambda(_)
                    | Expr::ListComp(_)
                    | Expr::SetComp(_)
                    | Expr::DictComp(_)
                    | Expr::GeneratorExp(_)
                    | Expr::NamedExpr(_) => false,
                    _ => true,
                };
                return;
            }
            if range.start() < from {
                return;
            }
            quiet &= match expr {
                Expr::Name(name) => {
                    let name = name.id.as_str();
                    Some(name) != shared
                        && (PLAIN_CALLEES.contains(&name)
                            || name == "pytest"
                            || self.test.takes_parametrize_value(name)
                            || self.single_binding(name).is_some_and(is_plain_literal))
                }
                Expr::Attribute(attribute) => attribute.attr.as_str() == "approx",
                Expr::Call(other) => reads_only_its_arguments(&other.func),
                Expr::Lambda(_) | Expr::Await(_) | Expr::NamedExpr(_) => false,
                _ => true,
            };
        });
        if let Some(shared) = shared {
            // One object under two parameters of a call.
            quiet &= self.calls.iter().all(|call| {
                call.arguments.as_ref().is_some_and(|arguments| {
                    arguments
                        .iter()
                        .filter(|(_, value)| {
                            matches!(value, Expr::Name(name) if name.id.as_str() == shared)
                        })
                        .count()
                        <= 1
                })
            });
        }
        quiet
    }
}

/// Builtins that look at nothing but their arguments.
const PLAIN_CALLEES: [&str; 14] = [
    "abs", "approx", "bool", "dict", "float", "int", "len", "list", "repr", "round", "set",
    "sorted", "str", "tuple",
];

/// A builtin of [`PLAIN_CALLEES`], `pytest.approx` or a `self.assert*`
/// method, none of which can find an object it is not given.
fn reads_only_its_arguments(callee: &Expr) -> bool {
    dotted(callee).is_some_and(|name| {
        PLAIN_CALLEES.contains(&name.as_str())
            || name == "pytest.approx"
            || name.starts_with("self.assert")
    })
}

/// `a.b.c` of plain names; `None` when a call or index is part of it.
pub(super) fn dotted(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(name) => Some(name.id.to_string()),
        Expr::Attribute(attribute) => {
            Some(format!("{}.{}", dotted(&attribute.value)?, attribute.attr))
        }
        _ => None,
    }
}

fn is_number(expr: &Expr) -> bool {
    match expr {
        Expr::Constant(constant) => {
            matches!(constant.value, Constant::Int(_) | Constant::Float(_))
        }
        Expr::UnaryOp(unary) => matches!(unary.op, ast::UnaryOp::USub) && is_number(&unary.operand),
        _ => false,
    }
}

/// A literal, or a display of literals.
fn is_plain_literal(expr: &Expr) -> bool {
    match expr {
        Expr::Constant(_) => true,
        Expr::UnaryOp(_) => is_number(expr),
        Expr::Tuple(tuple) => tuple.elts.iter().all(is_plain_literal),
        Expr::List(list) => list.elts.iter().all(is_plain_literal),
        Expr::Set(set) => set.elts.iter().all(is_plain_literal),
        Expr::Dict(dict) => {
            dict.keys
                .iter()
                .all(|key| key.as_ref().is_some_and(is_plain_literal))
                && dict.values.iter().all(is_plain_literal)
        }
        _ => false,
    }
}

fn names_in(expr: &Expr, names: &mut Vec<String>) {
    walk_expr(expr, &mut |inner| {
        if let Expr::Name(name) = inner {
            names.push(name.id.to_string());
        }
    });
}

/// Whether the two versions of the statement raise on the same inputs. The
/// answer is the parameters that must hold a number for that to be so, or
/// `None` when a value runs code or one version may raise alone.
fn values_raise_alike(old: &Store, new: &Store, into_slice: bool) -> Option<Vec<String>> {
    let (old_shape, new_shape) = (shape(&old.value, false)?, shape(&new.value, false)?);
    let mut numeric = Vec::new();
    if new.operator.is_some() {
        // `+=` on a number and on a string raise for different slots, and an
        // operand that is no number may leave one behind for the next call.
        for value in [&old.value, &new.value] {
            needs_number(value, &mut numeric)?;
        }
        return Some(numeric);
    }
    if old_shape == new_shape {
        return Some(numeric);
    }
    if into_slice {
        let (Expr::List(old), Expr::List(new)) = (&old.value, &new.value) else {
            return None;
        };
        if old.elts.len() != new.elts.len() {
            return None;
        }
    }
    expressions_raise_alike(&old.value, &new.value)
}

/// [`values_raise_alike`] for two expressions.
pub(super) fn expressions_raise_alike(old: &Expr, new: &Expr) -> Option<Vec<String>> {
    let mut numeric = Vec::new();
    if shape(old, false)? == shape(new, false)? {
        return Some(numeric);
    }
    for (value, other) in [(old, new), (new, old)] {
        let mut shared = Vec::new();
        walk_expr(other, &mut |inner| {
            shared.extend(shape(inner, true));
        });
        never_raises(value, &shared, &mut numeric)?;
    }
    Some(numeric)
}

/// Whether evaluating `expr` cannot raise once each name pushed to
/// `numeric` holds a number. An item or attribute read is accepted when the
/// other version makes the same one.
fn never_raises(expr: &Expr, shared: &[String], numeric: &mut Vec<String>) -> Option<()> {
    match expr {
        Expr::Constant(_) | Expr::Name(_) => Some(()),
        Expr::BinOp(_) => needs_number(expr, numeric),
        Expr::UnaryOp(unary) if matches!(unary.op, ast::UnaryOp::Not) => {
            never_raises(&unary.operand, shared, numeric)
        }
        Expr::UnaryOp(_) => needs_number(expr, numeric),
        Expr::Compare(compare) => {
            let ordered = compare.ops.iter().any(|op| {
                !matches!(
                    op,
                    ast::CmpOp::Eq | ast::CmpOp::NotEq | ast::CmpOp::Is | ast::CmpOp::IsNot
                )
            });
            std::iter::once(compare.left.as_ref())
                .chain(&compare.comparators)
                .try_for_each(|operand| {
                    if ordered {
                        needs_number(operand, numeric)
                    } else {
                        never_raises(operand, shared, numeric)
                    }
                })
        }
        Expr::Tuple(tuple) => tuple
            .elts
            .iter()
            .try_for_each(|element| never_raises(element, shared, numeric)),
        Expr::List(list) => list
            .elts
            .iter()
            .try_for_each(|element| never_raises(element, shared, numeric)),
        Expr::Dict(dict) => {
            dict.keys
                .iter()
                .all(|key| matches!(key, Some(Expr::Constant(_))))
                .then_some(())?;
            dict.values
                .iter()
                .try_for_each(|value| never_raises(value, shared, numeric))
        }
        Expr::JoinedStr(joined) => joined.values.iter().try_for_each(|part| match part {
            Expr::FormattedValue(field) => never_raises(&field.value, shared, numeric),
            _ => Some(()),
        }),
        Expr::Subscript(_) | Expr::Attribute(_) => {
            shared.contains(&shape(expr, true)?).then_some(())
        }
        _ => None,
    }
}

/// Collects the names an arithmetic expression over `+ - *` needs numbers
/// for; `None` for any other operand or operator.
fn needs_number(expr: &Expr, numeric: &mut Vec<String>) -> Option<()> {
    match expr {
        Expr::Name(name) => {
            numeric.push(name.id.to_string());
            Some(())
        }
        // `-x`; a sign before a literal is read below.
        Expr::UnaryOp(sign)
            if matches!(sign.op, ast::UnaryOp::USub | ast::UnaryOp::UAdd)
                && matches!(sign.operand.as_ref(), Expr::Name(_) | Expr::BinOp(_)) =>
        {
            needs_number(&sign.operand, numeric)
        }
        Expr::BinOp(operation)
            if matches!(operation.op, Operator::Add | Operator::Sub | Operator::Mult) =>
        {
            needs_number(&operation.left, numeric)?;
            needs_number(&operation.right, numeric)
        }
        // `-n` raises for a string and for no number.
        Expr::UnaryOp(unary) if matches!(unary.op, ast::UnaryOp::USub) => {
            needs_number(&unary.operand, numeric)
        }
        _ => is_number(expr).then_some(()),
    }
}

fn is_zero(number: &Constant) -> bool {
    match number {
        Constant::Int(value) => value.to_string() == "0",
        Constant::Float(value) => *value == 0.0,
        _ => false,
    }
}

/// The expression with each literal reduced to what decides whether it can
/// raise (`n * 3` and `n * 4` share one shape, `n / 2` and `n / 0` do not),
/// or, when `exact`, with its literals kept. `None` when evaluating it may
/// run code: a call, a walrus, `await`, a comprehension.
pub(super) fn shape(expr: &Expr, exact: bool) -> Option<String> {
    let all = |parts: &[Expr]| -> Option<String> {
        Some(
            parts
                .iter()
                .map(|part| shape(part, exact))
                .collect::<Option<Vec<_>>>()?
                .join(","),
        )
    };
    Some(match expr {
        Expr::Constant(constant) => match &constant.value {
            value if exact => format!("{value:?}"),
            // `"-" * 3` and `"-" * 3.5` do not raise alike, nor `n / 2` and
            // `n / 0`.
            number @ (Constant::Int(_) | Constant::Float(_)) => format!(
                "{}{}",
                if matches!(number, Constant::Int(_)) {
                    "int"
                } else {
                    "float"
                },
                if is_zero(number) { ":zero" } else { "" }
            ),
            // A `%` template raises by its directives.
            Constant::Str(text) => format!(
                "str:{}",
                text.split('%')
                    .skip(1)
                    .map(|directive| directive.chars().take(4).collect::<String>())
                    .collect::<Vec<_>>()
                    .join("%")
            ),
            value => format!("{value:?}"),
        },
        Expr::Name(name) => name.id.to_string(),
        Expr::Attribute(attribute) => {
            format!("{}.{}", shape(&attribute.value, true)?, attribute.attr)
        }
        // Another index may raise where the first does not.
        Expr::Subscript(subscript) => format!(
            "{}[{}]",
            shape(&subscript.value, true)?,
            shape(&subscript.slice, true)?
        ),
        Expr::Slice(slice) => {
            let part = |part: &Option<Box<Expr>>| {
                part.as_ref()
                    .map_or(Some(String::new()), |part| shape(part, true))
            };
            format!(
                "{}:{}:{}",
                part(&slice.lower)?,
                part(&slice.upper)?,
                part(&slice.step)?
            )
        }
        Expr::BinOp(operation) => format!(
            "({}{:?}{})",
            shape(&operation.left, exact)?,
            operation.op,
            shape(&operation.right, exact)?
        ),
        Expr::UnaryOp(unary) => format!("({:?}{})", unary.op, shape(&unary.operand, exact)?),
        Expr::BoolOp(operation) => {
            format!("({:?}:{})", operation.op, all(&operation.values)?)
        }
        Expr::Compare(compare) => format!(
            "({}{:?}{})",
            shape(&compare.left, exact)?,
            compare.ops,
            all(&compare.comparators)?
        ),
        Expr::IfExp(choice) => format!(
            "({}?{}:{})",
            shape(&choice.test, exact)?,
            shape(&choice.body, exact)?,
            shape(&choice.orelse, exact)?
        ),
        // Text around the fields never raises; a format spec may.
        Expr::JoinedStr(joined) => {
            let mut fields = Vec::new();
            for part in &joined.values {
                match part {
                    Expr::FormattedValue(field) if field.format_spec.is_none() => {
                        fields.push(shape(&field.value, exact)?);
                    }
                    Expr::Constant(text) if exact => fields.push(format!("{:?}", text.value)),
                    Expr::Constant(_) => {}
                    _ => return None,
                }
            }
            format!("f({})", fields.join(","))
        }
        Expr::Tuple(tuple) => format!("t({})", all(&tuple.elts)?),
        Expr::List(list) => format!("l[{}]", all(&list.elts)?),
        Expr::Dict(dict) => {
            let mut keys = Vec::new();
            for key in &dict.keys {
                keys.push(shape(key.as_ref()?, true)?);
            }
            format!("d{{{}:{}}}", keys.join(","), all(&dict.values)?)
        }
        _ => return None,
    })
}

pub(super) mod deaf_stand_in;

#[cfg(test)]
mod tests;

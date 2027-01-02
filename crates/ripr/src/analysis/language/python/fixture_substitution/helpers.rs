//! Helpers of the same file that setup code calls (#22845).
//!
//! `setUp` may leave the work to `self._fakes()` or to a function of the test
//! module. This follows those calls, through any number of helpers of the
//! file, and gives the hook, fixture or top-level statement that starts them
//! what they do:
//!
//! - a helper that patches a literal target (`mock.patch("app.db.connect")`)
//!   or stores an attribute of an imported module withholds credit only when
//!   the target is the owner, or a name the test itself uses
//!   (`StoreReach::may_meet`). A replaced dependency leaves the owner running.
//!   Any other substitution form withholds credit as it does in the hook
//!   itself;
//! - a helper that skips unconditionally skips the test when the hook calls it
//!   as an unconditional statement of its own;
//! - a stand-in for an assertion method that compares nothing
//!   (`self.assertEqual = lambda *args: None`, or `addTypeEqualityFunc` with
//!   such a function for a built-in type) withholds credit, in the hook as in
//!   a helper.
//!
//! A setup hook that a class of the file inherits from another one, also through
//! `super().setUp()`, is read like a helper. Code of other files is not
//! followed.

use super::super::attribute_store::{
    AttributeStore, origins, with_own_imports, without_attribute_stores,
};
use super::super::module_constants::{visit_exprs_in_statements, visit_statements, walk_expr};
use super::super::source_utils::text_for_range;
use super::super::static_limits::http_client_receiver;
use super::super::test_activation::body_skips_through;
use super::super::unrelated_patch::mock_site_target;
use super::super::{PythonImport, expr_full_name};
use super::{
    CLASS_SETUP_HOOKS, MODULE_SETUP_HOOKS, SubstitutionScope, fixture_aliases, fixture_decorator,
    nearest_fixture, parameter_names, text_substitutes,
};
use rustpython_parser::ast::{
    Arguments, Constant, Expr, ExprCall, ExprContext, Ranged, Stmt, StmtClassDef,
};
use rustpython_parser::text_size::{TextRange, TextSize};
use std::collections::BTreeSet;

/// How many helpers deep a skip is followed.
const SKIP_DEPTH: usize = 4;

/// Calls whose arguments run after the test.
const AFTER_THE_TEST: [&str; 5] = [
    "addCleanup",
    "addClassCleanup",
    "addModuleCleanup",
    "addfinalizer",
    "register",
];

#[derive(Clone, Copy)]
struct Def<'a> {
    name: &'a str,
    decorators: &'a [Expr],
    args: &'a Arguments,
    body: &'a [Stmt],
    range: TextRange,
    is_async: bool,
    /// Nothing later in its suite rebinds its name.
    stands: bool,
}

/// The class whose code runs.
#[derive(Clone, Copy, Default)]
struct Within<'a> {
    /// The class of the test, which `self` and `cls` stand for.
    test: Option<&'a str>,
    /// The class that defines the running method, which `super()` starts from.
    definer: Option<&'a str>,
}

impl<'a> Within<'a> {
    fn class(name: &'a str) -> Self {
        Self {
            test: Some(name),
            definer: Some(name),
        }
    }
}

type Found<'a> = Vec<(Def<'a>, Within<'a>)>;

fn definition(stmt: &Stmt, stands: bool) -> Option<Def<'_>> {
    match stmt {
        Stmt::FunctionDef(node) => Some(Def {
            name: node.name.as_str(),
            decorators: &node.decorator_list,
            args: &node.args,
            body: &node.body,
            range: stmt.range(),
            is_async: false,
            stands,
        }),
        Stmt::AsyncFunctionDef(node) => Some(Def {
            name: node.name.as_str(),
            decorators: &node.decorator_list,
            args: &node.args,
            body: &node.body,
            range: stmt.range(),
            is_async: true,
            stands,
        }),
        _ => None,
    }
}

/// What the helpers some setup code calls replace.
#[derive(Default)]
struct Replaced {
    stores: Vec<AttributeStore>,
    /// Something this cannot name, or an assertion method.
    other: bool,
}

struct File<'a> {
    source: &'a str,
    imports: &'a [PythonImport],
    /// The statements of the file.
    module: &'a [Stmt],
    functions: Vec<Def<'a>>,
    classes: Vec<(&'a StmtClassDef, Vec<Def<'a>>)>,
}

/// Add to `scope` what the helpers of its hooks, fixtures and top-level code
/// do.
pub(super) fn follow_helpers(
    source: &str,
    statements: &[Stmt],
    imports: &[PythonImport],
    is_conftest: bool,
    scope: &mut SubstitutionScope,
) {
    let file = File::read(source, statements, imports);
    let aliases = fixture_aliases(imports);
    let is_fixture = |def: &Def| fixture_decorator(def.decorators, &aliases).is_some();
    // Both reads list the fixtures of one name and class in file order.
    let mut read: Vec<usize> = Vec::new();
    let mut add_to_fixtures = |scope: &mut SubstitutionScope, def: &Def, within: Within| {
        let Some((index, fixture)) =
            scope
                .fixtures
                .iter_mut()
                .enumerate()
                .find(|(index, fixture)| {
                    !read.contains(index)
                        && fixture.class.as_deref() == within.test
                        && fixture.names.first().is_some_and(|name| name == def.name)
                })
        else {
            return;
        };
        read.push(index);
        let replaced = file.replaced_around(def, within);
        fixture.skips |= file.skips(def, within, SKIP_DEPTH);
        if replaced.other {
            fixture.patches = true;
            fixture.stores.clear();
        }
        fixture.indirect_stores.extend(replaced.stores);
    };
    for def in &file.functions {
        if is_fixture(def) {
            add_to_fixtures(scope, def, Within::default());
            continue;
        }
        if !def.name.starts_with("pytest_") && !MODULE_SETUP_HOOKS.contains(&def.name) {
            continue;
        }
        scope.add_ambient_helpers(file.replaced_around(def, Within::default()));
        let runs_for_every_test = if is_conftest {
            def.name == "pytest_runtest_setup"
        } else {
            matches!(def.name, "setup_module" | "setUpModule")
        };
        scope.ambient_skip |=
            runs_for_every_test && def.stands && file.skips(def, Within::default(), SKIP_DEPTH);
    }
    for (class, members) in &file.classes {
        let class_name = class.name.as_str();
        for def in members.iter().filter(|def| is_fixture(def)) {
            add_to_fixtures(scope, def, Within::class(class_name));
        }
        for hook in CLASS_SETUP_HOOKS {
            for (def, within) in file.methods(class_name, class_name, hook) {
                if is_fixture(&def) {
                    continue;
                }
                // The caller has read the hook the class defines itself.
                let replaced = if within.definer == within.test {
                    file.replaced_around(&def, within)
                } else {
                    file.replaced_by_all(vec![(def, within)])
                };
                if replaced.other {
                    scope.patching_classes.push(class_name.to_string());
                }
                scope.class_indirect.extend(
                    replaced
                        .stores
                        .into_iter()
                        .map(|store| (class_name.to_string(), store)),
                );
                // pytest calls no `setUp` of a class without a base.
                let called = matches!(hook, "setup_method" | "setup_class")
                    || matches!(hook, "setUp" | "setUpClass") && !class.bases.is_empty();
                if called && def.stands && file.skips(&def, within, SKIP_DEPTH) {
                    scope.skipping_classes.push(class_name.to_string());
                }
            }
        }
    }
    for stmt in statements {
        if matches!(
            stmt,
            Stmt::FunctionDef(_)
                | Stmt::AsyncFunctionDef(_)
                | Stmt::ClassDef(_)
                | Stmt::Import(_)
                | Stmt::ImportFrom(_)
        ) || runs_as_a_script(stmt)
        {
            continue;
        }
        let stmt = std::slice::from_ref(stmt);
        let mut replaced = file.replaced_by_all(file.called(stmt, &[], Within::default()));
        replaced.other |= file.silences_an_assertion(stmt, Within::default());
        scope.add_ambient_helpers(replaced);
    }
    scope.patching_classes.sort();
    scope.patching_classes.dedup();
    scope.skipping_classes.sort();
    scope.skipping_classes.dedup();
}

impl SubstitutionScope {
    fn add_ambient_helpers(&mut self, replaced: Replaced) {
        self.ambient_indirect.extend(replaced.stores);
        self.ambient |= replaced.other;
        self.ambient_other |= replaced.other;
    }
}

/// `if __name__ == "__main__":`, which no test runner enters.
fn runs_as_a_script(stmt: &Stmt) -> bool {
    let Stmt::If(node) = stmt else {
        return false;
    };
    let Expr::Compare(compare) = node.test.as_ref() else {
        return false;
    };
    node.orelse.is_empty()
        && matches!(compare.left.as_ref(), Expr::Name(name) if name.id.as_str() == "__name__")
}

impl<'a> File<'a> {
    fn read(source: &'a str, statements: &'a [Stmt], imports: &'a [PythonImport]) -> Self {
        let definitions = |suite: &'a [Stmt], rebound| -> Vec<Def<'a>> {
            suite
                .iter()
                .zip(nearest_fixture::definitions_that_stand(
                    source, suite, rebound,
                ))
                .filter_map(|(stmt, stands)| definition(stmt, stands))
                .collect()
        };
        Self {
            source,
            imports,
            module: statements,
            functions: definitions(statements, nearest_fixture::global_names(statements)),
            classes: statements
                .iter()
                .filter_map(|stmt| match stmt {
                    Stmt::ClassDef(class) => {
                        Some((class, definitions(&class.body, BTreeSet::new())))
                    }
                    _ => None,
                })
                .collect(),
        }
    }

    /// The definitions of `method` that a test of the class `test` finds from
    /// the class `start` on: its own, or else those of its nearest base in this
    /// file.
    fn methods(&self, test: &'a str, start: &'a str, method: &str) -> Found<'a> {
        let mut pending = vec![start];
        let mut seen = BTreeSet::new();
        while let Some(class) = pending.pop() {
            if !seen.insert(class) {
                continue;
            }
            let found: Found<'a> = self
                .classes
                .iter()
                .filter(|(node, _)| node.name.as_str() == class)
                .flat_map(|(_, members)| members)
                .filter(|def| def.name == method)
                .map(|def| {
                    let within = Within {
                        test: Some(test),
                        definer: Some(class),
                    };
                    (*def, within)
                })
                .collect();
            if !found.is_empty() {
                return found;
            }
            pending.extend(self.bases(class).into_iter().rev());
        }
        Vec::new()
    }

    /// The bases of `class` that its header names plainly.
    fn bases(&self, class: &str) -> Vec<&'a str> {
        self.classes
            .iter()
            .filter(|(node, _)| node.name.as_str() == class)
            .flat_map(|(node, _)| node.bases.iter())
            .filter_map(|base| match base {
                Expr::Name(base) => Some(base.id.as_str()),
                _ => None,
            })
            .collect()
    }

    /// The definitions of this file that `callee` names.
    fn definitions(&self, callee: &Expr, parameters: &[String], within: Within<'a>) -> Found<'a> {
        let attribute = match callee {
            Expr::Name(name) if !parameters.iter().any(|taken| taken == name.id.as_str()) => {
                return self
                    .functions
                    .iter()
                    .filter(|def| def.name == name.id.as_str())
                    .map(|def| (*def, Within::default()))
                    .collect();
            }
            Expr::Attribute(attribute) => attribute,
            _ => return Vec::new(),
        };
        let method = attribute.attr.as_str();
        match (attribute.value.as_ref(), within.test, within.definer) {
            (Expr::Name(receiver), Some(test), _)
                if matches!(receiver.id.as_str(), "self" | "cls") =>
            {
                self.methods(test, test, method)
            }
            (Expr::Name(receiver), ..) => self
                .classes
                .iter()
                .find(|(node, _)| node.name == receiver.id)
                .map(|(node, _)| self.methods(node.name.as_str(), node.name.as_str(), method))
                .unwrap_or_default(),
            (Expr::Call(call), Some(test), Some(definer)) if last_name(&call.func) == "super" => {
                self.bases(definer)
                    .into_iter()
                    .map(|base| self.methods(test, base, method))
                    .find(|found| !found.is_empty())
                    .unwrap_or_default()
            }
            _ => Vec::new(),
        }
    }

    /// What the helpers that `def` calls replace, and whether `def` or one of
    /// them silences an assertion method. The substitution forms of `def`
    /// itself are the caller's to read.
    fn replaced_around(&self, def: &Def, within: Within<'a>) -> Replaced {
        let mut replaced =
            self.replaced_by_all(self.called(def.body, &parameter_names(def.args), within));
        replaced.other |= self.silences_an_assertion(def.body, within);
        replaced
    }

    /// What `pending` and the helpers they call replace.
    fn replaced_by_all(&self, mut pending: Found<'a>) -> Replaced {
        let mut replaced = Replaced::default();
        let mut seen = BTreeSet::new();
        while let Some((def, within)) = pending.pop() {
            if !seen.insert(def.range.start()) {
                continue;
            }
            match self.replaced_by(&def) {
                Some(stores) => replaced.stores.extend(stores),
                None => replaced.other = true,
            }
            replaced.other |= self.silences_an_assertion(def.body, within);
            pending.extend(self.called(def.body, &parameter_names(def.args), within));
        }
        replaced
    }

    fn called(&self, body: &[Stmt], parameters: &[String], within: Within<'a>) -> Found<'a> {
        let mut later: Vec<TextRange> = Vec::new();
        let mut found = Vec::new();
        visit_exprs_in_statements(body, &mut |expr| {
            let Expr::Call(call) = expr else {
                return;
            };
            if AFTER_THE_TEST.contains(&last_name(&call.func)) {
                later.push(expr.range());
            }
            // The walk visits a call before its arguments.
            if !later.iter().any(|range| range.contains_range(expr.range())) {
                found.extend(self.definitions(&call.func, parameters, within));
            }
        });
        found
    }

    /// The attributes a helper replaces, or `None` when it replaces something
    /// this cannot name. Its own decorators apply only while it runs.
    fn replaced_by(&self, def: &Def) -> Option<Vec<AttributeStore>> {
        let imports = with_own_imports(self.imports, def.body);
        let base = usize::from(def.range.start());
        let mut text = text_for_range(self.source, def.range);
        for range in namespaces_read(def.body) {
            blank(&mut text, base, range);
        }
        let mut stores = Vec::new();
        let mut readable = true;
        visit_exprs_in_statements(def.body, &mut |expr| {
            let Expr::Call(call) = expr else {
                return;
            };
            if !sets_an_own_field(call) && !is_http_request(call) {
                let Some(Some(target)) = mock_site_target(call) else {
                    return;
                };
                let origins = match call.args.first() {
                    Some(Expr::Constant(_)) => BTreeSet::from([target.clone()]),
                    _ => origins(&imports, &target),
                };
                // The replaced thing is a local, or the script this is not.
                readable &= !origins.is_empty() && !target.starts_with("__main__.");
                let line = self
                    .source
                    .get(..usize::from(call.range().start()))
                    .map_or(1, |before| before.matches('\n').count() + 1);
                stores.extend(origins.into_iter().map(|origin| AttributeStore {
                    target: target.clone(),
                    origin,
                    line,
                    in_helper: true,
                }));
            }
            blank(&mut text, base, call.func.range());
        });
        let (assigned, rest) =
            without_attribute_stores(self.source, &text, base, def.body, &imports);
        if !assigned.is_empty() {
            text = rest;
            stores.extend(assigned.into_iter().map(|store| AttributeStore {
                in_helper: true,
                ..store
            }));
        }
        (readable && !text_substitutes(&[], &text, &imports)).then_some(stores)
    }

    /// Whether `body` puts a function that compares nothing in the place of an
    /// assertion method.
    fn silences_an_assertion(&self, body: &[Stmt], within: Within<'a>) -> bool {
        let mut found = false;
        visit_statements(body, &mut |stmt| {
            if let Stmt::Assign(assign) = stmt {
                found |= assign.targets.iter().any(|target| {
                    matches!(target, Expr::Attribute(attribute)
                        if attribute.attr.as_str().starts_with("assert"))
                }) && self.compares_nothing(&assign.value, within);
            }
        });
        visit_exprs_in_statements(body, &mut |expr| {
            if let Expr::Call(call) = expr
                && last_name(&call.func) == "addTypeEqualityFunc"
                && let [Expr::Name(compared), function] = call.args.as_slice()
                && is_builtin_value_type(compared.id.as_str())
            {
                found |= self.compares_nothing(function, within);
            }
        });
        found
    }

    /// A lambda, function of this file or mock that cannot fail: it calls
    /// nothing and neither asserts nor raises.
    fn compares_nothing(&self, function: &Expr, within: Within<'a>) -> bool {
        if let Expr::Lambda(lambda) = function {
            return !has_call(&lambda.body);
        }
        if let Expr::Call(call) = function {
            return matches!(last_name(&call.func), "Mock" | "MagicMock");
        }
        let definitions = self.definitions(function, &[], within);
        !definitions.is_empty()
            && definitions.iter().all(|(def, _)| {
                let mut may_fail = false;
                visit_exprs_in_statements(def.body, &mut |expr| {
                    may_fail |= matches!(expr, Expr::Call(_));
                });
                visit_statements(def.body, &mut |stmt| {
                    may_fail |= matches!(stmt, Stmt::Raise(_) | Stmt::Assert(_));
                });
                !may_fail
            })
    }

    /// Whether `def` skips on every run, itself or by calling a helper that
    /// does, `depth` helpers deep at most.
    fn skips(&self, def: &Def, within: Within<'a>, depth: usize) -> bool {
        let parameters = parameter_names(def.args);
        body_skips_through(def.body, &parameters, self.imports, self.module, &|value| {
            let (call, awaited) = match value {
                Expr::Await(awaited) => (awaited.value.as_ref(), true),
                other => (other, false),
            };
            let Expr::Call(call) = call else {
                return false;
            };
            let definitions = self.definitions(&call.func, &parameters, within);
            let [(helper, within)] = definitions.as_slice() else {
                return false;
            };
            // A generator runs nothing when called, a coroutine nothing until
            // it is awaited, and a decorator may keep either from running.
            depth > 0
                && helper.stands
                && helper.is_async == awaited
                && helper.decorators.iter().all(|decorator| {
                    matches!(decorator, Expr::Name(name)
                        if matches!(name.id.as_str(), "staticmethod" | "classmethod"))
                })
                && !text_for_range(self.source, helper.range).contains("yield")
                && self.skips(helper, *within, depth - 1)
        })
    }
}

/// Each `__dict__` that `body` only reads (`list(price.__dict__)`,
/// `price.__dict__.items()`), which replaces nothing. One that is stored,
/// passed on or changed is left out.
fn namespaces_read(body: &[Stmt]) -> Vec<TextRange> {
    let mut read = Vec::new();
    let mut reads = |expr: &Expr| {
        if let Expr::Attribute(attribute) = expr
            && attribute.attr.as_str() == "__dict__"
        {
            let end = attribute.range().end();
            let name = TextSize::of("__dict__");
            read.push(TextRange::new(end - name, end));
        }
    };
    visit_statements(body, &mut |stmt| match stmt {
        Stmt::For(each) => reads(&each.iter),
        Stmt::AsyncFor(each) => reads(&each.iter),
        _ => {}
    });
    visit_exprs_in_statements(body, &mut |expr| match expr {
        Expr::YieldFrom(each) => reads(&each.value),
        Expr::Compare(compare) => compare.comparators.iter().for_each(&mut reads),
        Expr::Subscript(subscript) if matches!(subscript.ctx, ExprContext::Load) => {
            reads(&subscript.value);
        }
        Expr::ListComp(each) => each.generators.iter().for_each(|each| reads(&each.iter)),
        Expr::SetComp(each) => each.generators.iter().for_each(|each| reads(&each.iter)),
        Expr::DictComp(each) => each.generators.iter().for_each(|each| reads(&each.iter)),
        Expr::GeneratorExp(each) => each.generators.iter().for_each(|each| reads(&each.iter)),
        Expr::Call(call) => match call.func.as_ref() {
            Expr::Attribute(method)
                if matches!(
                    method.attr.as_str(),
                    "copy" | "get" | "items" | "keys" | "values"
                ) =>
            {
                reads(&method.value);
            }
            Expr::Name(function)
                if matches!(
                    function.id.as_str(),
                    "dict" | "len" | "list" | "set" | "sorted" | "tuple"
                ) =>
            {
                call.args.iter().for_each(&mut reads);
            }
            _ => {}
        },
        _ => {}
    });
    read
}

/// `setattr(self, "rows", rows)`: a field of the test, not of a module, unless
/// it takes the place of an assertion method.
fn sets_an_own_field(call: &ExprCall) -> bool {
    matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == "setattr")
        && matches!(call.args.first(), Some(Expr::Name(name)) if name.id.as_str() == "self")
        && !matches!(call.args.get(1), Some(Expr::Constant(constant))
            if matches!(&constant.value, Constant::Str(name) if name.starts_with("assert")))
}

/// `self.client.patch("/items/1", data)`.
fn is_http_request(call: &ExprCall) -> bool {
    matches!(call.func.as_ref(), Expr::Attribute(callee)
        if callee.attr.as_str() == "patch"
            && expr_full_name(&callee.value).is_some_and(|name| http_client_receiver(&name)))
}

fn is_builtin_value_type(name: &str) -> bool {
    matches!(
        name,
        "int"
            | "float"
            | "complex"
            | "bool"
            | "str"
            | "bytes"
            | "bytearray"
            | "list"
            | "tuple"
            | "dict"
            | "set"
            | "frozenset"
    )
}

/// `c` of the callee `a.b.c`.
fn last_name(callee: &Expr) -> &str {
    match callee {
        Expr::Name(name) => name.id.as_str(),
        Expr::Attribute(attribute) => attribute.attr.as_str(),
        _ => "",
    }
}

fn has_call(expr: &Expr) -> bool {
    let mut found = false;
    walk_expr(expr, &mut |expr| found |= matches!(expr, Expr::Call(_)));
    found
}

/// Overwrite `range` of the file in `text`, which starts at `base`.
fn blank(text: &mut String, base: usize, range: TextRange) {
    let start = usize::from(range.start()).saturating_sub(base);
    let end = usize::from(range.end()).saturating_sub(base);
    if let Some(callee) = text.get(start..end) {
        let spaces = " ".repeat(callee.len());
        text.replace_range(start..end, &spaces);
    }
}

#[cfg(test)]
mod tests;

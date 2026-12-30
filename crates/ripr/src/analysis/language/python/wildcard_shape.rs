//! A wildcard display can distinguish two return shapes (#21970).
//! Keep the ordinary wildcard reading unless the same equality accepts
//! exactly one side of a complete return-line replacement.

use super::module_constants::{ModuleBindingFacts, walk_expr};
use super::module_value::{ModuleEdit, Value, names_may_differ, with_line_replaced};
use super::related_tests::{
    PythonRelatedCandidate, PythonRelationKind, import_source_module_matches_owner,
    owner_module_paths,
};
use super::source_utils::{SourceText, line_for_range_end, line_for_range_start};
use super::{
    PythonFramework, PythonImport, PythonOwner, PythonTest, constant_arithmetic, fixtures, oracles,
    owners_tests, source_facts, test_activation,
};
use crate::domain::{OracleKind, OracleStrength};
use rustpython_parser::ast::{CmpOp, Constant, Expr, Mod, Ranged, Stmt};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Text(String),
    Integer(i128),
}

#[derive(PartialEq, Eq)]
enum Shape {
    Dict(BTreeSet<Key>),
    List(usize),
    Tuple(usize),
    None,
}

/// Compare decoded keys without imposing insertion order. Reject duplicates,
/// unpacks and keys with potentially overlapping equality (e.g. True and 1).
fn display(expr: &Expr, member: impl Fn(&Expr) -> bool) -> Option<Shape> {
    match expr {
        Expr::List(list) if list.elts.iter().all(&member) => Some(Shape::List(list.elts.len())),
        Expr::Tuple(tuple) if tuple.elts.iter().all(&member) => {
            Some(Shape::Tuple(tuple.elts.len()))
        }
        Expr::Dict(dict) if dict.values.iter().all(&member) => {
            let mut keys = BTreeSet::new();
            for key in &dict.keys {
                let key = key.as_ref()?;
                if !fixtures::is_literal_argument(key) {
                    return None;
                }
                let key = match constant_arithmetic::run(key, &[])? {
                    // A lone escaped surrogate may be decoded as U+FFFD
                    // by this parser. CPython distinguishes the two.
                    Value::Str(s) if !s.contains(char::REPLACEMENT_CHARACTER) => Key::Text(s),
                    Value::Int(n) => Key::Integer(n),
                    _ => return None,
                };
                if !keys.insert(key) {
                    return None;
                }
            }
            Some(Shape::Dict(keys))
        }
        _ => None,
    }
}

fn is_none(expr: &Expr) -> bool {
    matches!(expr, Expr::Constant(c) if c.value == Constant::None)
}

/// A user-defined element on the left can reject ANY in its own __eq__.
/// Admit only scalar builtins and total arithmetic on the actual argument
/// literals. Even an apparently harmless call can name a local replacement.
fn returned(expr: &Expr, arguments: &[(String, Value)]) -> Option<Shape> {
    if is_none(expr) {
        return Some(Shape::None);
    }
    display(expr, |item| {
        let mut plain = true;
        walk_expr(item, &mut |node| {
            plain &= matches!(
                node,
                Expr::Name(_) | Expr::Constant(_) | Expr::BinOp(_) | Expr::UnaryOp(_)
            );
        });
        plain && (is_none(item) || constant_arithmetic::run(item, arguments).is_some())
    })
}

fn mock_import(i: &PythonImport) -> bool {
    matches!(
        (i.source_module.as_str(), i.imported.as_str()),
        ("unittest.mock", "ANY") | ("unittest", "mock") | ("", "unittest.mock" | "unittest")
    )
}

/// A relative import can normalize to a plausible dotted path without
/// actually having a package to resolve it from.
fn absolute_import(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Import(_) => true,
        Stmt::ImportFrom(i) => i.level.is_none_or(|level| level.to_u32() == 0),
        _ => false,
    }
}

/// Pytest can call an imported object or a class as setup before a test
/// runs. Even an alias of ANY can break collection under a reserved name.
fn runner_binding(name: &str) -> bool {
    super::admission::LIFECYCLE_HOOKS.contains(&name)
        || name.starts_with("pytest")
        || name.starts_with("test")
        || name.starts_with("__")
        || name == "load_tests"
}

/// Check the actual headers. A decorator like `@(lambda fn: ...)` can
/// replace a test or an owner even though it has no dotted name.
fn plain_module(source: &str, body: &[Stmt], tests: bool) -> bool {
    !names_may_differ(source)
        && body.iter().all(|s| match s {
            Stmt::Import(_) | Stmt::ImportFrom(_) => tests && absolute_import(s),
            Stmt::Expr(e) => matches!(e.value.as_ref(), Expr::Constant(_)),
            Stmt::FunctionDef(f) => {
                f.decorator_list.is_empty()
                    && !f.name.starts_with("__")
                    && (!tests || !f.name.starts_with("pytest"))
                    && (!tests
                        || !super::admission::LIFECYCLE_HOOKS.contains(&f.name.as_str())
                        || (f.args.posonlyargs.is_empty() && f.args.args.is_empty()))
                    && f.returns.is_none()
                    && f.type_params.is_empty()
                    && f.args.kwonlyargs.is_empty()
                    && f.args.vararg.is_none()
                    && f.args.kwarg.is_none()
                    && f.args
                        .posonlyargs
                        .iter()
                        .chain(&f.args.args)
                        .all(|arg| arg.default.is_none() && arg.def.annotation.is_none())
            }
            Stmt::ClassDef(c) if tests => {
                !runner_binding(c.name.as_str())
                    && c.decorator_list.is_empty()
                    && c.bases.is_empty()
                    && c.keywords.is_empty()
                    && c.type_params.is_empty()
                    && c.body
                        .iter()
                        .all(super::admission::literal_local_assignment)
            }
            _ => false,
        })
}

/// Exactly one module import can provide the owner. An unrelated import
/// can change a binding or fail before the assertion ever runs.
pub(super) fn test_scope(source: &str, body: &[Stmt], imports: &[PythonImport]) -> bool {
    imports.iter().filter(|i| !mock_import(i)).count() == 1
        && !imports.iter().any(|i| runner_binding(&i.alias))
        && plain_module(source, body, true)
}

/// Import admission already establishes that any required initializer was
/// read and looks inert. A coding declaration can make Python decode a
/// comment as executable code, or stop import before the assertion runs.
pub(super) fn plain_package_sources(file: &Path, sources: &HashMap<PathBuf, String>) -> bool {
    file.ancestors()
        .skip(1)
        .take_while(|dir| !dir.as_os_str().is_empty())
        .all(|dir| {
            sources
                .get(&dir.join("__init__.py"))
                .is_none_or(|source| !names_may_differ(source))
        })
}

/// The weak grade already checked wildcard scope. For positive evidence
/// also require a direct import that loads mock. An assignment alias, a
/// permissive matcher or just `import unittest` does not establish that.
pub(super) fn candidate(test: &PythonTest) -> bool {
    matches!(test.assertions.as_slice(), [a] if a.oracle_kind == OracleKind::RelationalCheck
        && a.oracle_strength == OracleStrength::Weak)
        && test
            .imports
            .iter()
            .any(|i| mock_import(i) && i.imported != "unittest")
}

fn imported_any(expr: &Expr, test: &PythonTest) -> bool {
    let Some(name) = oracles::plain_dotted_name(expr) else {
        return false;
    };
    test.imports
        .iter()
        .any(|i| match (i.source_module.as_str(), i.imported.as_str()) {
            ("unittest.mock", "ANY") => name == i.alias,
            ("unittest", "mock") | ("", "unittest.mock") => {
                name.strip_suffix(".ANY") == Some(i.alias.as_str())
            }
            ("", "unittest") => name.strip_suffix(".mock.ANY") == Some(i.alias.as_str()),
            _ => false,
        })
}

pub(super) struct Change {
    old: Expr,
    new: Expr,
}

/// Only the first statement can be a docstring. In particular, an f-string
/// can run arbitrary code before the return or assertion.
fn after_docstring(body: &[Stmt]) -> &[Stmt] {
    if let [Stmt::Expr(doc), rest @ ..] = body
        && let Expr::Constant(literal) = doc.value.as_ref()
        && matches!(literal.value, Constant::Str(_))
    {
        return rest;
    }
    body
}

impl Change {
    pub(super) fn read(
        edit: &ModuleEdit<'_>,
        owner: &PythonOwner,
        owners: &[PythonOwner],
    ) -> Option<Self> {
        if owner.name != owner.qualified_name || !owner.decorators.is_empty() {
            return None;
        }
        let module = owners
            .iter()
            .find(|o| o.is_module_owner() && o.file == owner.file)?;
        let writes = &module.foreign_writes;
        if writes.may_rebind(&owner.name, edit.file)
            || writes.may_rebind("__code__", edit.file)
            || writes.may_rebind("mock", Path::new("unittest.py"))
            || ["ANY", "__eq__", "__class__"]
                .iter()
                .any(|name| writes.may_rebind(name, Path::new("unittest/mock.py")))
        {
            return None;
        }
        let old = with_line_replaced(edit.new_source, edit.line, edit.old_line_text?)?;
        let read = |text: &str| {
            let Mod::Module(module) = source_facts::parse_module_result(edit.file, text).ok()?
            else {
                return None;
            };
            if !plain_module(text, &module.body, false) {
                return None;
            }
            let facts = ModuleBindingFacts::of(text, &module.body);
            if !facts.bound_once(&owner.name)
                || facts.may_assign_attribute("ANY")
                || facts.may_assign_attribute("mock")
                || facts.assigns_dunder()
            {
                return None;
            }
            let function = module.body.iter().find_map(|stmt| match stmt {
                Stmt::FunctionDef(f) if f.name.as_str() == owner.name => Some(f),
                _ => None,
            })?;
            let [Stmt::Return(ret)] = after_docstring(&function.body) else {
                return None;
            };
            let source = SourceText::new(text);
            if line_for_range_start(&source, function.range()) >= edit.line
                || matches!(function.body.first(), Some(Stmt::Expr(doc))
                    if line_for_range_end(&source, doc.range()) >= edit.line)
                || line_for_range_start(&source, ret.range()) != edit.line
                || line_for_range_end(&source, ret.range()) != edit.line
                || function
                    .args
                    .posonlyargs
                    .iter()
                    .chain(&function.args.args)
                    .map(|arg| arg.def.arg.as_str())
                    .ne(owner.parameters.iter().map(|p| p.name.as_str()))
            {
                return None;
            }
            ret.value.as_deref().cloned()
        };
        Some(Self {
            old: read(&old)?,
            new: read(edit.new_source)?,
        })
    }

    pub(super) fn resolve(
        &self,
        related: &PythonRelatedCandidate<'_>,
        owner: &PythonOwner,
    ) -> Option<PythonTest> {
        let test = related.test;
        let scope = &test.constant_rebinding;
        if !candidate(test)
            || !matches!(
                related.relation,
                PythonRelationKind::SyntacticCall | PythonRelationKind::ImportAliasCall
            )
            || test.framework != PythonFramework::Pytest
            || test.name != test.qualified_name
            // A warning in either module or a package initializer can abort
            // collection before this assertion runs, even in an uncalled def.
            || test.warning_may_fail
            || !test.decorators.is_empty()
            || !test.fixtures.is_empty()
            || test_activation::activation_control(test).is_some()
            || scope.edited_in_diff
            || scope.module_opaque
            || !scope.plain_wildcard_scope
            || scope.fixture_substitution
            || scope.assigns_attribute("ANY")
            || scope.assigns_attribute("mock")
            || scope.assigns_dunder_attribute()
        {
            return None;
        }
        let Mod::Module(module) =
            source_facts::parse_module_result(&test.file, &test.body_text).ok()?
        else {
            return None;
        };
        let [Stmt::FunctionDef(f)] = module.body.as_slice() else {
            return None;
        };
        let [imports @ .., Stmt::Assert(assertion)] = after_docstring(&f.body) else {
            return None;
        };
        if !f.args.posonlyargs.is_empty()
            || !f.args.args.is_empty()
            || assertion
                .msg
                .as_deref()
                .is_some_and(|msg| !matches!(msg, Expr::Constant(_)))
            || !imports.iter().all(absolute_import)
            || !owners_tests::collect_imports_from_statements(&test.file, imports)
                .iter()
                .all(mock_import)
        {
            return None;
        }
        let Expr::Compare(cmp) = assertion.test.as_ref() else {
            return None;
        };
        let ([CmpOp::Eq], [right]) = (cmp.ops.as_slice(), cmp.comparators.as_slice()) else {
            return None;
        };
        let (call, expected) = match (cmp.left.as_ref(), right) {
            (Expr::Call(call), side) | (side, Expr::Call(call)) => (call, side),
            _ => return None,
        };
        let Expr::Name(callee) = call.func.as_ref() else {
            return None;
        };
        // The class-replacement check also catches module walruses and
        // foreign writes that do not appear among ordinary local bindings.
        if scope.rebinds(callee.id.as_str())
            || scope.may_replace_class(callee.id.as_str())
            || scope.may_replace_class(&test.name)
            || !test.imports.iter().any(|i| {
                i.alias == callee.id.as_str()
                    && i.imported == owner.name
                    // A short src-layout spelling can require an unproved
                    // installation or search path. Require the full path.
                    && owner_module_paths(&owner.file).first() == Some(&i.source_module)
                    && import_source_module_matches_owner(i, owner, &test.file)
            })
            || !call.keywords.is_empty()
            || call.args.len() != owner.parameters.len()
            || !call.args.iter().all(fixtures::is_literal_argument)
        {
            return None;
        }
        let arguments = owner
            .parameters
            .iter()
            .zip(&call.args)
            .map(|(param, arg)| Some((param.name.clone(), constant_arithmetic::run(arg, &[])?)))
            .collect::<Option<Vec<_>>>()?;
        let expected = display(expected, |item| imported_any(item, test))?;
        if (returned(&self.old, &arguments)? == expected)
            == (returned(&self.new, &arguments)? == expected)
        {
            return None;
        }
        let mut resolved = test.clone();
        let [assertion] = resolved.assertions.as_mut_slice() else {
            return None;
        };
        assertion.oracle_kind = OracleKind::WholeObjectEquality;
        assertion.oracle_strength = OracleStrength::Strong;
        Some(resolved)
    }
}

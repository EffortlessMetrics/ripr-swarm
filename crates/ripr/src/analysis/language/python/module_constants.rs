//! Module-level named constants for Python predicate boundaries (#4227).
//!
//! `if amount >= DISCOUNT_THRESHOLD:` with `DISCOUNT_THRESHOLD = 10_000` at
//! module scope compares against a value static evidence can see, the way the
//! Rust (`value_resolution::named_constant`) and TypeScript adapters resolve a
//! same-file `const`. Python has no `const`, so a name counts as a constant
//! only when nothing in the module can rebind it:
//!
//! - it is bound exactly once at module scope, by a top-level `NAME = <literal>`
//!   or `NAME: T = <literal>` statement;
//! - no other module-scope statement binds it (assignment, augmented
//!   assignment, `for`/`with`/`except` target, import, `def`/`class`, `del`);
//! - no function or class body declares it `global`, no walrus (`:=`)
//!   anywhere in the module targets it, and no attribute assignment in the
//!   module names it (`alias.NAME = ...` through a self-import);
//! - the module has no star import, no module-scope `match`, and never names
//!   a dynamic namespace writer (`exec`, `globals`, `vars`, `locals`,
//!   `setattr`, `sys.modules`, `__dict__`), any of which can bind names static
//!   evidence cannot see.
//!
//! Anything else stays unresolved, so the boundary rule keeps failing closed.
//! A function owner additionally drops every constant its own scope shadows
//! (a parameter or any local binding of the same name), and sees none when it
//! nests a `def`, `class` or `lambda`: a changed line inside a nested scope is
//! attributed to the owner, and that scope may shadow the name.
//!
//! Test files carry the other half: [`python_test_rebinding`] records which
//! names a test cannot be trusted to hold at their imported value, and which
//! attributes the test file assigns (`pricing.DISCOUNT_THRESHOLD = 5`). A
//! workspace file that writes the test module's constant (`conftest.py`
//! doing `module.THRESHOLD = 49`) is recorded as a foreign attribute write
//! so boundary credit stays fail-closed (#11424).

use super::boundary::literal_value;
use super::source_facts::parse_module_result;
use super::source_utils::{SourceText, line_for_range_start, text_for_range};
use super::{PythonImport, PythonTest, expr_full_name};
use crate::analysis::language::python::rustpython_substrate::{Mode, Tok, lexer::lex};
use rustpython_parser::ast::{self, Expr, Ranged, Stmt};
use rustpython_parser::text_size::TextRange;
#[cfg(test)]
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod dynamic_module_import;
mod imported_patch;
mod module_stand_in;

mod spelled_names;
use spelled_names::names_spelled_as_data;

/// A module-scope name bound once to a scalar literal and never rebound.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct PythonModuleConstant {
    pub(super) name: String,
    /// Canonical literal text (`10_000` becomes `10000`).
    pub(super) value: String,
    pub(super) line: usize,
}

/// A test-class name bound once to a scalar literal (#21909).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct PythonClassConstant {
    pub(super) class_name: String,
    pub(super) name: String,
    pub(super) value: String,
}

/// Class constants and hook overrides recorded for one test module.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct PythonClassConstantFacts {
    pub(super) constants: Vec<PythonClassConstant>,
    /// `(class_name, attribute)` pairs a setup hook or `__init__` may replace on `self`.
    pub(super) instance_overrides: Vec<(String, String)>,
}

/// A write of `<module>.<attribute>` in one file (#11424).
///
/// `module` is the dotted import path (`tests.test_pricing`), or `*` when
/// the write names a module this walk cannot resolve. `attribute` is the
/// written name, or `*` when the call can name any attribute.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct PythonModuleAttributeWrite {
    pub(super) module: String,
    pub(super) attribute: String,
}

/// The module-scope literal constants of one parsed module.
pub(super) fn module_literal_constants(
    source: &SourceText<'_>,
    statements: &[Stmt],
) -> Vec<PythonModuleConstant> {
    let Some(stable) = StableNames::of(source, statements, false) else {
        return Vec::new();
    };
    statements
        .iter()
        .filter_map(|stmt| literal_assignment(source, stmt, false))
        .filter(|constant| stable.holds(&constant.name))
        .collect()
}

/// [`module_literal_constants`], also reading a constant bound to closed
/// integer arithmetic (`GB = 1024**3`) as the integer it computes
/// (`integer_expression.rs`, #17965). The owner facts use this reader, so a
/// guard `size < GB` resolves like `size < 1073741824`. The module-constant
/// edit pass keeps the literal-only reader: it replaces the changed literal
/// itself, which an expression does not have.
pub(super) fn module_constants_with_arithmetic(
    source: &SourceText<'_>,
    statements: &[Stmt],
) -> Vec<PythonModuleConstant> {
    let Some(stable) = StableNames::of(source, statements, false) else {
        return Vec::new();
    };
    statements
        .iter()
        .filter_map(|stmt| literal_assignment(source, stmt, true))
        .filter(|constant| stable.holds(&constant.name))
        .collect()
}

/// A module-scope `NAME = Callee(...)` (or `NAME: T = Callee(...)`) nothing in
/// the module rebinds: a module global holding the result of a call to a
/// dotted name (`SUBJECT = Target(1)`, `SUBJECT = rules.Target.make(1)`).
/// What the callee is stays for the reader to resolve against the test's own
/// imports (#18811).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct PythonModuleInstance {
    pub(super) name: String,
    /// Dotted callee text, `Target` or `rules.Target.make`.
    pub(super) callee: String,
}

/// A module-scope `class Sub(Base):` nothing in the module rebinds, with
/// exactly one plain dotted base, no decorator or class keyword, and a body
/// of only methods, `pass`, a docstring and plain attributes (#18811).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct PythonModuleSubclass {
    pub(super) name: String,
    /// Dotted base text, `Target` or `rules.Target`.
    pub(super) base: String,
    /// Every name the class body binds directly.
    pub(super) defined: Vec<String>,
}

/// Dotted name of a plain `Name` or `Name.attr...` chain; any call, subscript
/// or other expression in the chain reads as None.
fn plain_dotted_name(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(name) => Some(name.id.to_string()),
        Expr::Attribute(attribute) => plain_dotted_name(attribute.value.as_ref())
            .map(|prefix| format!("{prefix}.{}", attribute.attr)),
        _ => None,
    }
}

/// The module-scope instance globals and plain subclasses of one parsed
/// module that nothing in the module rebinds. Both empty when the module's
/// bindings cannot be enumerated.
pub(super) fn module_instance_facts(
    source: &SourceText<'_>,
    statements: &[Stmt],
) -> (Vec<PythonModuleInstance>, Vec<PythonModuleSubclass>) {
    let Some(stable) = StableNames::of(source, statements, false) else {
        return (Vec::new(), Vec::new());
    };
    let mut instances = Vec::new();
    let mut subclasses = Vec::new();
    for statement in statements {
        match statement {
            Stmt::Assign(assign) => {
                if let ([Expr::Name(name)], Expr::Call(call)) =
                    (assign.targets.as_slice(), assign.value.as_ref())
                    && stable.holds(name.id.as_str())
                    && let Some(callee) = plain_dotted_name(call.func.as_ref())
                {
                    instances.push(PythonModuleInstance {
                        name: name.id.to_string(),
                        callee,
                    });
                }
            }
            Stmt::AnnAssign(assign) => {
                if let (Expr::Name(name), Some(value)) =
                    (assign.target.as_ref(), assign.value.as_deref())
                    && let Expr::Call(call) = value
                    && stable.holds(name.id.as_str())
                    && let Some(callee) = plain_dotted_name(call.func.as_ref())
                {
                    instances.push(PythonModuleInstance {
                        name: name.id.to_string(),
                        callee,
                    });
                }
            }
            Stmt::ClassDef(class) => {
                if let Some(subclass) = plain_subclass(class)
                    && stable.holds(&subclass.name)
                {
                    subclasses.push(subclass);
                }
            }
            _ => {}
        }
    }
    (instances, subclasses)
}

/// The class when it has one plain dotted base, no decorator or keyword and a
/// body that binds only methods and plain non-dunder attributes (`__init__`
/// excepted): nothing else can change which method an instance runs.
fn plain_subclass(class: &ast::StmtClassDef) -> Option<PythonModuleSubclass> {
    if !class.decorator_list.is_empty() || !class.keywords.is_empty() {
        return None;
    }
    let [base] = class.bases.as_slice() else {
        return None;
    };
    let base = plain_dotted_name(base)?;
    let mut defined = Vec::new();
    for statement in &class.body {
        match statement {
            Stmt::FunctionDef(function) => defined.push(function.name.to_string()),
            Stmt::AsyncFunctionDef(function) => defined.push(function.name.to_string()),
            Stmt::Pass(_) => {}
            Stmt::Expr(expr) if matches!(expr.value.as_ref(), Expr::Constant(_)) => {}
            Stmt::Assign(assign) => {
                for target in &assign.targets {
                    let Expr::Name(name) = target else {
                        return None;
                    };
                    defined.push(name.id.to_string());
                }
            }
            Stmt::AnnAssign(assign) => {
                let Expr::Name(name) = assign.target.as_ref() else {
                    return None;
                };
                defined.push(name.id.to_string());
            }
            _ => return None,
        }
    }
    let dunder = |name: &String| name.starts_with("__") && name.ends_with("__");
    if defined
        .iter()
        .any(|name| dunder(name) && name != "__init__")
    {
        return None;
    }
    Some(PythonModuleSubclass {
        name: class.name.to_string(),
        base,
        defined,
    })
}

/// The module-scope names bound once to a call result (`response =
/// SimpleNamespace(status_code=200)`) and never rebound: objects a function
/// can mutate through an attribute write that a test imports and reads back.
/// The same no-rebinding conditions as [`module_literal_constants`] apply.
pub(super) fn module_object_bindings(source: &SourceText<'_>, statements: &[Stmt]) -> Vec<String> {
    let Some(stable) = StableNames::of(source, statements, false) else {
        return Vec::new();
    };
    statements
        .iter()
        .filter_map(|stmt| match stmt {
            Stmt::Assign(assign) => match (assign.targets.as_slice(), assign.value.as_ref()) {
                ([Expr::Name(name)], Expr::Call(_)) => Some(name.id.to_string()),
                _ => None,
            },
            _ => None,
        })
        .filter(|name| stable.holds(name))
        .collect()
}

/// The module-scope names that may not hold their single binding: bound
/// more than once at module scope (an import plus an assignment, `def`,
/// `del`, loop/`with`/`except` target), bound by a walrus or a `global`
/// declaration, or written as a module attribute in this file. `*` alone
/// when the module's bindings cannot be enumerated (a star import, a
/// module-scope `match`, or a dynamic namespace writer), so no imported
/// name is trusted (#14150).
///
/// The second list is empty unless the first is `*`: then it holds the names
/// the walk still sees bound again, so a reader that only needs to know that
/// some test may reach a function can tell `helper = other` from a file that
/// merely spells `object.__setattr__` (#21238).
pub(super) fn module_rebound_names(
    source: &str,
    statements: &[Stmt],
) -> (Vec<String>, Vec<String>) {
    let facts = ModuleBindingFacts::of(source, statements);
    let seen = facts.names_bound_again();
    if facts.opaque {
        (vec!["*".to_string()], seen)
    } else {
        (seen, Vec::new())
    }
}

/// Callback names in `setattr(obj, "field", callback)` that still have one
/// module binding (#19110). For value-reference disclosure only, treat a
/// literal store as `obj.field = callback`. The ordinary credit checks still
/// see `setattr` as a dynamic writer.
pub(super) fn literal_setattr_callbacks(source: &str, statements: &[Stmt]) -> BTreeSet<String> {
    let mut callbacks = BTreeSet::new();
    if !source.contains("setattr") {
        return callbacks;
    }
    let mut scanned = source.as_bytes().to_vec();
    let mut attributes = Vec::new();
    visit_exprs_in_statements(statements, &mut |expr| {
        if let Expr::Call(call) = expr
            && let Expr::Name(func) = call.func.as_ref()
            && func.id.as_str() == "setattr"
            && call.keywords.is_empty()
            && let [Expr::Name(_), field, Expr::Name(callback)] = call.args.as_slice()
            && let Some(attribute) = string_constant(field)
            && !attribute.starts_with("__")
            && let Some(bytes) = scanned.get_mut(usize::from(func.start())..usize::from(func.end()))
        {
            // Mask only this parsed callee. Every other writer, including
            // setattr with an unknown attribute, still makes the scan opaque.
            bytes.fill(b'_');
            attributes.push(attribute);
            callbacks.insert(callback.id.to_string());
        }
    });
    if !callbacks.is_empty() {
        let Ok(scanned) = std::str::from_utf8(&scanned) else {
            return BTreeSet::new();
        };
        let mut facts = ModuleBindingFacts::of(scanned, statements);
        facts.attributes.extend(attributes);
        callbacks.retain(|name| facts.unbound("setattr") && facts.bound_once(name));
    }
    callbacks
}

/// A module-scope `NAME = <value>` binding nothing in the module rebinds,
/// with the byte offset where its statement starts.
#[derive(Clone, Copy, Debug)]
pub(super) struct PythonModuleValue<'a> {
    pub(super) name: &'a str,
    pub(super) value: &'a Expr,
    pub(super) offset: usize,
}

/// The module-scope names a decorator may lean on (#10685).
#[derive(Clone, Debug, Default)]
pub(super) struct PythonModuleNames<'a> {
    /// Plain `NAME = <value>` bindings nothing rebinds.
    pub(super) values: Vec<PythonModuleValue<'a>>,
    /// Each enumerated binding is true if it is stable. None means the
    /// import-time walk could not enumerate this namespace.
    names: Option<std::collections::BTreeMap<String, bool>>,
}

impl PythonModuleNames<'_> {
    pub(super) fn holds(&self, name: &str) -> bool {
        self.names.as_ref().and_then(|names| names.get(name)) == Some(&true)
    }

    pub(super) fn binds(&self, name: &str) -> bool {
        self.names
            .as_ref()
            .is_some_and(|names| names.contains_key(name))
    }

    pub(super) fn absent_at(&self, name: &str, offset: usize) -> bool {
        !super::call_failure::builtin(name)
            && (self
                .names
                .as_ref()
                .is_some_and(|names| !names.contains_key(name))
                || self
                    .values
                    .iter()
                    .any(|v| v.name == name && v.offset > offset))
    }
}

/// The module-scope names bound once and never rebound, and the plain
/// `NAME = <value>` bindings among them. A decorator reads them (`@cases`,
/// `parametrize(NAMES, ...)`, an `import pytest as pt` root, #10685).
pub(super) fn module_stable_names<'a>(
    source: &SourceText<'_>,
    statements: &'a [Stmt],
) -> PythonModuleNames<'a> {
    let Some(stable) = StableNames::of(source, statements, true) else {
        return PythonModuleNames::default();
    };
    let values = statements
        .iter()
        .filter_map(|stmt| match stmt {
            Stmt::Assign(assign) => match assign.targets.as_slice() {
                [Expr::Name(name)] => Some(PythonModuleValue {
                    name: name.id.as_str(),
                    value: assign.value.as_ref(),
                    offset: usize::from(assign.range.start()),
                }),
                _ => None,
            },
            // `CASES: list[tuple[int, int]] = [...]` binds as the bare form does.
            Stmt::AnnAssign(assign) => match (assign.target.as_ref(), assign.value.as_deref()) {
                (Expr::Name(name), Some(value)) => Some(PythonModuleValue {
                    name: name.id.as_str(),
                    value,
                    offset: usize::from(assign.range.start()),
                }),
                _ => None,
            },
            _ => None,
        })
        .filter(|value| stable.holds(value.name))
        .collect();
    PythonModuleNames {
        names: Some(
            stable
                .counts
                .keys()
                .chain(&stable.globals)
                .chain(&stable.walrus)
                .map(|name| (name.clone(), stable.holds(name)))
                .collect(),
        ),
        values,
    }
}

/// Every name a class body binds in its own scope, nested `def` and `class`
/// names included, or None when the walk cannot enumerate them. A decorator
/// in a class body looks a name up there before the module.
pub(super) fn class_scope_names(body: &[Stmt]) -> Option<Vec<String>> {
    let mut bindings = ScopeBindings::default();
    collect_scope_bindings(body, &mut bindings);
    (!bindings.opaque).then_some(bindings.names)
}

/// The facts that decide whether a module-scope name can still be rebound.
struct StableNames {
    counts: std::collections::HashMap<String, usize>,
    globals: Vec<String>,
    attributes: Vec<String>,
    walrus: Vec<String>,
}

impl StableNames {
    /// None when the module binds names this walk cannot see. `import_time`
    /// is set only for reads a decorator makes when the module is imported;
    /// call-time reads (constants, object and table bindings) keep the
    /// whole-module writer scan because a test body can rewrite them.
    fn of(source: &SourceText<'_>, statements: &[Stmt], import_time: bool) -> Option<Self> {
        let mut bindings = ScopeBindings::default();
        collect_scope_bindings(statements, &mut bindings);
        // A decorator reads these names when the module is imported; a writer
        // inside a test body runs later, so only the rest of the module
        // counts (#11018).
        let scanned = if import_time {
            without_test_bodies(source, statements)
        } else {
            source.to_string()
        };
        if bindings.opaque || writes_namespace_dynamically(&scanned) {
            return None;
        }
        let mut globals = Vec::new();
        collect_global_declarations(statements, &mut globals);
        Some(Self {
            counts: bindings
                .counts()
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
            globals,
            // `alias.NAME = ...` can rebind the name through a self-import.
            // `statements` is the successful parse of `source`, so this reads
            // the same attributes `assigned_attributes(source)` would without
            // parsing the module again (#10441).
            attributes: assigned_attribute_names(statements),
            walrus: walrus_target_names(source)
                .into_iter()
                .map(str::to_string)
                .collect(),
        })
    }

    fn holds(&self, name: &str) -> bool {
        self.counts.get(name) == Some(&1)
            && !self.globals.iter().any(|global| global == name)
            && !self.attributes.iter().any(|attribute| attribute == name)
            && !self.walrus.iter().any(|target| target == name)
    }
}

/// `source` with the body of every `test*` function, every `test*` method of
/// a `Test*` class and every undecorated module-level helper blanked
/// (decorators, signatures and all other code stay). Such a body runs only when
/// something calls it, after every decorator in the module was applied, so a
/// namespace writer there cannot change what a decorator read at import.
/// Module scope, class bodies, fixtures, decorated functions and decorator
/// arguments are untouched, so those writers still count. A module that names
/// a `test*` function outside its own `def` (called at import, aliased, used
/// as a decorator or argument) keeps the whole-module scan (#11018). A helper
/// named that way keeps only its own body, and so does any helper that body
/// names in turn (#11144).
fn without_test_bodies(source: &str, statements: &[Stmt]) -> String {
    let mut ranges = Vec::new();
    let mut names: Vec<&str> = Vec::new();
    let mut helpers: Vec<(&str, (usize, usize))> = Vec::new();
    for statement in statements {
        match statement {
            Stmt::FunctionDef(function)
                if function.name.starts_with("test")
                    && !is_fixture(source, &function.decorator_list) =>
            {
                ranges.extend(body_range(&function.body));
                names.push(function.name.as_str());
            }
            Stmt::AsyncFunctionDef(function)
                if function.name.starts_with("test")
                    && !is_fixture(source, &function.decorator_list) =>
            {
                ranges.extend(body_range(&function.body));
                names.push(function.name.as_str());
            }
            // An undecorated module-level helper runs only when something
            // calls it. One that anything outside a blanked body names (a
            // call at import, an alias, an argument) keeps its body (#11144).
            Stmt::FunctionDef(function)
                if function.decorator_list.is_empty() && !function.name.starts_with("test") =>
            {
                helpers.extend(
                    body_range(&function.body).map(|range| (function.name.as_str(), range)),
                );
            }
            Stmt::AsyncFunctionDef(function)
                if function.decorator_list.is_empty() && !function.name.starts_with("test") =>
            {
                helpers.extend(
                    body_range(&function.body).map(|range| (function.name.as_str(), range)),
                );
            }
            Stmt::ClassDef(class) if class.name.starts_with("Test") => {
                for member in &class.body {
                    match member {
                        Stmt::FunctionDef(method)
                            if method.name.starts_with("test")
                                && !is_fixture(source, &method.decorator_list) =>
                        {
                            ranges.extend(body_range(&method.body));
                            names.push(method.name.as_str());
                        }
                        Stmt::AsyncFunctionDef(method)
                            if method.name.starts_with("test")
                                && !is_fixture(source, &method.decorator_list) =>
                        {
                            ranges.extend(body_range(&method.body));
                            names.push(method.name.as_str());
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    if ranges.is_empty() && helpers.is_empty() {
        return source.to_string();
    }
    // Whole statements are replaced byte for byte by spaces, so the text is
    // valid UTF-8; the fallback is only a guard.
    let blank = |helpers: &[(&str, (usize, usize))]| {
        let mut blanked = source.as_bytes().to_vec();
        for &(start, end) in ranges.iter().chain(helpers.iter().map(|(_, range)| range)) {
            let end = end.min(blanked.len());
            for byte in blanked.get_mut(start..end).unwrap_or_default() {
                if *byte != b'\n' {
                    *byte = b' ';
                }
            }
        }
        String::from_utf8(blanked).unwrap_or_else(|_| source.to_string())
    };
    // A helper named anywhere outside a blanked body keeps its body, and a
    // kept body can name another helper. Count words once and follow the
    // names a kept body adds, so the work stays linear in the module size.
    let mut blanked = blank(&helpers);
    let mut counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for word in words(&blanked) {
        *counts.entry(word).or_insert(0) += 1;
    }
    let mut by_name: std::collections::HashMap<&str, Vec<usize>> = std::collections::HashMap::new();
    for (index, (name, _)) in helpers.iter().enumerate() {
        by_name.entry(name).or_default().push(index);
    }
    let mut pending: Vec<usize> = helpers
        .iter()
        .enumerate()
        .filter(|(_, (name, _))| {
            counts.get(name).copied().unwrap_or(0) > by_name.get(name).map_or(0, Vec::len)
        })
        .map(|(index, _)| index)
        .collect();
    let mut kept = vec![false; helpers.len()];
    while let Some(index) = pending.pop() {
        if std::mem::replace(&mut kept[index], true) {
            continue;
        }
        let (start, end) = helpers[index].1;
        let body = source.get(start..end.min(source.len())).unwrap_or_default();
        for word in words(body) {
            let count = counts.entry(word).or_insert(0);
            *count += 1;
            // One mention per `def` of the name is the declaration itself.
            if let Some(indices) = by_name.get(word).filter(|found| *count > found.len()) {
                pending.extend(indices.iter().copied());
            }
        }
    }
    if kept.iter().any(|&keep| keep) {
        let mut index = 0;
        helpers.retain(|_| {
            index += 1;
            !kept[index - 1]
        });
        blanked = blank(&helpers);
    }
    // A test function named anywhere but its own `def` (called at import,
    // used as a decorator) may run before the decorators: scan everything.
    // Count the words once: a whole-word occurrence of an identifier is a word
    // equal to it, so this is the same test as scanning for each name without
    // a pass over the module per test (a module of N tests cost N scans). A
    // name with a character `words` splits on (Python allows identifier
    // characters that `char::is_alphanumeric` rejects, such as `\u{2118}`) is
    // not a word of its own, so it keeps the per-name scan.
    let named_outside_its_def = {
        let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
        let mut final_counts: std::collections::HashMap<&str, usize> =
            std::collections::HashMap::new();
        for word in words(&blanked) {
            *final_counts.entry(word).or_insert(0) += 1;
        }
        names.iter().any(|name| {
            if name.chars().all(is_word) {
                final_counts.get(name).copied().unwrap_or(0) > 1
            } else {
                identifier_offsets(&blanked, name).count() > 1
            }
        })
    };
    if named_outside_its_def {
        return source.to_string();
    }
    blanked
}

/// A `test*`-named function that a decorator spelling `fixture` makes a
/// fixture runs when a test requests it, not as a test; it is not blanked.
fn is_fixture(source: &str, decorators: &[Expr]) -> bool {
    decorators.iter().any(|decorator| {
        let range = decorator.range();
        source
            .get(usize::from(range.start())..usize::from(range.end()))
            .is_none_or(|text| text.contains("fixture"))
    })
}

fn body_range(body: &[Stmt]) -> Option<(usize, usize)> {
    let first = body.first()?;
    let last = body.last()?;
    Some((
        usize::from(first.range().start()),
        usize::from(last.range().end()),
    ))
}

/// How a module binds its names, for the conditional-definition and
/// module-value reads (#9423): whether a name is bound exactly once, with no
/// `global`, walrus or attribute replacement, no star import and no dynamic
/// namespace writer that could rebind it behind the walk's back.
pub(super) struct ModuleBindingFacts {
    counts: std::collections::HashMap<String, usize>,
    rebound: std::collections::HashSet<String>,
    attributes: std::collections::HashSet<String>,
    star_import: bool,
    opaque: bool,
}

impl ModuleBindingFacts {
    /// The module's binding facts over `statements`.
    pub(super) fn of(source: &str, statements: &[Stmt]) -> Self {
        let mut bindings = ScopeBindings::default();
        collect_scope_bindings(statements, &mut bindings);
        let mut globals = Vec::new();
        collect_global_declarations(statements, &mut globals);
        let mut counts = std::collections::HashMap::new();
        for name in bindings.names {
            *counts.entry(name).or_insert(0) += 1;
        }
        Self {
            counts,
            rebound: globals
                .into_iter()
                .chain(walrus_target_names(source).into_iter().map(str::to_string))
                .collect(),
            attributes: assigned_attribute_names(statements).into_iter().collect(),
            star_import: bindings.opaque,
            opaque: bindings.opaque || writes_namespace_dynamically(source),
        }
    }

    /// Every name bound other than once at module scope, by a walrus or a
    /// `global` declaration, or written as a module attribute. Sorted, unique.
    fn names_bound_again(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .counts
            .iter()
            .filter(|(_, count)| **count != 1)
            .map(|(name, _)| name.clone())
            .collect();
        names.extend(self.rebound.iter().cloned());
        names.extend(self.attributes.iter().cloned());
        names.sort();
        names.dedup();
        names
    }

    /// Whether `name` is bound exactly once at module scope and nothing in
    /// the module can rebind it.
    pub(super) fn bound_once(&self, name: &str) -> bool {
        !self.opaque
            && !self.rebound.contains(name)
            && !self.may_assign_attribute(name)
            && self.counts.get(name) == Some(&1)
    }

    /// Whether a builtin name is untouched by this module's bindings or writes.
    pub(super) fn unbound(&self, name: &str) -> bool {
        !self.opaque
            && !self.rebound.contains(name)
            && !self.may_assign_attribute(name)
            && !self.counts.contains_key(name)
    }

    /// Whether the module binds `name` at its own scope, or may rebind it by
    /// a walrus, a `global` declaration, a star import or an attribute write.
    pub(super) fn binds_or_rebinds(&self, name: &str) -> bool {
        self.star_import
            || self.rebound.contains(name)
            || self.attributes.contains(name)
            || self.attributes.contains("*")
            || self.counts.contains_key(name)
    }

    /// Whether a builtin name stays the builtin even in a module that may write
    /// its namespace: such a write has to spell the name as data. `source` is
    /// the text these facts were read from.
    pub(super) fn never_replaces(&self, source: &str, name: &str) -> bool {
        !self.star_import
            && !self.rebound.contains(name)
            && !self.attributes.contains(name)
            && !self.attributes.contains("*")
            && !self.counts.contains_key(name)
            && !names_spelled_as_data(source)
                .iter()
                .any(|spelled| spelled == name)
    }

    /// Whether an attribute may be replaced, even with its receiver still bound.
    pub(super) fn may_assign_attribute(&self, name: &str) -> bool {
        self.opaque || self.attributes.contains(name) || self.attributes.contains("*")
    }

    /// Whether a walrus or `global` anywhere in the module may bind `name`,
    /// including into a class namespace, or the module is opaque.
    pub(super) fn may_rebind(&self, name: &str) -> bool {
        self.opaque || self.rebound.contains(name)
    }

    /// Whether the module assigns a dunder attribute (`X.__new__ = ...`),
    /// which can change what a class builds or looks up (#9226).
    pub(super) fn assigns_dunder(&self) -> bool {
        self.opaque
            || self.attributes.iter().any(|attribute| {
                attribute == "*"
                    || (attribute.len() > 4
                        && attribute.starts_with("__")
                        && attribute.ends_with("__"))
            })
    }
}

/// The constants still visible inside a function owner: those its parameters
/// and local bindings do not shadow. `body_text` is the function's source,
/// used only to catch a walrus binding inside it.
pub(super) fn constants_visible_in_function(
    constants: &[PythonModuleConstant],
    args: &ast::Arguments,
    body: &[Stmt],
    body_text: &str,
) -> Vec<PythonModuleConstant> {
    if constants.is_empty()
        || contains_nested_scope(body)
        || mentions_identifier(body_text, "lambda")
    {
        return Vec::new();
    }
    let Some(locals) = function_scope_names(args, body) else {
        return Vec::new();
    };
    let walrus = walrus_target_names(body_text);
    constants
        .iter()
        .filter(|constant| {
            !locals.contains(&constant.name) && !walrus.contains(constant.name.as_str())
        })
        .cloned()
        .collect()
}

/// The names a function body binds itself: its parameters, locals and walrus
/// targets, so a module name spelled in it may refer to a local. None when the
/// body nests a scope or lambda, or binds names the walk cannot enumerate.
pub(super) fn function_bound_names(
    args: &ast::Arguments,
    body: &[Stmt],
    body_text: &str,
) -> Option<Vec<String>> {
    if contains_nested_scope(body) || mentions_identifier(body_text, "lambda") {
        return None;
    }
    let mut names = function_scope_names(args, body)?;
    names.extend(
        walrus_target_names(body_text)
            .into_iter()
            .map(str::to_string),
    );
    Some(names)
}

/// [`function_bound_names`] for an owner that may define closures (#18096):
/// the names its own scope binds, nested function and class names included,
/// with each nested scope left unread. None when a `global` or `nonlocal`
/// declaration could let a nested scope rebind an owner name, or when the
/// scope binds names the walk cannot enumerate.
pub(super) fn closure_owner_scope_names(
    args: &ast::Arguments,
    body: &[Stmt],
    body_text: &str,
) -> Option<Vec<String>> {
    if mentions_identifier(body_text, "nonlocal") || mentions_identifier(body_text, "global") {
        return None;
    }
    let mut names = function_scope_names(args, body)?;
    names.extend(
        walrus_target_names(body_text)
            .into_iter()
            .map(str::to_string),
    );
    Some(names)
}

/// Whether an owner that may define closures may bind `name` in its own
/// scope: [`closure_owner_scope_names`] with walrus targets read from the
/// text even where one sits in a branch test (#21643). True when the answer
/// cannot be read.
pub(super) fn closure_owner_may_bind(
    args: &ast::Arguments,
    body: &[Stmt],
    body_text: &str,
    name: &str,
) -> bool {
    if mentions_identifier(body_text, "nonlocal") || mentions_identifier(body_text, "global") {
        return true;
    }
    let mut locals = ScopeBindings::default();
    collect_scope_bindings(body, &mut locals);
    locals.unenumerable
        || locals.names.iter().any(|bound| bound == name)
        || args
            .posonlyargs
            .iter()
            .chain(&args.args)
            .chain(&args.kwonlyargs)
            .map(|arg| &arg.def)
            .chain(args.vararg.as_deref())
            .chain(args.kwarg.as_deref())
            .any(|arg| arg.arg.as_str() == name)
        || walrus_target_names(body_text).contains(name)
}

/// What a test file can do to a module constant's value, for one test.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct PythonTestRebinding {
    /// Names the test cannot be trusted to hold at their imported value: its
    /// own parameters and locals. Names its module binds more than once are in
    /// `module_names`; [`Self::rebinds`] reads both.
    pub(super) names: Vec<String>,
    /// Names the test's module binds more than once (an import later replaced
    /// by `fee = ...` or `def fee`) or any function declares `global`. Kept
    /// apart from `names` so a function-local import of an owner is not
    /// mistaken for a module-level replacement (#8247).
    /// Shared by every test of the module: a per-test copy made a file with N
    /// tests hold N copies of N names (quadratic memory and sort time).
    pub(super) module_names: Arc<Vec<String>>,
    /// The imported names this test calls after its module replaced them for
    /// good, when the test can read nothing but those calls; empty for every
    /// other test (`module_stand_in.rs`, #21626).
    #[serde(default)]
    pub(super) module_stand_ins: Vec<String>,
    /// Every name the test's module binds at least once (imports, `def`,
    /// `class`, assignments, loop and `with` targets), so a builtin it replaces
    /// is visible even when bound a single time.
    pub(super) module_bound: Arc<Vec<String>>,
    /// Names last bound by a plain top-level assignment to a literal.
    #[serde(default)]
    pub(super) noncallable_literals: Arc<Vec<String>>,
    /// The module's bindings cannot be enumerated (a star import, a dynamic
    /// namespace writer, a module-scope `match`): no builtin name is trusted.
    pub(super) module_opaque: bool,
    /// Names the code of the test's own file outside its tests may replace
    /// (#22176, `bound_receiver_guard/replacing_setup.rs`).
    #[serde(default)]
    pub(super) setup_replacements: Arc<super::bound_receiver_guard::SetupReplacements>,
    /// Attribute names the test file assigns anywhere (`pricing.LIMIT = 5`),
    /// plus `*` when it names a dynamic namespace writer (`setattr`,
    /// `sys.modules`, ...); either can rewrite another module's constant at
    /// runtime.
    pub(super) attributes: Arc<Vec<String>>,
    /// The test or its module binds names this walk cannot enumerate, so no
    /// name is trusted.
    pub(super) opaque: bool,
    /// The test's file is also changed in this diff, so its assertions may
    /// have been written for the new value (`module_value.rs`, #9423).
    pub(super) edited_in_diff: bool,
    /// Code outside the test function may run at the owner implicitly (#5491
    /// `missing_input` fails closed on it): an autouse fixture, `pytestmark`,
    /// a setup or teardown hook, a module-level call, or a `conftest.py` on
    /// the directory chain that declares a fixture or hook. Decided by
    /// existence, never by reading what that code calls. Also set for a test
    /// that can name a definition of its own file when that file defines a
    /// function with an assertion-like name or an ordinary test-class method
    /// (`admission::mark_helper_reach`, #19567).
    pub(super) implicit_reach: bool,
    /// The setup half of `implicit_reach` (#19567): code the runner executes
    /// around the test without the test body naming it (an autouse fixture,
    /// `pytestmark`, a setup or teardown hook, a `pytest_*` hook, a plugin,
    /// a star import, a module-level effect, a fixture-declaring
    /// `conftest.py`). It leaves out the per-test helper half of
    /// `implicit_reach`. For rules that ask whether setup can change a value
    /// before the test's own lines.
    #[serde(default)]
    pub(super) setup_reach: bool,
    /// The helper half of `implicit_reach` is set for helper calls alone that
    /// this test now holds as statements: as rewritten, it names no definition
    /// of its own file, or that file defines no other helper (`helper_inline`,
    /// #22204).
    #[serde(default)]
    pub(super) helper_reach_inlined: bool,
    /// `helper_reach_inlined` holds only because a function that nothing runs
    /// was left out; taken back with that reading (`unrun_function_reading`).
    #[serde(default)]
    pub(super) helper_reach_unrun_only: bool,
    /// A module `def`/`class` header (decorator, default, annotation, base) or
    /// a conditional import can run code at import (#10040 `no_call_path`).
    pub(super) header_reach: bool,
    /// A decorator or class keyword can replace the method the runner sees.
    #[serde(default)]
    pub(super) class_may_replace_methods: bool,
    /// One import and one argument-free test with no definition-time
    /// expressions; only bounded dunder truthiness consumes this fact.
    pub(super) plain_test_module: bool,
    /// A fixture, setup hook or class decorator that reaches the test
    /// substitutes the owner or its module (`fixture_substitution.rs`), so the
    /// test may assert on a stand-in rather than the changed code. Filled by
    /// the workspace pass.
    pub(super) fixture_substitution: bool,
    /// The attribute stores around the test (`attribute_store.rs`, #20401).
    // Always recomputed from the workspace after loading per-file facts.
    #[serde(skip)]
    pub(super) around_stores: super::attribute_store::AroundStores,
    /// The test requests monkeypatch and its inspected fixture scope leaves the builtin in place.
    // Always recomputed from the workspace after loading per-file facts.
    #[serde(skip)]
    pub(super) builtin_monkeypatch: bool,
    /// The test module's own scalar-literal constants: bound once at module
    /// scope, never `global`-rebound or attribute-assigned (#10707). Shared by
    /// every test of the module.
    #[serde(default)]
    pub(super) module_constants: Arc<Vec<PythonModuleConstant>>,
    /// Module-scope names bound once to an explicit `pytest.approx(..., rel=`
    /// / `abs=` band (#17967). Shared by every test of the module.
    #[serde(default)]
    pub(super) module_approx_bands: Arc<Vec<PythonModuleConstant>>,
    /// Attribute names another workspace file assigns on this test's module
    /// (`conftest.py` doing `module.TH = 49`), or `*` when a write cannot
    /// name the module or attribute (#11424). Empty until the workspace pass.
    #[serde(default)]
    pub(super) foreign_attributes: Arc<Vec<String>>,
    /// Changed files that print, and whose output code of this test's file may
    /// read (`print_readers::mark_output_reads`).
    // Always recomputed from the workspace after loading per-file facts.
    #[serde(skip)]
    pub(super) reads_output_of: Arc<Vec<PathBuf>>,
    /// Test helpers this test's file imports, and `conftest.py` files above it,
    /// that capture what other code prints (same pass).
    #[serde(skip)]
    pub(super) capturing_helpers: Arc<Vec<PathBuf>>,
    /// Names this test's file imports whose workspace file is read and
    /// captures no output (same pass).
    #[serde(skip)]
    pub(super) quiet_imports: Arc<Vec<String>>,
    /// Every name the test's file spells outside its test functions and
    /// import statements: module scope, class bodies, `setUp`, helpers
    /// (#16973 review). `None` when not read, which reads as unknown. Shared
    /// by every test of the module.
    #[serde(default)]
    pub(super) outside_test_names: Option<Arc<Vec<String>>>,
    /// The same without the bodies of helpers whose every call in this file
    /// was written into its tests (`helper_inline`, #22204). `None` when there
    /// is no such helper. Another file may still call one.
    #[serde(default)]
    pub(super) names_outside_read_helpers: Option<Arc<Vec<String>>>,
    /// What `names_outside_read_helpers` was before the bodies of functions
    /// that nothing runs were left out too (#22204). Something outside the
    /// file may run one: a `python_functions` setting, or another file that
    /// names this one. The list then falls back to this.
    #[serde(default)]
    pub(super) names_outside_called_helpers: Option<Arc<Vec<String>>>,
    /// Every part of a module or name that an import statement of the file
    /// spells, at any depth, relative ones resolved: `tests`, `test_core` and
    /// `verify` for `from .test_core import verify` in `tests/` (#22204).
    /// Shared by every test of the module.
    #[serde(default)]
    pub(super) import_parts: Arc<Vec<String>>,
    /// The module's own instance globals (`SUBJECT = Target()`), bound once
    /// and never rebound (#18811). Shared by every test of the module.
    #[serde(default)]
    pub(super) module_instances: Arc<Vec<PythonModuleInstance>>,
    /// The module's own plain single-base classes, bound once (#18811).
    /// Shared by every test of the module.
    #[serde(default)]
    pub(super) module_subclasses: Arc<Vec<PythonModuleSubclass>>,
    /// Names the test's file binds outside its test functions to code a test
    /// can run (#19567 review): a `def`, a `class`, or a module- or
    /// class-level assignment whose value is not a plain literal (an alias,
    /// a lambda, `staticmethod(f)`, a list of helpers). A test that mentions
    /// one may run setup the file defines. Shared by every test of the module.
    #[serde(default)]
    pub(super) helper_names: Arc<Vec<String>>,
    /// A function the test's file defines outside its tests is named outside
    /// any function body (a hook alias, a decorator argument, a module list),
    /// so it can run without a test naming it (#19567 review). True when the
    /// file cannot be read.
    #[serde(default)]
    pub(super) helpers_wired: bool,
    /// Names the module rewrites by a route that is not a plain rebinding
    /// statement: an assigned attribute (`mod.Stats = Other`), or, when the
    /// module writes its namespace dynamically, any name the file spells as a
    /// keyword (`globals().update(Stats=...)`) or in a string
    /// (`globals()["Stats"] = ...`, `patch("m.Stats")`), less a mention in an
    /// expected repr or a message where every write spells its target
    /// (#22161). Shared by every test of the module (#19072).
    #[serde(default)]
    pub(super) rewritten_names: Arc<Vec<String>>,
    /// The module binds names the walk cannot enumerate (a star import or a
    /// module-scope `match`), so any imported name may have been replaced.
    #[serde(default)]
    pub(super) unenumerable_bindings: bool,
    /// The module's own `NAME = TestClient(app)` clients that nothing in the
    /// module replaces and no fixture that runs in this test can patch
    /// (#20397). Empty until read, which identifies no application.
    #[serde(default)]
    pub(super) module_route_clients: Arc<Vec<super::route_client::ModuleRouteClient>>,
    /// Scalar constants bound on test classes in this module (#21909).
    #[serde(default)]
    pub(super) class_constants: Arc<Vec<PythonClassConstant>>,
    /// Class hook/instance stores that may override a class constant on `self`.
    #[serde(default)]
    pub(super) class_constant_overrides: Arc<Vec<(String, String)>>,
}

impl PythonTestRebinding {
    /// Whether the body of a function that nothing in the file runs was left
    /// out of `names_outside_read_helpers` (#22204).
    pub(super) fn leaves_unrun_functions_out(&self) -> bool {
        self.helper_reach_unrun_only
            || (self.names_outside_read_helpers.is_some()
                && self.names_outside_read_helpers != self.names_outside_called_helpers)
    }

    /// Reads those bodies again: something outside the file may run one.
    pub(super) fn read_unrun_functions_again(&mut self) {
        self.names_outside_read_helpers = self.names_outside_called_helpers.clone();
        if std::mem::take(&mut self.helper_reach_unrun_only) {
            self.helper_reach_inlined = false;
        }
    }

    /// Whether the test may see `name` at a value other than its import.
    pub(super) fn rebinds(&self, name: &str) -> bool {
        self.opaque
            || self.names.iter().any(|bound| bound == name)
            || self.module_names.iter().any(|bound| bound == name)
    }

    /// Whether the test's module rebinds `name` after, or besides, importing it.
    pub(super) fn module_rebinds(&self, name: &str) -> bool {
        self.module_names.iter().any(|bound| bound == name)
    }

    /// Whether the test's module may replace what the imported class name
    /// `name` builds after the import: a rebinding statement, an unenumerable
    /// binding, or a write that names it (#19072).
    pub(super) fn may_replace_class(&self, name: &str) -> bool {
        self.unenumerable_bindings
            || self.module_rebinds(name)
            || self.rewritten_names.iter().any(|written| written == name)
            || self
                .foreign_attributes
                .iter()
                .any(|written| written == name)
    }

    /// Whether another workspace file imports this test's module, and so can
    /// reach its module-level objects (#20397 review).
    pub(super) fn imported_by_another_file(&self) -> bool {
        self.foreign_attributes
            .iter()
            .any(|attribute| attribute == IMPORTED_BY_ANOTHER_FILE)
    }

    pub(super) fn class_constant_instance_overridden(
        &self,
        class_name: &str,
        attribute: &str,
    ) -> bool {
        self.class_constant_overrides.iter().any(|(class, attr)| {
            (class == class_name || class == "*") && (attr == attribute || attr == "*")
        })
    }

    /// Whether the test file may assign attribute `name` on another module,
    /// or another workspace file assigns it on this test's module (#11424).
    pub(super) fn assigns_attribute(&self, name: &str) -> bool {
        self.attributes
            .iter()
            .chain(self.foreign_attributes.iter())
            .any(|attribute| attribute == name || attribute == "*")
    }

    /// Whether the test file, or a workspace write on its module, may assign
    /// a dunder attribute (`Rates.__getattribute__ = ...`), which can change
    /// what a class builds or looks up.
    pub(super) fn assigns_dunder_attribute(&self) -> bool {
        self.attributes
            .iter()
            .chain(self.foreign_attributes.iter())
            .any(|attribute| {
                attribute == "*"
                    || (attribute.len() > 4
                        && attribute.starts_with("__")
                        && attribute.ends_with("__"))
            })
    }
}

/// Rebinding facts from one test function's own scope: its parameters and
/// locals. [`with_module_rebinding`] adds the facts of its module.
pub(super) fn python_test_rebinding(
    args: &ast::Arguments,
    body: &[Stmt],
    body_text: &str,
) -> PythonTestRebinding {
    let locals = function_scope_names(args, body);
    PythonTestRebinding {
        opaque: locals.is_none() || contains_nested_scope(body) || body_text.contains(":="),
        names: locals.unwrap_or_default(),
        module_names: Arc::default(),
        module_stand_ins: Vec::new(),
        module_bound: Arc::default(),
        noncallable_literals: Arc::default(),
        module_opaque: false,
        setup_replacements: Arc::default(),
        attributes: Arc::default(),
        edited_in_diff: false,
        implicit_reach: false,
        setup_reach: false,
        helper_reach_inlined: false,
        helper_reach_unrun_only: false,
        header_reach: false,
        class_may_replace_methods: false,
        plain_test_module: false,
        fixture_substitution: false,
        around_stores: Default::default(),
        builtin_monkeypatch: false,
        module_constants: Arc::default(),
        module_approx_bands: Arc::default(),
        foreign_attributes: Arc::default(),
        reads_output_of: Arc::default(),
        capturing_helpers: Arc::default(),
        quiet_imports: Arc::default(),
        outside_test_names: None,
        names_outside_read_helpers: None,
        names_outside_called_helpers: None,
        import_parts: Arc::default(),
        module_instances: Arc::default(),
        module_subclasses: Arc::default(),
        helper_names: Arc::default(),
        helpers_wired: false,
        rewritten_names: Arc::default(),
        unenumerable_bindings: false,
        module_route_clients: Arc::default(),
        class_constants: Arc::default(),
        class_constant_overrides: Arc::default(),
    }
}

/// Keep the final unconditional literal assignment even when it replaces
/// an import. A later conditional write or other binding clears that proof.
fn final_literal_names(statements: &[Stmt], globals: &[String], source: &str) -> Vec<String> {
    let mut literals = std::collections::BTreeSet::new();
    for statement in statements {
        let mut writes = ScopeBindings::default();
        collect_scope_bindings(std::slice::from_ref(statement), &mut writes);
        for name in writes.names {
            literals.remove(name.as_str());
        }
        if let Stmt::Assign(assign) = statement
            && matches!(assign.value.as_ref(), Expr::Constant(_))
        {
            for target in &assign.targets {
                if let Expr::Name(n) = target {
                    literals.insert(n.id.to_string());
                }
            }
        }
    }
    for name in globals {
        literals.remove(name);
    }
    for name in walrus_target_names(source) {
        literals.remove(name);
    }
    literals.into_iter().collect()
}

/// Add one test module's facts to each of its tests: names the module binds
/// more than once or any of its functions declares `global`, attributes it
/// assigns, and constructs that bind names the walk cannot enumerate.
/// Computed once per module.
pub(super) fn with_module_rebinding(
    source: &SourceText<'_>,
    statements: &[Stmt],
    module_constants: &[PythonModuleConstant],
    module_approx_bands: &[PythonModuleConstant],
    tests: &mut [PythonTest],
) {
    if tests.is_empty() {
        return;
    }
    let mut module = ScopeBindings::default();
    collect_scope_bindings(statements, &mut module);
    let dynamic = writes_namespace_dynamically(source);
    let plain_test_module = super::dunder_truthiness::plain_test_module(statements);
    // A `global NAME` in any function (an autouse fixture, a helper) can
    // rebind an imported name before another test in the module runs.
    let mut globals = Vec::new();
    collect_global_declarations(statements, &mut globals);
    let counts = module.counts();
    let rebound: Vec<&String> = module
        .names
        .iter()
        .filter(|name| counts.get(name.as_str()).is_some_and(|&count| count > 1))
        .chain(globals.iter())
        .collect();
    let mut attributes = assigned_attribute_names(statements);
    if dynamic {
        // Keep the explicit assignments for rules that require a named write.
        attributes.insert(0, "*".to_string());
    }
    // Built once and shared: these are the same for every test of the module.
    let mut module_names: Vec<String> = rebound.iter().map(|name| (*name).clone()).collect();
    module_names.sort();
    module_names.dedup();
    let module_names = Arc::new(module_names);
    let mut stand_ins_called = if module.opaque || dynamic {
        Vec::new()
    } else {
        module_stand_in::stand_ins_called(source, statements, &counts, &globals, &attributes, tests)
    }
    .into_iter();
    // `collect_scope_bindings` does not record `:=` targets, and a module
    // statement such as `if TypeError := Exception: pass` binds a module
    // name. Every walrus target in the source is counted as bound: a
    // function-local one only makes a consumer decline (#13869).
    let mut module_bound = module.names.clone();
    module_bound.extend(walrus_target_names(source).into_iter().map(str::to_string));
    module_bound.sort();
    module_bound.dedup();
    let module_bound = Arc::new(module_bound);
    let attributes = Arc::new(attributes);
    let noncallable_literals = Arc::new(final_literal_names(statements, &globals, source));
    let module_constants = Arc::new(module_constants.to_vec());
    let module_approx_bands = Arc::new(module_approx_bands.to_vec());
    let (module_instances, module_subclasses) = module_instance_facts(source, statements);
    let module_instances = Arc::new(module_instances);
    let module_subclasses = Arc::new(module_subclasses);
    let class_facts = class_constant_facts(source, statements);
    let class_constants = Arc::new(class_facts.constants);
    let class_constant_overrides = Arc::new(class_facts.instance_overrides);
    let mut rewritten_names = assigned_attribute_names(statements);
    // A module-scope walrus (`(Stats := Other)`, also inside an `if` test or
    // a comprehension) rebinds the module name; the scan cannot place a
    // walrus by scope, so any target counts and a local one only declines.
    rewritten_names.extend(walrus_target_names(source).into_iter().map(str::to_string));
    if dynamic {
        rewritten_names.extend(names_spelled_as_data(source));
    }
    rewritten_names.sort();
    rewritten_names.dedup();
    let rewritten_names = Arc::new(rewritten_names);
    for test in tests {
        let rebinding = &mut test.constant_rebinding;
        rebinding.module_instances = Arc::clone(&module_instances);
        rebinding.module_subclasses = Arc::clone(&module_subclasses);
        rebinding.class_constants = Arc::clone(&class_constants);
        rebinding.class_constant_overrides = Arc::clone(&class_constant_overrides);
        rebinding.module_constants = Arc::clone(&module_constants);
        rebinding.module_approx_bands = Arc::clone(&module_approx_bands);
        rebinding.noncallable_literals = Arc::clone(&noncallable_literals);
        rebinding.opaque |= module.opaque || dynamic;
        rebinding.names.sort();
        rebinding.names.dedup();
        rebinding.module_names = Arc::clone(&module_names);
        rebinding.module_stand_ins = stand_ins_called.next().unwrap_or_default();
        rebinding.module_opaque = module.opaque || dynamic;
        rebinding.unenumerable_bindings = module.opaque;
        rebinding.rewritten_names = Arc::clone(&rewritten_names);
        rebinding.plain_test_module = plain_test_module;
        rebinding.module_bound = Arc::clone(&module_bound);
        rebinding.attributes = Arc::clone(&attributes);
    }
}

/// Record, per test, the attributes other workspace files assign on that
/// test's module so a test-module constant another file rewrote is not
/// credited (#11424).
pub(super) fn apply_foreign_module_attribute_writes(
    tests: &mut [PythonTest],
    writes_by_file: &[(PathBuf, Vec<PythonModuleAttributeWrite>)],
) {
    if tests.is_empty() || writes_by_file.iter().all(|(_, writes)| writes.is_empty()) {
        return;
    }
    // Index the writes by (module, attribute) once so each test looks up the
    // few modules it can be imported as. Scanning every write for every test
    // cost tests x writes (django: seconds per check). Two distinct writer
    // files per key are enough: a test excludes at most its own file.
    let mut index: HashMap<&str, HashMap<&str, Vec<&Path>>> = HashMap::new();
    for (file, writes) in writes_by_file {
        for write in writes {
            let files = index
                .entry(write.module.as_str())
                .or_default()
                .entry(write.attribute.as_str())
                .or_default();
            if files.len() < 2 && !files.contains(&file.as_path()) {
                files.push(file.as_path());
            }
        }
    }
    let mut prefix_index: Vec<(&str, Vec<&Path>)> = Vec::new();
    for (file, writes) in writes_by_file {
        for write in writes {
            if write.attribute != IMPORTED_BY_LITERAL_PREFIX {
                continue;
            }
            if let Some(entry) = prefix_index
                .iter_mut()
                .find(|(prefix, _)| *prefix == write.module.as_str())
            {
                if entry.1.len() < 2 && !entry.1.contains(&file.as_path()) {
                    entry.1.push(file.as_path());
                }
            } else {
                prefix_index.push((write.module.as_str(), vec![file.as_path()]));
            }
        }
    }
    for test in tests {
        let modules = test_module_import_paths(&test.file);
        let mut attributes: Vec<String> = Vec::new();
        for module in modules.iter().map(String::as_str).chain(["*"]) {
            let Some(by_attribute) = index.get(module) else {
                continue;
            };
            for (attribute, files) in by_attribute {
                if files.iter().any(|file| *file != test.file.as_path()) {
                    attributes.push((*attribute).to_string());
                }
            }
        }
        for module in modules.iter().map(String::as_str) {
            for (prefix, files) in &prefix_index {
                if module_matches_import_literal_prefix(module, prefix)
                    && files.iter().any(|file| *file != test.file.as_path())
                {
                    attributes.push(IMPORTED_BY_ANOTHER_FILE.to_string());
                    break;
                }
            }
        }
        if attributes.is_empty() {
            continue;
        }
        attributes.sort();
        attributes.dedup();
        test.constant_rebinding.foreign_attributes = Arc::new(attributes);
    }
}

/// Literal `__all__` entries under each package path for star-import expansion.
pub(super) fn package_star_export_modules<'a>(
    sources: impl IntoIterator<Item = (&'a PathBuf, &'a String)>,
) -> std::collections::BTreeMap<String, Vec<String>> {
    use super::reexports::literal_export_statements;
    use super::source_facts::parse_module_result;
    use rustpython_parser::ast::Mod;
    let mut map = std::collections::BTreeMap::new();
    for (path, source) in sources.into_iter() {
        if path.file_name().and_then(|name| name.to_str()) != Some("__init__.py") {
            continue;
        }
        let Ok(Mod::Module(module)) = parse_module_result(path, source) else {
            continue;
        };
        let Some((_, names)) = literal_export_statements(&module.body) else {
            continue;
        };
        for package in super::related_tests::owner_module_paths(path) {
            let exports: &mut Vec<String> = map.entry(package.clone()).or_default();
            for name in &names {
                let submodule = format!("{package}.{name}");
                if !exports.contains(&submodule) {
                    exports.push(submodule);
                }
            }
        }
    }
    map
}

/// After per-file writes are collected, add package-star reach: `from tests
/// import *` with `tests/__init__.py` binding `__all__ = ["test_app"]` can
/// load `tests.test_app` the same way an explicit import (#21644).
pub(super) fn expand_star_import_module_reach(
    writes_by_file: &mut [(PathBuf, Vec<PythonModuleAttributeWrite>)],
    package_star_exports: &std::collections::BTreeMap<String, Vec<String>>,
) {
    if package_star_exports.is_empty() {
        return;
    }
    for (_, writes) in writes_by_file.iter_mut() {
        let mut extra = Vec::new();
        for write in writes.iter() {
            if write.attribute != STAR_IMPORTED_BY_ANOTHER_FILE {
                continue;
            }
            let Some(exports) = package_star_exports.get(&write.module) else {
                continue;
            };
            for module in exports {
                extra.push(PythonModuleAttributeWrite {
                    module: module.clone(),
                    attribute: IMPORTED_BY_ANOTHER_FILE.to_string(),
                });
            }
        }
        writes.extend(extra);
        writes.sort_by(|left, right| {
            left.module
                .cmp(&right.module)
                .then_with(|| left.attribute.cmp(&right.attribute))
        });
        writes.dedup();
    }
}

/// Stands in a foreign attribute list for "another file imports this module".
pub(super) const IMPORTED_BY_ANOTHER_FILE: &str = "<imported>";
/// Star-import reach marker expanded through package `__all__` (#21644).
pub(super) const STAR_IMPORTED_BY_ANOTHER_FILE: &str = "<star-imported>";
/// Dynamic `import_module` with a literal start (`"tests." + name`) (#21644).
pub(super) const IMPORTED_BY_LITERAL_PREFIX: &str = "<imported-prefix>";

/// Writes of `<module>.<attr>` in `statements`: attribute assignment,
/// `setattr(<mod>, "NAME", ...)`, and `monkeypatch.setattr` (#11424).
pub(super) fn module_attribute_writes(
    file: &Path,
    statements: &[Stmt],
    imports: &[PythonImport],
) -> Vec<PythonModuleAttributeWrite> {
    let mut writes = Vec::new();
    collect_attribute_assignment_writes(statements, imports, &mut writes);
    visit_exprs_in_statements(statements, &mut |expr| {
        if let Expr::Call(call) = expr {
            collect_setattr_write(call, imports, &mut writes);
        }
    });
    // #20397 review: a file that imports a module can reach every object in
    // it (`from test_main import client` then `client.__init__(fake)`), which
    // no attribute write shows. Record the import under a marker no
    // identifier can equal; only readers that ask for it see it.
    let mut modules: Vec<String> = Vec::new();
    let mut star_modules: Vec<String> = Vec::new();
    for import in imports {
        modules.push(imported_module_path(import));
        modules.push(import.source_module.clone());
    }
    // An import inside a function, an `if`, a `try` or a `with` reaches the
    // module the same way, and the top-level import list does not hold it.
    visit_statements(statements, &mut |stmt| match stmt {
        Stmt::Import(import) => {
            modules.extend(import.names.iter().map(|alias| alias.name.to_string()));
        }
        Stmt::ImportFrom(import) => {
            let mut source = import
                .module
                .as_ref()
                .map(|module| module.to_string())
                .unwrap_or_default();
            if source.is_empty()
                && import.names.iter().any(|alias| alias.name.as_str() == "*")
                && let Some(package) = star_import_source_module(file, import.level)
            {
                source = package;
            }
            let has_star = import.names.iter().any(|alias| alias.name.as_str() == "*");
            // A star import names its source module only: `*` as a module
            // would stand for every module and withhold every test's client.
            for alias in import
                .names
                .iter()
                .filter(|alias| alias.name.as_str() != "*")
            {
                modules.push(alias.name.to_string());
                if !source.is_empty() {
                    modules.push(format!("{source}.{}", alias.name));
                }
            }
            if has_star && !source.is_empty() {
                star_modules.push(source);
            } else if !source.is_empty() {
                modules.push(source);
            }
        }
        _ => {}
    });
    let dynamic_reach = dynamic_module_import::collect_dynamic_import_reach(statements, imports);
    modules.extend(dynamic_reach.modules);
    // `sys.modules[...]` keys and `mock.patch("module.attr")` name attribute
    // writes; dynamic import calls are collected above in source order.
    visit_exprs_in_statements(statements, &mut |expr| {
        modules.extend(dynamic_module_import::sys_modules_literal_keys(expr));
        let Expr::Call(call) = expr else {
            return;
        };
        let Some(func) = expr_full_name(call.func.as_ref()) else {
            return;
        };
        if (func == "patch" || func.ends_with(".patch"))
            && let Some(path) = call
                .args
                .first()
                .and_then(dynamic_module_import::concat_string_constant)
            && let Some((module, attribute)) = dotted_module_and_attr(&path)
        {
            writes.push(PythonModuleAttributeWrite { module, attribute });
        }
    });
    modules.sort();
    modules.dedup();
    for module in modules {
        let module = module.trim_start_matches('.').to_string();
        if !module.is_empty() {
            writes.push(PythonModuleAttributeWrite {
                module,
                attribute: IMPORTED_BY_ANOTHER_FILE.to_string(),
            });
        }
    }
    for module in star_modules {
        if module.is_empty() {
            continue;
        }
        writes.push(PythonModuleAttributeWrite {
            module,
            attribute: STAR_IMPORTED_BY_ANOTHER_FILE.to_string(),
        });
    }
    for prefix in dynamic_reach.literal_prefixes {
        if prefix.is_empty() {
            continue;
        }
        writes.push(PythonModuleAttributeWrite {
            module: prefix,
            attribute: IMPORTED_BY_LITERAL_PREFIX.to_string(),
        });
    }
    writes.sort_by(|left, right| {
        left.module
            .cmp(&right.module)
            .then_with(|| left.attribute.cmp(&right.attribute))
    });
    writes.dedup();
    writes
}

/// Import paths under which a test file can be the target of `<mod>.NAME`.
/// The full repository-relative path is first; a `src`/`lib` layout root
/// also yields the path below it, matching [`super::related_tests::owner_module_paths`].
/// The file stem is last so `import test_pricing` in a pytest rootdir still
/// names `tests/test_pricing.py`.
fn module_matches_import_literal_prefix(module: &str, prefix: &str) -> bool {
    if prefix.is_empty() {
        return false;
    }
    module.starts_with(prefix) && module.len() > prefix.len()
}

fn star_import_source_module(
    file: &Path,
    level: Option<rustpython_parser::ast::Int>,
) -> Option<String> {
    let level = level.map(|level| level.to_u32())?;
    if level == 0 {
        return None;
    }
    let paths = super::related_tests::owner_module_paths(file);
    let full = paths.first()?;
    let mut parts: Vec<&str> = full.split('.').filter(|part| !part.is_empty()).collect();
    if file.file_name().and_then(|name| name.to_str()) != Some("__init__.py") {
        parts.pop()?;
    }
    let up = level as usize - 1;
    if up > parts.len() {
        return None;
    }
    let keep = parts.len() - up;
    if keep == 0 {
        return None;
    }
    Some(parts[..keep].join("."))
}

fn test_module_import_paths(file: &Path) -> Vec<String> {
    let paths = super::related_tests::owner_module_paths(file);
    let Some(stem) = file.file_stem().and_then(|stem| stem.to_str()) else {
        return paths;
    };
    if stem == "__init__" || paths.iter().any(|path| path == stem) {
        return paths;
    }
    let mut paths = paths;
    paths.push(stem.to_string());
    paths
}

fn collect_attribute_assignment_writes(
    statements: &[Stmt],
    imports: &[PythonImport],
    out: &mut Vec<PythonModuleAttributeWrite>,
) {
    assigned_attribute_targets(statements, &|attribute| {
        let module = resolve_module_expr(attribute.value.as_ref(), imports)?;
        Some(format!("{module}\0{}", attribute.attr))
    })
    .into_iter()
    .for_each(|encoded| {
        if let Some((module, attribute)) = encoded.split_once('\0') {
            out.push(PythonModuleAttributeWrite {
                module: module.to_string(),
                attribute: attribute.to_string(),
            });
        }
    });
}

fn collect_setattr_write(
    call: &ast::ExprCall,
    imports: &[PythonImport],
    out: &mut Vec<PythonModuleAttributeWrite>,
) {
    let Some(func) = expr_full_name(call.func.as_ref()) else {
        return;
    };
    if func != "setattr" && !func.ends_with(".setattr") {
        return;
    }
    match call.args.as_slice() {
        [] => out.push(PythonModuleAttributeWrite {
            module: "*".to_string(),
            attribute: "*".to_string(),
        }),
        [target] => match string_constant(target) {
            Some(path) => push_dotted_write(&path, out),
            None => out.push(PythonModuleAttributeWrite {
                module: "*".to_string(),
                attribute: "*".to_string(),
            }),
        },
        [target, second, ..] => {
            if let Some(path) = string_constant(target) {
                if let Some(attribute) = string_constant(second) {
                    out.push(PythonModuleAttributeWrite {
                        module: path,
                        attribute,
                    });
                } else {
                    push_dotted_write(&path, out);
                }
                return;
            }
            let Some(module) = resolve_module_expr(target, imports) else {
                return;
            };
            out.push(PythonModuleAttributeWrite {
                module,
                attribute: string_constant(second).unwrap_or_else(|| "*".to_string()),
            });
        }
    }
}

fn push_dotted_write(path: &str, out: &mut Vec<PythonModuleAttributeWrite>) {
    match dotted_module_and_attr(path) {
        Some((module, attribute)) => out.push(PythonModuleAttributeWrite { module, attribute }),
        None => out.push(PythonModuleAttributeWrite {
            module: "*".to_string(),
            attribute: "*".to_string(),
        }),
    }
}

pub(super) fn dotted_module_and_attr(path: &str) -> Option<(String, String)> {
    let (module, attribute) = path.rsplit_once('.')?;
    if module.is_empty() || attribute.is_empty() {
        return None;
    }
    Some((module.to_string(), attribute.to_string()))
}

pub(super) fn string_constant(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Constant(constant) => match &constant.value {
            ast::Constant::Str(text) => Some(text.clone()),
            _ => None,
        },
        _ => None,
    }
}

fn resolve_module_expr(expr: &Expr, imports: &[PythonImport]) -> Option<String> {
    match expr {
        Expr::Name(_) | Expr::Attribute(_) => {
            let name = expr_full_name(expr)?;
            Some(resolve_imported_module(&name, imports).unwrap_or(name))
        }
        _ => None,
    }
}

fn resolve_imported_module(name: &str, imports: &[PythonImport]) -> Option<String> {
    for import in imports {
        let path = imported_module_path(import);
        if import.alias == name || import.imported == name || path == name {
            return Some(path);
        }
        if let Some(rest) = name
            .strip_prefix(&import.alias)
            .and_then(|rest| rest.strip_prefix('.'))
        {
            return Some(if path.is_empty() {
                rest.to_string()
            } else {
                format!("{path}.{rest}")
            });
        }
        if !path.is_empty()
            && let Some(rest) = name
                .strip_prefix(&path)
                .and_then(|rest| rest.strip_prefix('.'))
        {
            return Some(format!("{path}.{rest}"));
        }
    }
    None
}

fn imported_module_path(import: &PythonImport) -> String {
    if import.source_module.is_empty() || import.imported == "*" {
        if import.source_module.is_empty() {
            import.imported.clone()
        } else {
            import.source_module.clone()
        }
    } else {
        format!("{}.{}", import.source_module, import.imported)
    }
}

pub(super) fn visit_exprs_in_statements(statements: &[Stmt], visit: &mut impl FnMut(&Expr)) {
    visit_statements(statements, &mut |stmt| visit_statement_exprs(stmt, visit));
}

/// Visit the expressions `stmt` itself holds: a compound statement's header,
/// not the statements of its nested blocks.
pub(super) fn visit_statement_exprs(stmt: &Stmt, visit: &mut impl FnMut(&Expr)) {
    match stmt {
        Stmt::FunctionDef(function) => {
            for decorator in &function.decorator_list {
                walk_expr(decorator, visit);
            }
            walk_arguments(&function.args, visit);
            if let Some(returns) = &function.returns {
                walk_expr(returns, visit);
            }
        }
        Stmt::AsyncFunctionDef(function) => {
            for decorator in &function.decorator_list {
                walk_expr(decorator, visit);
            }
            walk_arguments(&function.args, visit);
            if let Some(returns) = &function.returns {
                walk_expr(returns, visit);
            }
        }
        Stmt::ClassDef(class) => {
            for decorator in &class.decorator_list {
                walk_expr(decorator, visit);
            }
            for base in &class.bases {
                walk_expr(base, visit);
            }
            for keyword in &class.keywords {
                walk_expr(&keyword.value, visit);
            }
        }
        Stmt::Assign(assign) => {
            for target in &assign.targets {
                walk_expr(target, visit);
            }
            walk_expr(&assign.value, visit);
        }
        Stmt::AnnAssign(assign) => {
            walk_expr(&assign.target, visit);
            walk_expr(&assign.annotation, visit);
            if let Some(value) = assign.value.as_deref() {
                walk_expr(value, visit);
            }
        }
        Stmt::AugAssign(assign) => {
            walk_expr(&assign.target, visit);
            walk_expr(&assign.value, visit);
        }
        Stmt::For(stmt) => {
            walk_expr(&stmt.target, visit);
            walk_expr(&stmt.iter, visit);
        }
        Stmt::AsyncFor(stmt) => {
            walk_expr(&stmt.target, visit);
            walk_expr(&stmt.iter, visit);
        }
        Stmt::While(stmt) => walk_expr(&stmt.test, visit),
        Stmt::If(stmt) => walk_expr(&stmt.test, visit),
        Stmt::With(stmt) => {
            for item in &stmt.items {
                walk_expr(&item.context_expr, visit);
                if let Some(vars) = &item.optional_vars {
                    walk_expr(vars, visit);
                }
            }
        }
        Stmt::AsyncWith(stmt) => {
            for item in &stmt.items {
                walk_expr(&item.context_expr, visit);
                if let Some(vars) = &item.optional_vars {
                    walk_expr(vars, visit);
                }
            }
        }
        Stmt::Raise(stmt) => {
            if let Some(exc) = &stmt.exc {
                walk_expr(exc, visit);
            }
            if let Some(cause) = &stmt.cause {
                walk_expr(cause, visit);
            }
        }
        Stmt::Assert(stmt) => {
            walk_expr(&stmt.test, visit);
            if let Some(msg) = &stmt.msg {
                walk_expr(msg, visit);
            }
        }
        Stmt::Expr(stmt) => walk_expr(&stmt.value, visit),
        Stmt::Return(stmt) => {
            if let Some(value) = &stmt.value {
                walk_expr(value, visit);
            }
        }
        Stmt::Delete(stmt) => {
            for target in &stmt.targets {
                walk_expr(target, visit);
            }
        }
        Stmt::Match(stmt) => walk_expr(&stmt.subject, visit),
        _ => {}
    }
}

pub(super) fn walk_arguments(args: &ast::Arguments, visit: &mut impl FnMut(&Expr)) {
    for default in args
        .posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs)
        .filter_map(|arg| arg.default.as_deref())
    {
        walk_expr(default, visit);
    }
    if let Some(vararg) = &args.vararg
        && let Some(annotation) = vararg.annotation.as_deref()
    {
        walk_expr(annotation, visit);
    }
    if let Some(kwarg) = &args.kwarg
        && let Some(annotation) = kwarg.annotation.as_deref()
    {
        walk_expr(annotation, visit);
    }
}

pub(super) fn walk_expr(expr: &Expr, visit: &mut impl FnMut(&Expr)) {
    visit(expr);
    match expr {
        Expr::BoolOp(bool_op) => {
            for value in &bool_op.values {
                walk_expr(value, visit);
            }
        }
        Expr::NamedExpr(named) => {
            walk_expr(&named.target, visit);
            walk_expr(&named.value, visit);
        }
        Expr::BinOp(bin_op) => {
            walk_expr(&bin_op.left, visit);
            walk_expr(&bin_op.right, visit);
        }
        Expr::UnaryOp(unary) => walk_expr(&unary.operand, visit),
        Expr::Lambda(lambda) => walk_expr(&lambda.body, visit),
        Expr::IfExp(if_exp) => {
            walk_expr(&if_exp.test, visit);
            walk_expr(&if_exp.body, visit);
            walk_expr(&if_exp.orelse, visit);
        }
        Expr::Dict(dict) => {
            for key in dict.keys.iter().flatten() {
                walk_expr(key, visit);
            }
            for value in &dict.values {
                walk_expr(value, visit);
            }
        }
        Expr::Set(set) => {
            for value in &set.elts {
                walk_expr(value, visit);
            }
        }
        Expr::ListComp(list_comp) => {
            walk_expr(&list_comp.elt, visit);
            walk_comprehensions(&list_comp.generators, visit);
        }
        Expr::SetComp(set_comp) => {
            walk_expr(&set_comp.elt, visit);
            walk_comprehensions(&set_comp.generators, visit);
        }
        Expr::DictComp(dict_comp) => {
            walk_expr(&dict_comp.key, visit);
            walk_expr(&dict_comp.value, visit);
            walk_comprehensions(&dict_comp.generators, visit);
        }
        Expr::GeneratorExp(generator) => {
            walk_expr(&generator.elt, visit);
            walk_comprehensions(&generator.generators, visit);
        }
        Expr::Await(await_expr) => walk_expr(&await_expr.value, visit),
        Expr::Yield(yield_expr) => {
            if let Some(value) = &yield_expr.value {
                walk_expr(value, visit);
            }
        }
        Expr::YieldFrom(yield_expr) => walk_expr(&yield_expr.value, visit),
        Expr::Compare(compare) => {
            walk_expr(&compare.left, visit);
            for comparator in &compare.comparators {
                walk_expr(comparator, visit);
            }
        }
        Expr::Call(call) => {
            walk_expr(&call.func, visit);
            for arg in &call.args {
                walk_expr(arg, visit);
            }
            for keyword in &call.keywords {
                walk_expr(&keyword.value, visit);
            }
        }
        Expr::FormattedValue(formatted) => {
            walk_expr(&formatted.value, visit);
            if let Some(format_spec) = &formatted.format_spec {
                walk_expr(format_spec, visit);
            }
        }
        Expr::JoinedStr(joined) => {
            for value in &joined.values {
                walk_expr(value, visit);
            }
        }
        Expr::Attribute(attribute) => walk_expr(&attribute.value, visit),
        Expr::Subscript(subscript) => {
            walk_expr(&subscript.value, visit);
            walk_expr(&subscript.slice, visit);
        }
        Expr::Starred(starred) => walk_expr(&starred.value, visit),
        Expr::List(list) => {
            for value in &list.elts {
                walk_expr(value, visit);
            }
        }
        Expr::Tuple(tuple) => {
            for value in &tuple.elts {
                walk_expr(value, visit);
            }
        }
        Expr::Slice(slice) => {
            if let Some(lower) = &slice.lower {
                walk_expr(lower, visit);
            }
            if let Some(upper) = &slice.upper {
                walk_expr(upper, visit);
            }
            if let Some(step) = &slice.step {
                walk_expr(step, visit);
            }
        }
        Expr::Constant(_) | Expr::Name(_) => {}
    }
}

fn walk_comprehensions(generators: &[ast::Comprehension], visit: &mut impl FnMut(&Expr)) {
    for comprehension in generators {
        walk_expr(&comprehension.target, visit);
        walk_expr(&comprehension.iter, visit);
        for guard in &comprehension.ifs {
            walk_expr(guard, visit);
        }
    }
}

/// Names a function body binds in its own scope (not its parameters), or
/// None when the body binds names the walk cannot enumerate or defines a
/// nested function or class (#4612 review).
pub(super) fn body_bound_names(body: &[Stmt]) -> Option<Vec<String>> {
    let mut bindings = ScopeBindings::default();
    collect_scope_bindings(body, &mut bindings);
    (!bindings.opaque && !contains_nested_scope(body)).then_some(bindings.names)
}

/// A local constructor receiver is not stable after another binding in its
/// scope. Reuse the scope collector's repeated names (including delete/loop/with
/// targets), and the shared pattern walker for captures the constant collector
/// deliberately represents as opaque. Global declarations also abandon a local
/// receiver. The caller supplies the parsed function suite, without its wrapper.
pub(super) fn body_rebinds_name(body: &[Stmt], name: &str) -> bool {
    let mut bindings = ScopeBindings::default();
    collect_scope_bindings(body, &mut bindings);
    let mut rebound = false;
    visit_statements_while(body, &mut |stmt| {
        match stmt {
            Stmt::Global(global) => {
                rebound |= global.names.iter().any(|bound| bound.as_str() == name)
            }
            Stmt::Match(statement) => {
                for case in &statement.cases {
                    rebound |= super::sink_alignment::pattern_binds_name(&case.pattern, name);
                    // The constant collector stops at a match as opaque. Its
                    // suites still share the local receiver's scope.
                    collect_scope_bindings(&case.body, &mut bindings);
                }
            }
            _ => {}
        }
        !matches!(
            stmt,
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
        )
    });
    rebound
        || bindings
            .names
            .iter()
            .filter(|bound| bound.as_str() == name)
            .count()
            > 1
}

/// Parameters plus every name bound in a function's own scope, or None when
/// the scope binds names the walk cannot enumerate.
fn function_scope_names(args: &ast::Arguments, body: &[Stmt]) -> Option<Vec<String>> {
    let mut locals = ScopeBindings::default();
    collect_scope_bindings(body, &mut locals);
    if locals.opaque {
        return None;
    }
    locals.names.extend(
        args.posonlyargs
            .iter()
            .chain(&args.args)
            .chain(&args.kwonlyargs)
            .map(|arg| arg.def.arg.to_string())
            .chain(args.vararg.iter().map(|arg| arg.arg.to_string()))
            .chain(args.kwarg.iter().map(|arg| arg.arg.to_string())),
    );
    Some(locals.names)
}

/// Whether `name` is bound exactly once in this function's own scope
/// (parameters included), or false when the scope binds names the walk
/// cannot enumerate (#17967).
pub(super) fn function_binds_name_once(args: &ast::Arguments, body: &[Stmt], name: &str) -> bool {
    function_scope_names(args, body)
        .is_some_and(|names| names.iter().filter(|bound| bound.as_str() == name).count() == 1)
}

/// Whether a function or class body at any depth may bind `name` itself, so
/// the name read there need not be the module's binding. A body whose
/// bindings cannot be enumerated counts as binding it.
pub(super) fn nested_scope_may_bind(statements: &[Stmt], name: &str) -> bool {
    let mut binds = false;
    visit_statements(statements, &mut |stmt| {
        let names = match stmt {
            Stmt::FunctionDef(function) => function_scope_names(&function.args, &function.body),
            Stmt::AsyncFunctionDef(function) => {
                function_scope_names(&function.args, &function.body)
            }
            Stmt::ClassDef(class) => {
                let mut scope = ScopeBindings::default();
                collect_scope_bindings(&class.body, &mut scope);
                (!scope.opaque).then_some(scope.names)
            }
            _ => return,
        };
        binds |= names.is_none_or(|names| names.iter().any(|bound| bound == name));
    });
    binds
}

/// Whether `statements` (through compound statements) define a nested
/// function or class.
fn contains_nested_scope(statements: &[Stmt]) -> bool {
    statements.iter().any(|stmt| match stmt {
        Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => true,
        Stmt::For(stmt) => contains_nested_scope(&stmt.body) || contains_nested_scope(&stmt.orelse),
        Stmt::AsyncFor(stmt) => {
            contains_nested_scope(&stmt.body) || contains_nested_scope(&stmt.orelse)
        }
        Stmt::While(stmt) => {
            contains_nested_scope(&stmt.body) || contains_nested_scope(&stmt.orelse)
        }
        Stmt::If(stmt) => contains_nested_scope(&stmt.body) || contains_nested_scope(&stmt.orelse),
        Stmt::With(stmt) => contains_nested_scope(&stmt.body),
        Stmt::AsyncWith(stmt) => contains_nested_scope(&stmt.body),
        Stmt::Try(stmt) => {
            contains_nested_scope(&stmt.body)
                || stmt
                    .handlers
                    .iter()
                    .any(|ast::ExceptHandler::ExceptHandler(handler)| {
                        contains_nested_scope(&handler.body)
                    })
                || contains_nested_scope(&stmt.orelse)
                || contains_nested_scope(&stmt.finalbody)
        }
        Stmt::TryStar(stmt) => {
            contains_nested_scope(&stmt.body)
                || stmt
                    .handlers
                    .iter()
                    .any(|ast::ExceptHandler::ExceptHandler(handler)| {
                        contains_nested_scope(&handler.body)
                    })
                || contains_nested_scope(&stmt.orelse)
                || contains_nested_scope(&stmt.finalbody)
        }
        Stmt::Match(stmt) => stmt
            .cases
            .iter()
            .any(|case| contains_nested_scope(&case.body)),
        _ => false,
    })
}

/// Whether `source` names a writer that can bind module names at runtime
/// without an assignment statement, including `unittest.mock` patching
/// (`patch("pkg.LIMIT", 5)`, `patch.object(pkg, "LIMIT", 5)`), and
/// `importlib.reload`, which re-executes the module. Reads code tokens, so a
/// word in a comment or an ordinary string (a docstring saying "env vars",
/// a comment about `--reload`) is not a writer (#10979); an f-string can run
/// code, so its text still counts, and a module the lexer rejects falls back
/// to the whole-text scan. A false match only leaves constants unresolved.
///
/// Reading one module's facts asks this of its whole text about ten times, a
/// sixth of a first check of Django, so the last answer is kept with its text
/// (#20592).
fn writes_namespace_dynamically(source: &str) -> bool {
    /// Below this the scan costs no more than the copy.
    const SHORT_TEXT_BYTES: usize = 256;
    thread_local! {
        static LAST: RefCell<(String, bool)> = const { RefCell::new((String::new(), false)) };
    }
    if source.len() < SHORT_TEXT_BYTES {
        return text_writes_namespace(source);
    }
    if let Some(answer) = LAST.with_borrow(|(text, answer)| (text == source).then_some(*answer)) {
        return answer;
    }
    let answer = text_writes_namespace(source);
    LAST.with_borrow_mut(|(text, last)| {
        text.clear();
        text.push_str(source);
        *last = answer;
    });
    answer
}

#[cfg(test)]
thread_local! {
    /// How many texts this thread scanned for a namespace writer.
    static WRITER_SCANS: Cell<usize> = const { Cell::new(0) };
}

fn text_writes_namespace(source: &str) -> bool {
    #[cfg(test)]
    WRITER_SCANS.with(|count| count.set(count.get() + 1));
    crate::analysis::work_counts::record_python_text_read(source.len());
    // In unescaped ASCII, a writer name in an identifier, string, f-string
    // or the lexer-error fallback must be present verbatim. A spaced
    // sys . modules access still contains sys. Keep the lexer authoritative
    // for all potential matches, escapes and non-ASCII input.
    if source.is_ascii()
        && !source.contains('\\')
        && !source.contains("sys")
        && !DYNAMIC_NAMESPACE_WRITERS
            .iter()
            .any(|name| source.contains(name))
    {
        return false;
    }
    let mut tokens = Vec::new();
    for result in lex(source, Mode::Module) {
        match result {
            Ok(pair) => tokens.push(pair),
            Err(_) => return writes_namespace_in_text(source),
        }
    }
    let patch_reachable = patch_writer_reachable(&tokens)
        || imported_patch::patch_called_as_mock(&tokens)
        || imported_patch::patch_read_from_import(&tokens, source);
    // 0: nothing pending, 1: just read `sys`, 2: just read `sys.`.
    let mut after_sys = 0;
    // An `import` statement binds a name; it writes nothing (#11102).
    let mut in_import = false;
    let mut line_start = true;
    for (index, (token, range)) in tokens.iter().enumerate() {
        match token {
            Tok::Newline | Tok::Semi => {
                in_import = false;
                line_start = true;
                after_sys = 0;
                continue;
            }
            Tok::Indent | Tok::Dedent => continue,
            Tok::Import | Tok::From if line_start => in_import = true,
            // `from unittest.mock import patch` only names the writer; an
            // alias (`import patch as p`) hides later calls, so it counts.
            Tok::Name { .. }
                if in_import && !matches!(tokens.get(index + 1), Some((Tok::As, _))) => {}
            // `def patch(self, path)` names a function or method; it calls
            // no writer. A later call of that name is still read (#7567).
            Tok::Name { .. }
                if index
                    .checked_sub(1)
                    .and_then(|previous| tokens.get(previous))
                    .is_some_and(|(previous, _)| matches!(previous, Tok::Def | Tok::Class)) => {}
            Tok::Name { name } => {
                if (DYNAMIC_NAMESPACE_WRITERS.contains(&name.as_str())
                    && (name != "patch" || patch_reachable)
                    && !unpacked_attribute_copy(&tokens, index))
                    || (after_sys == 2 && name == "modules")
                {
                    return true;
                }
                after_sys = usize::from(name == "sys");
                line_start = false;
                continue;
            }
            Tok::Dot if after_sys == 1 => {
                after_sys = 2;
                line_start = false;
                continue;
            }
            // `getattr(importlib, "reload")(m)` and `locate("importlib.reload")`
            // name the writer only as a string, so a whitespace-free string
            // with a writer name among its dotted parts still counts. Prose
            // (a docstring saying "env vars") has whitespace and does not.
            Tok::String { value, kind, .. }
                if !kind.is_any_fstring()
                    && !value.trim().contains(char::is_whitespace)
                    && value
                        .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_'))
                        .any(|part| {
                            DYNAMIC_NAMESPACE_WRITERS.contains(&part)
                                && (part != "patch" || patch_reachable)
                        }) =>
            {
                return true;
            }
            Tok::String { kind, .. } if kind.is_any_fstring() => {
                let text = &source[usize::from(range.start())..usize::from(range.end())];
                // `f"{self.patch}"` reads an attribute; it is a writer only
                // where `patch` can be mock's.
                let writes = DYNAMIC_NAMESPACE_WRITERS
                    .iter()
                    .filter(|identifier| patch_reachable || **identifier != "patch")
                    .any(|identifier| mentions_identifier(text, identifier))
                    || text.contains("sys.modules");
                if writes {
                    return true;
                }
            }
            _ => {}
        }
        after_sys = 0;
        line_start = false;
    }
    false
}

/// Whether `patch` can be `unittest.mock.patch` (or a `mock` / pytest-mock
/// patcher) in this module (#18112): an import binds the name `patch`, a star
/// import may, or the module names `mock`, `mocker` or a dynamic importer.
/// [`imported_patch`] adds the `patch` read off a name an import binds, and the
/// one called on a dotted target such as `"demo.LIMIT"` off any receiver.
/// Otherwise `patch` is only a module-local name (a parameter, `def`,
/// attribute or dict key such as `version.patch`) and writes nothing.
///
/// A statement can start after a suite colon on the same line
/// (`if True: from helpers import patch`, `try: import patch`), so a colon
/// also opens a statement. A colon elsewhere (a dict, slice, annotation or
/// lambda) cannot be followed by `import` or by a statement-opening `from`,
/// and a stray match only keeps `patch` a writer (#18337).
fn patch_writer_reachable(tokens: &[(Tok, TextRange)]) -> bool {
    let mut in_import = false;
    let mut line_start = true;
    for (token, _) in tokens {
        match token {
            Tok::Newline | Tok::Semi => {
                in_import = false;
                line_start = true;
                continue;
            }
            Tok::Colon if !in_import => {
                line_start = true;
                continue;
            }
            Tok::Indent | Tok::Dedent => continue,
            Tok::Import | Tok::From if line_start => in_import = true,
            Tok::Star if in_import => return true,
            Tok::Name { name } => {
                if (in_import && name == "patch") || names_patch_source(name) {
                    return true;
                }
            }
            // A dotted string (`locate('importlib.import_module')`) and an
            // f-string's expressions (`f"{__import__('unittest.mock')...}"`)
            // can name the same sources; a stray word only keeps `patch` a
            // writer (review on #18337).
            Tok::String { value, .. }
                if value
                    .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_'))
                    .any(names_patch_source) =>
            {
                return true;
            }
            _ => {}
        }
        line_start = false;
    }
    false
}

/// A name through which `patch` can be mock's: a mock marker or a dynamic
/// importer that can load `unittest.mock` or a module re-exporting it.
fn names_patch_source(name: &str) -> bool {
    is_mock_marker(name) || matches!(name, "importlib" | "__import__" | "import_module")
}

/// `mock`, `mocker` or a pytest-mock fixture spelled `*mocker`
/// (`class_mocker`, `session_mocker`, `module_mocker`, `package_mocker`).
fn is_mock_marker(name: &str) -> bool {
    name == "mock" || name.ends_with("mocker")
}

/// Whether the `__dict__` or `vars` name token at `index` is the whole
/// operand of a `**` unpacking (`f(**ops.__dict__)`, `{**vars(ops)}`): the
/// unpacking copies the attributes into a new mapping and writes nothing
/// (#17645). The receiver is a dotted name chain, `vars` takes one plain name,
/// and the operand must end at `)`, `,` or `}`; anything else still counts.
fn unpacked_attribute_copy(
    tokens: &[(Tok, rustpython_parser::text_size::TextRange)],
    index: usize,
) -> bool {
    let token = |at: usize| tokens.get(at).map(|(token, _)| token);
    let Some(Tok::Name { name }) = token(index) else {
        return false;
    };
    let (start, end) = match name.as_str() {
        "__dict__" => {
            // Walk back over `<name>(.<name>)*.` to the operator.
            let mut cursor = index;
            let mut names = 0;
            loop {
                let Some(dot) = cursor.checked_sub(1) else {
                    return false;
                };
                if !matches!(token(dot), Some(Tok::Dot)) {
                    break;
                }
                let Some(receiver) = dot.checked_sub(1) else {
                    return false;
                };
                if !matches!(token(receiver), Some(Tok::Name { .. })) {
                    return false;
                }
                names += 1;
                cursor = receiver;
            }
            if names == 0 {
                return false;
            }
            (cursor, index + 1)
        }
        "vars" => match (token(index + 1), token(index + 2), token(index + 3)) {
            (Some(Tok::Lpar), Some(Tok::Name { .. }), Some(Tok::Rpar)) => (index, index + 4),
            _ => return false,
        },
        _ => return false,
    };
    start
        .checked_sub(1)
        .is_some_and(|operator| matches!(token(operator), Some(Tok::DoubleStar)))
        && matches!(token(end), Some(Tok::Rpar | Tok::Comma | Tok::Rbrace))
}

const DYNAMIC_NAMESPACE_WRITERS: [&str; 11] = [
    "exec",
    "eval",
    "globals",
    "vars",
    "locals",
    "setattr",
    "__setattr__",
    "delattr",
    "reload",
    "__dict__",
    "patch",
];

pub(super) fn writes_namespace_in_text(text: &str) -> bool {
    DYNAMIC_NAMESPACE_WRITERS
        .into_iter()
        .any(|identifier| mentions_identifier(text, identifier))
        || text.contains("sys.modules")
}

/// Attribute assignment/deletion targets, including unpacking, annotations,
/// parentheses and whitespace around dots. Reads and annotations without values
/// do not replace an attribute. The caller retains parse uncertainty separately.
pub(super) fn assigned_attributes(source: &str) -> Option<Vec<String>> {
    match parse_module_result(std::path::Path::new("attribute-writes.py"), source) {
        Ok(ast::Mod::Module(module)) => Some(assigned_attribute_names(&module.body)),
        _ => None,
    }
}

pub(super) fn assigned_attribute_names(statements: &[Stmt]) -> Vec<String> {
    assigned_attribute_targets(statements, &|attribute| Some(attribute.attr.to_string()))
}

/// The names the module uses other than to import them or to construct them
/// (`CliRunner(...)`): `CliRunner.invoke = fake`, `setattr(CliRunner, ...)`,
/// `Runner = CliRunner` and a string such as `"click.testing.CliRunner.invoke"`
/// all name a class in a way that can change what it builds. A module the
/// lexer rejects names every identifier it contains, so nothing is hidden.
/// Only names `watched` accepts are kept, each once: the caller asks about a
/// fixed set of classes, and every file's facts are stored and decoded.
pub(super) fn watched_names_used_beyond_construction(
    source: &str,
    watched: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    let mut names = BTreeSet::new();
    let mut tokens = Vec::new();
    for result in lex(source, Mode::Module) {
        match result {
            Ok((token, _)) => tokens.push(token),
            Err(_) => {
                return source
                    .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_'))
                    .filter(|word| !word.is_empty() && watched(word))
                    .map(str::to_string)
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
            }
        }
    }
    let mut in_import = false;
    let mut line_start = true;
    for (index, token) in tokens.iter().enumerate() {
        match token {
            Tok::Newline => {
                in_import = false;
                line_start = true;
                continue;
            }
            Tok::Semi => {
                in_import = false;
                line_start = true;
                continue;
            }
            Tok::Indent | Tok::Dedent => continue,
            Tok::Import | Tok::From if line_start => in_import = true,
            // `def CliRunner(...)` and `class CliRunner(...)` redefine the
            // name; only a call constructs it.
            Tok::Name { name }
                if !in_import
                    && (!matches!(tokens.get(index + 1), Some(Tok::Lpar))
                        || index
                            .checked_sub(1)
                            .and_then(|before| tokens.get(before))
                            .is_some_and(|before| matches!(before, Tok::Def | Tok::Class)))
                    && watched(name.as_str()) =>
            {
                names.insert(name.to_string());
            }
            Tok::String { value, .. } => names.extend(
                value
                    .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_'))
                    .filter(|word| !word.is_empty() && watched(word))
                    .map(str::to_string),
            ),
            _ => {}
        }
        line_start = false;
    }
    names.into_iter().collect()
}

/// The dotted modules a file imports, at any nesting depth: `import a.b` names
/// `a.b`, `from a import b` names `a` and `a.b`. A relative import names the
/// written module and each imported name, which only over-matches.
pub(super) fn imported_module_names(statements: &[Stmt]) -> Vec<String> {
    let mut modules = Vec::new();
    visit_statements(statements, &mut |stmt| match stmt {
        Stmt::Import(import) => {
            modules.extend(import.names.iter().map(|alias| alias.name.to_string()));
        }
        Stmt::ImportFrom(import) => {
            let module = import.module.as_ref().map(|module| module.to_string());
            if let Some(module) = &module {
                modules.push(module.clone());
            }
            for alias in &import.names {
                modules.push(match &module {
                    Some(module) => format!("{module}.{}", alias.name),
                    None => alias.name.to_string(),
                });
            }
        }
        _ => {}
    });
    modules
}

fn assigned_attribute_targets(
    statements: &[Stmt],
    pick: &dyn Fn(&ast::ExprAttribute) -> Option<String>,
) -> Vec<String> {
    let mut attributes = Vec::new();
    visit_statements(statements, &mut |stmt| match stmt {
        Stmt::Assign(assign) => {
            for target in &assign.targets {
                attribute_target_names(target, pick, &mut attributes);
            }
        }
        Stmt::AnnAssign(assign) if assign.value.is_some() => {
            attribute_target_names(&assign.target, pick, &mut attributes);
        }
        Stmt::AugAssign(assign) => attribute_target_names(&assign.target, pick, &mut attributes),
        Stmt::Delete(delete) => {
            for target in &delete.targets {
                attribute_target_names(target, pick, &mut attributes);
            }
        }
        Stmt::For(stmt) => attribute_target_names(&stmt.target, pick, &mut attributes),
        Stmt::AsyncFor(stmt) => attribute_target_names(&stmt.target, pick, &mut attributes),
        Stmt::With(stmt) => {
            for target in stmt
                .items
                .iter()
                .filter_map(|item| item.optional_vars.as_deref())
            {
                attribute_target_names(target, pick, &mut attributes);
            }
        }
        Stmt::AsyncWith(stmt) => {
            for target in stmt
                .items
                .iter()
                .filter_map(|item| item.optional_vars.as_deref())
            {
                attribute_target_names(target, pick, &mut attributes);
            }
        }
        _ => {}
    });
    attributes.sort();
    attributes.dedup();
    attributes
}

fn attribute_target_names(
    target: &Expr,
    pick: &dyn Fn(&ast::ExprAttribute) -> Option<String>,
    out: &mut Vec<String>,
) {
    match target {
        Expr::Attribute(attribute) => out.extend(pick(attribute)),
        Expr::Tuple(tuple) => {
            for element in &tuple.elts {
                attribute_target_names(element, pick, out);
            }
        }
        Expr::List(list) => {
            for element in &list.elts {
                attribute_target_names(element, pick, out);
            }
        }
        Expr::Starred(starred) => attribute_target_names(&starred.value, pick, out),
        Expr::Subscript(subscript) => attribute_target_names(&subscript.value, pick, out),
        _ => {}
    }
}

fn literal_assignment(
    source: &SourceText<'_>,
    stmt: &Stmt,
    arithmetic: bool,
) -> Option<PythonModuleConstant> {
    let (target, value) = match stmt {
        Stmt::Assign(assign) => match assign.targets.as_slice() {
            [target] => (target, assign.value.as_ref()),
            _ => return None,
        },
        Stmt::AnnAssign(assign) if assign.simple => {
            (assign.target.as_ref(), assign.value.as_deref()?)
        }
        _ => return None,
    };
    let Expr::Name(name) = target else {
        return None;
    };
    let text = text_for_range(source, value.range());
    Some(PythonModuleConstant {
        name: name.id.to_string(),
        value: literal_value(&text).or_else(|| {
            arithmetic
                .then(|| super::integer_expression::folded_integer(&text))
                .flatten()
        })?,
        line: line_for_range_start(source, stmt.range()),
    })
}

/// Whether `name` is a module-scope name bound once, by the one `NAME = {...}`
/// (or annotated) statement that starts on `line`, with the stability the
/// scalar constants need (#9619). In-place mutation of the table is a separate
/// question (`table_reads`).
pub(super) fn module_table_binding_at(
    source: &SourceText<'_>,
    statements: &[Stmt],
    name: &str,
    line: usize,
) -> bool {
    let Some(stable) = StableNames::of(source, statements, false) else {
        return false;
    };
    stable.holds(name)
        && statements.iter().any(|stmt| {
            let (target, value) = match stmt {
                Stmt::Assign(assign) => match assign.targets.as_slice() {
                    [target] => (target, Some(assign.value.as_ref())),
                    _ => return false,
                },
                Stmt::AnnAssign(assign) if assign.simple => {
                    (assign.target.as_ref(), assign.value.as_deref())
                }
                _ => return false,
            };
            matches!(target, Expr::Name(target) if target.id.as_str() == name)
                && matches!(value, Some(Expr::Dict(_)))
                && line_for_range_start(source, stmt.range()) == line
        })
}

/// The scalar literal elements of the tuple the module-scope `name` is bound
/// to, with the stability the scalar constants need: bound once by a plain
/// top-level `NAME = (..)` (or annotated) statement and never rebound. A tuple
/// cannot be changed in place, so its elements are what any later read sees.
/// None for any other binding, an empty tuple or a computed element.
pub(super) fn module_tuple_elements(
    source: &SourceText<'_>,
    statements: &[Stmt],
    name: &str,
) -> Option<Vec<String>> {
    let stable = StableNames::of(source, statements, false)?;
    if !stable.holds(name) {
        return None;
    }
    let value = statements.iter().find_map(|stmt| {
        let (target, value) = match stmt {
            Stmt::Assign(assign) => match assign.targets.as_slice() {
                [target] => (target, assign.value.as_ref()),
                _ => return None,
            },
            Stmt::AnnAssign(assign) if assign.simple => {
                (assign.target.as_ref(), assign.value.as_deref()?)
            }
            _ => return None,
        };
        matches!(target, Expr::Name(target) if target.id.as_str() == name).then_some(value)
    })?;
    let Expr::Tuple(tuple) = value else {
        return None;
    };
    if tuple.elts.is_empty() {
        return None;
    }
    tuple
        .elts
        .iter()
        .map(|element| literal_value(&text_for_range(source, element.range())))
        .collect()
}

/// `name` is bound exactly once in the scope that owns `statements` (its own
/// `def`, say) and the walk can enumerate every binding there (#18811).
pub(super) fn scope_binds_once(statements: &[Stmt], name: &str) -> bool {
    let mut bindings = ScopeBindings::default();
    collect_scope_bindings(statements, &mut bindings);
    !bindings.opaque && bindings.names.iter().filter(|bound| *bound == name).count() == 1
}

/// How many times `name` is bound in the scope that owns `statements`, or
/// `None` when the walk cannot enumerate every binding there.
pub(super) fn scope_binding_count(statements: &[Stmt], name: &str) -> Option<usize> {
    let mut bindings = ScopeBindings::default();
    collect_scope_bindings(statements, &mut bindings);
    (!bindings.opaque).then(|| bindings.names.iter().filter(|bound| *bound == name).count())
}

/// How many statements bind `name` in the scope that owns `statements`, not
/// counting walrus targets, which the caller reads from the expressions
/// itself. `None` when a star import or a `match` can bind names unseen.
pub(super) fn scope_binding_count_beside_walruses(
    statements: &[Stmt],
    name: &str,
) -> Option<usize> {
    let mut bindings = ScopeBindings::default();
    collect_scope_bindings(statements, &mut bindings);
    (!bindings.unenumerable).then(|| bindings.names.iter().filter(|bound| *bound == name).count())
}

/// Every binding of a name in one scope, counted per occurrence. `opaque`
/// marks a construct that can bind names this walk does not enumerate.
#[derive(Default)]
struct ScopeBindings {
    names: Vec<String>,
    opaque: bool,
    /// A star import or a `match`: bindings no walk here can name. A walrus
    /// sets `opaque` alone, since its target can be read from the expression.
    unenumerable: bool,
}

impl ScopeBindings {
    /// How many times each name is bound, counted in one pass. Counting per
    /// name instead rescans every binding and is quadratic on a module with
    /// thousands of constants.
    fn counts(&self) -> std::collections::HashMap<&str, usize> {
        let mut counts = std::collections::HashMap::new();
        for name in &self.names {
            *counts.entry(name.as_str()).or_insert(0) += 1;
        }
        counts
    }
}

/// Names bound in the scope that owns `statements`. Nested `def` and `class`
/// bind their own name here but open a new scope, so their bodies are not
/// walked; compound statements (`if`, `for`, `try`, `with`) share the scope.
fn collect_scope_bindings(statements: &[Stmt], out: &mut ScopeBindings) {
    for stmt in statements {
        match stmt {
            Stmt::FunctionDef(function) => out.names.push(function.name.to_string()),
            Stmt::AsyncFunctionDef(function) => out.names.push(function.name.to_string()),
            Stmt::ClassDef(class) => out.names.push(class.name.to_string()),
            Stmt::Assign(assign) => {
                for target in &assign.targets {
                    collect_target_names(target, out);
                }
            }
            Stmt::AugAssign(assign) => collect_target_names(&assign.target, out),
            Stmt::AnnAssign(assign) => collect_target_names(&assign.target, out),
            Stmt::TypeAlias(alias) => collect_target_names(&alias.name, out),
            Stmt::Delete(delete) => {
                for target in &delete.targets {
                    collect_target_names(target, out);
                }
            }
            Stmt::For(stmt) => {
                collect_target_names(&stmt.target, out);
                collect_scope_bindings(&stmt.body, out);
                collect_scope_bindings(&stmt.orelse, out);
            }
            Stmt::AsyncFor(stmt) => {
                collect_target_names(&stmt.target, out);
                collect_scope_bindings(&stmt.body, out);
                collect_scope_bindings(&stmt.orelse, out);
            }
            Stmt::While(stmt) => {
                opaque_on_walrus(&stmt.test, out);
                collect_scope_bindings(&stmt.body, out);
                collect_scope_bindings(&stmt.orelse, out);
            }
            Stmt::If(stmt) => {
                opaque_on_walrus(&stmt.test, out);
                collect_scope_bindings(&stmt.body, out);
                collect_scope_bindings(&stmt.orelse, out);
            }
            Stmt::With(stmt) => {
                collect_with_targets(&stmt.items, out);
                collect_scope_bindings(&stmt.body, out);
            }
            Stmt::AsyncWith(stmt) => {
                collect_with_targets(&stmt.items, out);
                collect_scope_bindings(&stmt.body, out);
            }
            Stmt::Try(stmt) => collect_try_bindings(
                &stmt.body,
                &stmt.handlers,
                &stmt.orelse,
                &stmt.finalbody,
                out,
            ),
            Stmt::TryStar(stmt) => collect_try_bindings(
                &stmt.body,
                &stmt.handlers,
                &stmt.orelse,
                &stmt.finalbody,
                out,
            ),
            Stmt::Import(import) => {
                for alias in &import.names {
                    let bound = alias.asname.as_ref().map_or_else(
                        || alias.name.split('.').next().unwrap_or_default().to_string(),
                        ToString::to_string,
                    );
                    out.names.push(bound);
                }
            }
            Stmt::ImportFrom(import) => {
                for alias in &import.names {
                    if alias.name.as_str() == "*" {
                        out.opaque = true;
                        out.unenumerable = true;
                    }
                    out.names
                        .push(alias.asname.as_ref().unwrap_or(&alias.name).to_string());
                }
            }
            // Case patterns capture names in forms this walk does not
            // enumerate, so a `match` in scope resolves nothing.
            Stmt::Match(_) => {
                out.opaque = true;
                out.unenumerable = true;
            }
            Stmt::Expr(stmt) => opaque_on_walrus(&stmt.value, out),
            _ => {}
        }
    }
}

/// A named expression binds a name this walk does not enumerate.
fn opaque_on_walrus(expr: &Expr, out: &mut ScopeBindings) {
    walk_expr(expr, &mut |inner| {
        out.opaque |= matches!(inner, Expr::NamedExpr(_));
    });
}

fn collect_try_bindings(
    body: &[Stmt],
    handlers: &[ast::ExceptHandler],
    orelse: &[Stmt],
    finalbody: &[Stmt],
    out: &mut ScopeBindings,
) {
    collect_scope_bindings(body, out);
    for ast::ExceptHandler::ExceptHandler(handler) in handlers {
        if let Some(name) = &handler.name {
            out.names.push(name.to_string());
        }
        collect_scope_bindings(&handler.body, out);
    }
    collect_scope_bindings(orelse, out);
    collect_scope_bindings(finalbody, out);
}

fn collect_with_targets(items: &[ast::WithItem], out: &mut ScopeBindings) {
    for item in items {
        if let Some(target) = &item.optional_vars {
            collect_target_names(target, out);
        }
    }
}

/// Names an assignment target binds: a bare name, or the names inside a
/// tuple, list or starred unpacking. Attribute and subscript targets bind no
/// name in this scope.
fn collect_target_names(target: &Expr, out: &mut ScopeBindings) {
    match target {
        Expr::Name(name) => out.names.push(name.id.to_string()),
        Expr::Tuple(tuple) => {
            for element in &tuple.elts {
                collect_target_names(element, out);
            }
        }
        Expr::List(list) => {
            for element in &list.elts {
                collect_target_names(element, out);
            }
        }
        Expr::Starred(starred) => collect_target_names(&starred.value, out),
        _ => {}
    }
}

/// Every name any function or class body in the module declares global.
pub(super) fn collect_global_declarations(statements: &[Stmt], out: &mut Vec<String>) {
    visit_statements(statements, &mut |stmt| {
        if let Stmt::Global(global) = stmt {
            out.extend(global.names.iter().map(ToString::to_string));
        }
    });
}

/// Visit statement suites at every nesting depth, without crossing expressions.
pub(super) fn visit_statements<F: FnMut(&Stmt)>(statements: &[Stmt], out: &mut F) {
    visit_statements_while(statements, &mut |stmt| {
        out(stmt);
        true
    });
}

/// Returning false visits a scope's definition without entering its suite.
pub(super) fn visit_statements_while<F: FnMut(&Stmt) -> bool>(statements: &[Stmt], out: &mut F) {
    for stmt in statements {
        if !out(stmt) {
            continue;
        }
        match stmt {
            Stmt::FunctionDef(function) => visit_statements_while(&function.body, out),
            Stmt::AsyncFunctionDef(function) => visit_statements_while(&function.body, out),
            Stmt::ClassDef(class) => visit_statements_while(&class.body, out),
            Stmt::For(stmt) => {
                visit_statements_while(&stmt.body, out);
                visit_statements_while(&stmt.orelse, out);
            }
            Stmt::AsyncFor(stmt) => {
                visit_statements_while(&stmt.body, out);
                visit_statements_while(&stmt.orelse, out);
            }
            Stmt::While(stmt) => {
                visit_statements_while(&stmt.body, out);
                visit_statements_while(&stmt.orelse, out);
            }
            Stmt::If(stmt) => {
                visit_statements_while(&stmt.body, out);
                visit_statements_while(&stmt.orelse, out);
            }
            Stmt::With(stmt) => visit_statements_while(&stmt.body, out),
            Stmt::AsyncWith(stmt) => visit_statements_while(&stmt.body, out),
            Stmt::Try(stmt) => {
                visit_statements_while(&stmt.body, out);
                for ast::ExceptHandler::ExceptHandler(handler) in &stmt.handlers {
                    visit_statements_while(&handler.body, out);
                }
                visit_statements_while(&stmt.orelse, out);
                visit_statements_while(&stmt.finalbody, out);
            }
            Stmt::TryStar(stmt) => {
                visit_statements_while(&stmt.body, out);
                for ast::ExceptHandler::ExceptHandler(handler) in &stmt.handlers {
                    visit_statements_while(&handler.body, out);
                }
                visit_statements_while(&stmt.orelse, out);
                visit_statements_while(&stmt.finalbody, out);
            }
            Stmt::Match(stmt) => {
                for case in &stmt.cases {
                    visit_statements_while(&case.body, out);
                }
            }
            _ => {}
        }
    }
}

/// Whether `text` holds a walrus (`NAME :=`) targeting `name`. Textual on
/// purpose: an assignment expression can sit inside any expression, and a
/// false match only leaves the constant unresolved.
/// Whether `text` binds `name` with `:=`: a whole-word `name`, optional
/// whitespace, then `:=`. Kept as the reference for [`walrus_target_names`].
#[cfg(test)]
fn walrus_targets(text: &str, name: &str) -> bool {
    identifier_offsets(text, name).any(|end| text[end..].trim_start().starts_with(":="))
}

/// Every name `text` binds with `:=`, from one pass over the text.
///
/// Asking `walrus_targets` once per module constant rescanned the whole
/// source per constant, which is quadratic on a module with many constants.
/// Walking back from each `:=` over whitespace to the maximal word run before
/// it finds exactly the names `walrus_targets` accepts: that run is a
/// whole-word occurrence followed by whitespace and `:=`.
///
/// The set is ordered: callers turn it into stored fact lists (an owner's
/// `bound_names`), and a hash order made a cached envelope differ from a fresh
/// extraction of the same file.
fn walrus_target_names(text: &str) -> std::collections::BTreeSet<&str> {
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    text.match_indices(":=")
        .filter_map(|(start, _)| {
            let before = text[..start].trim_end();
            let name_start = before
                .char_indices()
                .rev()
                .take_while(|&(_, ch)| is_word(ch))
                .last()
                .map(|(idx, _)| idx)?;
            Some(&before[name_start..])
        })
        .collect()
}

/// Whether `text` holds `identifier` as a whole word.
pub(super) fn mentions_identifier(text: &str, identifier: &str) -> bool {
    identifier_offsets(text, identifier).next().is_some()
}

/// The identifier-like words of `text`, split on anything that is not
/// alphanumeric or `_` (the same boundary [`identifier_offsets`] uses).
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        .filter(|word| !word.is_empty())
}

/// End offsets of every whole-word occurrence of `identifier` in `text`.
fn identifier_offsets<'a>(text: &'a str, identifier: &'a str) -> impl Iterator<Item = usize> + 'a {
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    text.match_indices(identifier)
        .filter_map(move |(start, _)| {
            let end = start + identifier.len();
            let before_ok = !text[..start].chars().next_back().is_some_and(is_word);
            let after_ok = !text[end..].chars().next().is_some_and(is_word);
            (before_ok && after_ok).then_some(end)
        })
}

const IN_PLACE_LIST_OPS: [&str; 8] = [
    "append", "extend", "insert", "clear", "pop", "remove", "reverse", "sort",
];

/// Whether `name` is a stable module sequence and every `Name(id=name)` in the
/// file is only the module bind or a `parametrize` argvalues reference (#21909).
pub(super) fn module_parametrize_sequence_name_safe(
    source: &SourceText<'_>,
    statements: &[Stmt],
    name: &str,
) -> bool {
    if module_sequence_mutated(source, statements, name) {
        return false;
    }
    let mut allowed = Vec::new();
    if let Some(bind) = module_name_bind_target_range(statements, name) {
        allowed.push(bind);
    }
    visit_statements(statements, &mut |statement| {
        let decorators = match statement {
            Stmt::FunctionDef(function) if function.name.as_str().starts_with("test") => {
                &function.decorator_list
            }
            Stmt::AsyncFunctionDef(function) if function.name.as_str().starts_with("test") => {
                &function.decorator_list
            }
            _ => return,
        };
        for decorator in decorators {
            if let Some(range) = parametrize_argvalues_name_range(decorator, name) {
                allowed.push(range);
            }
        }
    });
    if allowed.is_empty() {
        return false;
    }
    let mut ok = true;
    visit_exprs_in_statements(statements, &mut |expr| {
        walk_expr(expr, &mut |node| {
            if let Expr::Name(identifier) = node
                && identifier.id.as_str() == name
                && !allowed.iter().any(|site| *site == identifier.range())
            {
                ok = false;
            }
        });
    });
    ok
}

fn module_name_bind_target_range(
    statements: &[Stmt],
    name: &str,
) -> Option<rustpython_parser::text_size::TextRange> {
    statements.iter().find_map(|statement| {
        let Stmt::Assign(assign) = statement else {
            return None;
        };
        let [Expr::Name(target)] = assign.targets.as_slice() else {
            return None;
        };
        (target.id.as_str() == name).then_some(target.range())
    })
}

fn parametrize_argvalues_name_range(
    decorator: &Expr,
    name: &str,
) -> Option<rustpython_parser::text_size::TextRange> {
    let Expr::Call(call) = decorator else {
        return None;
    };
    let mut argvalues = call.args.get(1);
    for keyword in &call.keywords {
        if keyword.arg.as_deref() == Some("argvalues") {
            argvalues = Some(&keyword.value);
        }
    }
    let Expr::Name(identifier) = argvalues? else {
        return None;
    };
    (identifier.id.as_str() == name).then_some(identifier.range())
}

/// Whether import-time module code may mutate a list or tuple bound to `name`.
pub(super) fn module_sequence_mutated(
    source: &SourceText<'_>,
    statements: &[Stmt],
    name: &str,
) -> bool {
    if !super::static_limits::is_simple_python_identifier(name) {
        return true;
    }
    let Some(stable) = StableNames::of(source, statements, true) else {
        return true;
    };
    if !stable.holds(name) {
        return true;
    }
    let Some(value) = module_name_assign_value(statements, name) else {
        return true;
    };
    match value {
        Expr::Tuple(_) => false,
        Expr::List(_) => import_time_list_sequence_unsafe(source, statements, name),
        _ => true,
    }
}

fn module_name_assign_value<'a>(statements: &'a [Stmt], name: &str) -> Option<&'a Expr> {
    statements.iter().find_map(|statement| {
        let Stmt::Assign(assign) = statement else {
            return None;
        };
        let [Expr::Name(target)] = assign.targets.as_slice() else {
            return None;
        };
        (target.id.as_str() == name).then_some(assign.value.as_ref())
    })
}

fn import_time_list_sequence_unsafe(
    source: &SourceText<'_>,
    statements: &[Stmt],
    name: &str,
) -> bool {
    let mut unsafe_use = false;
    visit_import_time_statements(statements, &mut |statement| {
        if unsafe_use {
            return;
        }
        if statement_unsafe_list_use(statement, name) {
            unsafe_use = true;
        }
    });
    unsafe_use || test_decorators_unsafe_list_use(source, statements, name)
}

fn visit_import_time_statements(statements: &[Stmt], visit: &mut impl FnMut(&Stmt)) {
    visit_statements_while(statements, &mut |statement| match statement {
        Stmt::FunctionDef(function) if function.name.starts_with("test") => {
            visit(statement);
            false
        }
        Stmt::AsyncFunctionDef(function) if function.name.starts_with("test") => {
            visit(statement);
            false
        }
        _ => {
            visit(statement);
            true
        }
    });
}

fn test_decorators_unsafe_list_use(
    source: &SourceText<'_>,
    statements: &[Stmt],
    name: &str,
) -> bool {
    let mut unsafe_use = false;
    visit_statements(statements, &mut |statement| {
        if unsafe_use {
            return;
        }
        let decorators = match statement {
            Stmt::FunctionDef(function) if function.name.starts_with("test") => {
                &function.decorator_list
            }
            Stmt::AsyncFunctionDef(function) if function.name.starts_with("test") => {
                &function.decorator_list
            }
            _ => return,
        };
        for decorator in decorators {
            if decorator_parametrize_argvalues_names(decorator, source, name) {
                continue;
            }
            if expr_names(decorator, name) {
                unsafe_use = true;
                return;
            }
        }
    });
    unsafe_use
}

fn decorator_parametrize_argvalues_names(
    decorator: &Expr,
    source: &SourceText<'_>,
    name: &str,
) -> bool {
    let Expr::Call(call) = decorator else {
        return false;
    };
    let func_text = text_for_range(source, call.func.range());
    if !func_text.contains("parametrize") {
        return false;
    }
    let mut argvalues = call.args.get(1);
    for keyword in &call.keywords {
        if keyword.arg.as_deref() == Some("argvalues") {
            argvalues = Some(&keyword.value);
        }
    }
    argvalues.is_some_and(|value| expr_names(value, name))
}

fn statement_unsafe_list_use(statement: &Stmt, name: &str) -> bool {
    match statement {
        Stmt::Assign(assign) => {
            if assign
                .targets
                .iter()
                .any(|target| subscript_store_on_name(target, name))
            {
                return true;
            }
            assign.targets.iter().any(|target| {
                matches!(target, Expr::Name(target_name) if target_name.id.as_str() != name)
                    && expr_names(assign.value.as_ref(), name)
            })
        }
        Stmt::AugAssign(assign) => {
            subscript_store_on_name(assign.target.as_ref(), name)
                || matches!(
                    assign.target.as_ref(),
                    Expr::Name(target_name) if target_name.id.as_str() == name
                )
        }
        Stmt::Delete(delete) => delete
            .targets
            .iter()
            .any(|target| delete_target_names_sequence(target, name)),
        Stmt::Expr(expr) => expr_mutates_list_name(expr.value.as_ref(), name),
        _ => false,
    }
}

fn delete_target_names_sequence(target: &Expr, name: &str) -> bool {
    matches!(target, Expr::Name(target_name) if target_name.id.as_str() == name)
        || subscript_store_on_name(target, name)
}

fn subscript_store_on_name(target: &Expr, name: &str) -> bool {
    let Expr::Subscript(subscript) = target else {
        return false;
    };
    matches!(
        subscript.value.as_ref(),
        Expr::Name(value) if value.id.as_str() == name
    )
}

fn expr_mutates_list_name(expr: &Expr, name: &str) -> bool {
    match expr {
        Expr::Call(call) => {
            if call_mutates_list_name(call, name) {
                return true;
            }
            call.args.iter().any(|arg| expr_names(arg, name))
                || call
                    .keywords
                    .iter()
                    .any(|keyword| expr_names(&keyword.value, name))
        }
        _ => false,
    }
}

fn call_mutates_list_name(call: &ast::ExprCall, name: &str) -> bool {
    let Expr::Attribute(attribute) = call.func.as_ref() else {
        return false;
    };
    let Expr::Name(receiver) = attribute.value.as_ref() else {
        return false;
    };
    receiver.id.as_str() == name
        && IN_PLACE_LIST_OPS
            .iter()
            .any(|operation| attribute.attr.as_str() == *operation)
}

fn expr_names(expr: &Expr, name: &str) -> bool {
    let mut found = false;
    walk_expr(expr, &mut |node| {
        if let Expr::Name(identifier) = node {
            found |= identifier.id.as_str() == name;
        }
    });
    found
}

fn class_constant_facts(source: &SourceText<'_>, statements: &[Stmt]) -> PythonClassConstantFacts {
    let Some(stable) = StableNames::of(source, statements, false) else {
        return PythonClassConstantFacts::default();
    };
    let mut facts = PythonClassConstantFacts::default();
    for statement in statements {
        let Stmt::ClassDef(class) = statement else {
            continue;
        };
        if !stable.holds(class.name.as_str())
            || !class.decorator_list.is_empty()
            || !class.keywords.is_empty()
        {
            continue;
        }
        let literals = class_body_scalar_literals(source, &class.body);
        for (name, value) in literals {
            if class_constant_attribute_trusted(source, statements, class.name.as_str(), &name) {
                facts.constants.push(PythonClassConstant {
                    class_name: class.name.to_string(),
                    name,
                    value,
                });
            }
        }
        facts
            .instance_overrides
            .extend(class_attribute_stores(statements, class.name.as_str()));
    }
    facts.instance_overrides.sort();
    facts.instance_overrides.dedup();
    facts
}

fn class_constant_attribute_trusted(
    source: &SourceText<'_>,
    statements: &[Stmt],
    class_name: &str,
    attribute: &str,
) -> bool {
    if !class_inheritance_permits_constant(statements, class_name, attribute) {
        return false;
    }
    if class_defines_attribute_dunder(statements, class_name) {
        return false;
    }
    if class_attribute_stores(statements, class_name)
        .into_iter()
        .any(|(_, attr)| attr == attribute || attr == "*")
    {
        return false;
    }
    let allowed_bare = class_scalar_name_binding_ranges(source, statements, class_name, attribute);
    let mut trusted = true;
    visit_exprs_in_statements(statements, &mut |expr| {
        if !trusted {
            return;
        }
        if expr_mentions_class_attribute_unsafely(expr, class_name, attribute, &allowed_bare) {
            trusted = false;
        }
    });
    trusted
}

/// Class constants are trusted only along a base chain Steven's review names
/// (#21909): implicit/`object`, stdlib `unittest.TestCase` or
/// `IsolatedAsyncioTestCase`, or another class in this module whose bases
/// recurse and whose methods never store the attribute on `self`/`cls`.
fn class_inheritance_permits_constant(
    statements: &[Stmt],
    class_name: &str,
    attribute: &str,
) -> bool {
    let mut visited = BTreeSet::new();
    class_inheritance_permits_constant_inner(statements, class_name, attribute, &mut visited)
}

fn class_inheritance_permits_constant_inner(
    statements: &[Stmt],
    class_name: &str,
    attribute: &str,
    visited: &mut BTreeSet<String>,
) -> bool {
    if !visited.insert(class_name.to_string()) {
        return true;
    }
    let Some(class) = find_class_def(statements, class_name) else {
        return false;
    };
    class
        .bases
        .iter()
        .all(|base| base_expr_permits_class_constant(statements, base, attribute, visited))
}

fn base_expr_permits_class_constant(
    statements: &[Stmt],
    base: &Expr,
    attribute: &str,
    visited: &mut BTreeSet<String>,
) -> bool {
    if is_object_base_expr(base) {
        return true;
    }
    if is_stdlib_unittest_case_base_expr(base, statements) {
        return true;
    }
    let Expr::Name(name) = base else {
        return false;
    };
    let Some(ancestor) = find_class_def(statements, name.id.as_str()) else {
        return false;
    };
    if class_attribute_stores(&ancestor.body, name.id.as_str())
        .into_iter()
        .any(|(_, attr)| attr == attribute || attr == "*")
    {
        return false;
    }
    class_inheritance_permits_constant_inner(statements, name.id.as_str(), attribute, visited)
}

fn find_class_def<'a>(statements: &'a [Stmt], name: &str) -> Option<&'a ast::StmtClassDef> {
    statements.iter().find_map(|statement| {
        let Stmt::ClassDef(class) = statement else {
            return None;
        };
        (class.name.as_str() == name).then_some(class)
    })
}

fn is_object_base_expr(base: &Expr) -> bool {
    matches!(base, Expr::Name(name) if name.id.as_str() == "object")
}

fn is_stdlib_unittest_case_base_expr(base: &Expr, statements: &[Stmt]) -> bool {
    let Some(name) = expr_full_name(base) else {
        return false;
    };
    match name.as_str() {
        "unittest.TestCase" | "unittest.IsolatedAsyncioTestCase" => true,
        "TestCase" | "IsolatedAsyncioTestCase" => module_imports_stdlib_unittest(statements),
        _ => false,
    }
}

fn module_imports_stdlib_unittest(statements: &[Stmt]) -> bool {
    statements.iter().any(|statement| match statement {
        Stmt::Import(import) => import
            .names
            .iter()
            .any(|alias| alias.name.as_str() == "unittest"),
        Stmt::ImportFrom(import) if import.module.as_deref() == Some("unittest") => {
            import.names.iter().any(|alias| {
                matches!(
                    alias.name.as_str(),
                    "TestCase" | "IsolatedAsyncioTestCase" | "unittest"
                )
            })
        }
        _ => false,
    })
}

fn class_defines_attribute_dunder(statements: &[Stmt], class_name: &str) -> bool {
    let mut found = false;
    visit_statements(statements, &mut |statement| {
        let Stmt::ClassDef(class) = statement else {
            return;
        };
        if class.name.as_str() != class_name {
            return;
        }
        for member in &class.body {
            let name = match member {
                Stmt::FunctionDef(function) => function.name.as_str(),
                Stmt::AsyncFunctionDef(function) => function.name.as_str(),
                _ => continue,
            };
            if name == "__getattribute__" || name == "__getattr__" {
                found = true;
            }
        }
    });
    found
}

fn class_scalar_name_binding_ranges(
    _source: &SourceText<'_>,
    statements: &[Stmt],
    class_name: &str,
    attribute: &str,
) -> Vec<rustpython_parser::text_size::TextRange> {
    let mut ranges = Vec::new();
    for statement in statements {
        let Stmt::ClassDef(class) = statement else {
            continue;
        };
        if class.name.as_str() != class_name {
            continue;
        }
        visit_class_body_scope(&class.body, &mut |member| match member {
            Stmt::Assign(assign) if assign.targets.len() == 1 => {
                let Expr::Name(name) = &assign.targets[0] else {
                    return;
                };
                if name.id.as_str() == attribute {
                    ranges.push(name.range());
                }
            }
            Stmt::AnnAssign(assign) if assign.simple => {
                let Expr::Name(name) = assign.target.as_ref() else {
                    return;
                };
                if name.id.as_str() == attribute {
                    ranges.push(name.range());
                }
            }
            _ => {}
        });
    }
    ranges
}

fn expr_mentions_class_attribute_unsafely(
    expr: &Expr,
    class_name: &str,
    attribute: &str,
    allowed_bare: &[rustpython_parser::text_size::TextRange],
) -> bool {
    let mut unsafe_mention = false;
    walk_expr(expr, &mut |node| {
        if unsafe_mention {
            return;
        }
        match node {
            Expr::Attribute(attr) if attr.attr.as_str() == attribute => {
                if !class_constant_receiver(attr.value.as_ref(), class_name) {
                    unsafe_mention = true;
                }
            }
            Expr::Name(name) if name.id.as_str() == attribute => {
                if !allowed_bare.iter().any(|site| *site == name.range()) {
                    unsafe_mention = true;
                }
            }
            Expr::Call(call)
                if call_getattr_or_setattr_class_attribute(call, class_name, attribute) =>
            {
                unsafe_mention = true;
            }
            _ => {}
        }
    });
    unsafe_mention
}

fn call_getattr_or_setattr_class_attribute(
    call: &ast::ExprCall,
    class_name: &str,
    attribute: &str,
) -> bool {
    let Expr::Name(func) = call.func.as_ref() else {
        return false;
    };
    if func.id.as_str() != "getattr" && func.id.as_str() != "setattr" {
        return false;
    }
    let Some(subject) = call.args.first() else {
        return false;
    };
    if !class_constant_receiver(subject, class_name) {
        return false;
    }
    let Some(literal) = call.args.get(1).and_then(string_literal_value) else {
        return false;
    };
    literal == attribute
}

fn string_literal_value(expr: &Expr) -> Option<String> {
    let Expr::Constant(constant) = expr else {
        return None;
    };
    match &constant.value {
        ast::Constant::Str(text) => Some(text.clone()),
        _ => None,
    }
}

/// Class-body names bound once to a scalar literal and never written again
/// at class scope (#21909).
fn class_body_scalar_literals(
    source: &SourceText<'_>,
    body: &[Stmt],
) -> std::collections::BTreeMap<String, String> {
    let mut literals = std::collections::BTreeMap::new();
    let mut rejected = std::collections::BTreeSet::new();
    visit_class_body_scope(body, &mut |statement| match statement {
        Stmt::Assign(assign) => {
            if assign.targets.len() != 1 {
                for target in &assign.targets {
                    invalidate_class_body_name(target, &mut literals, &mut rejected);
                }
                return;
            }
            let target = &assign.targets[0];
            let Expr::Name(name) = target else {
                invalidate_class_body_name(target, &mut literals, &mut rejected);
                return;
            };
            let key = name.id.to_string();
            if rejected.contains(&key) {
                return;
            }
            let value_text = text_for_range(source, assign.value.range());
            let Some(canonical) = super::boundary::literal_value(value_text.trim()) else {
                reject_class_body_name(key, &mut literals, &mut rejected);
                return;
            };
            accept_class_body_literal(key, canonical, &mut literals, &mut rejected);
        }
        Stmt::AnnAssign(assign) if assign.simple => {
            let Expr::Name(name) = assign.target.as_ref() else {
                invalidate_class_body_name(&assign.target, &mut literals, &mut rejected);
                return;
            };
            let key = name.id.to_string();
            if rejected.contains(&key) {
                return;
            }
            let Some(value) = assign.value.as_deref() else {
                reject_class_body_name(key, &mut literals, &mut rejected);
                return;
            };
            let value_text = text_for_range(source, value.range());
            let Some(canonical) = super::boundary::literal_value(value_text.trim()) else {
                reject_class_body_name(key, &mut literals, &mut rejected);
                return;
            };
            accept_class_body_literal(key, canonical, &mut literals, &mut rejected);
        }
        Stmt::AugAssign(assign) => {
            invalidate_class_body_name(&assign.target, &mut literals, &mut rejected);
        }
        Stmt::Delete(delete) => {
            for target in &delete.targets {
                invalidate_class_body_name(target, &mut literals, &mut rejected);
            }
        }
        Stmt::For(looped) => {
            invalidate_class_body_name(&looped.target, &mut literals, &mut rejected);
        }
        Stmt::AsyncFor(looped) => {
            invalidate_class_body_name(&looped.target, &mut literals, &mut rejected);
        }
        Stmt::With(with) => {
            for item in &with.items {
                if let Some(target) = &item.optional_vars {
                    invalidate_class_body_name(target, &mut literals, &mut rejected);
                }
            }
        }
        Stmt::AsyncWith(with) => {
            for item in &with.items {
                if let Some(target) = &item.optional_vars {
                    invalidate_class_body_name(target, &mut literals, &mut rejected);
                }
            }
        }
        _ => {}
    });
    literals
}

fn invalidate_class_body_name(
    target: &Expr,
    literals: &mut std::collections::BTreeMap<String, String>,
    rejected: &mut std::collections::BTreeSet<String>,
) {
    match target {
        Expr::Name(name) => reject_class_body_name(name.id.to_string(), literals, rejected),
        Expr::Tuple(tuple) => tuple
            .elts
            .iter()
            .for_each(|element| invalidate_class_body_name(element, literals, rejected)),
        Expr::List(list) => list
            .elts
            .iter()
            .for_each(|element| invalidate_class_body_name(element, literals, rejected)),
        Expr::Starred(starred) => {
            invalidate_class_body_name(starred.value.as_ref(), literals, rejected);
        }
        _ => {}
    }
}

fn reject_class_body_name(
    key: String,
    literals: &mut std::collections::BTreeMap<String, String>,
    rejected: &mut std::collections::BTreeSet<String>,
) {
    rejected.insert(key.clone());
    literals.remove(&key);
}

fn accept_class_body_literal(
    key: String,
    canonical: String,
    literals: &mut std::collections::BTreeMap<String, String>,
    rejected: &mut std::collections::BTreeSet<String>,
) {
    if rejected.contains(&key) {
        return;
    }
    use std::collections::btree_map::Entry;
    match literals.entry(key.clone()) {
        Entry::Vacant(entry) => {
            entry.insert(canonical);
        }
        Entry::Occupied(_) => reject_class_body_name(key, literals, rejected),
    }
}

fn visit_class_body_scope(body: &[Stmt], visit: &mut impl FnMut(&Stmt)) {
    for statement in body {
        match statement {
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => {}
            Stmt::If(branch) => {
                visit(statement);
                visit_class_body_scope(&branch.body, visit);
                visit_class_body_scope(&branch.orelse, visit);
            }
            Stmt::For(looped) => {
                visit(statement);
                visit_class_body_scope(&looped.body, visit);
                visit_class_body_scope(&looped.orelse, visit);
            }
            Stmt::AsyncFor(looped) => {
                visit(statement);
                visit_class_body_scope(&looped.body, visit);
                visit_class_body_scope(&looped.orelse, visit);
            }
            Stmt::While(looped) => {
                visit(statement);
                visit_class_body_scope(&looped.body, visit);
                visit_class_body_scope(&looped.orelse, visit);
            }
            Stmt::With(with) => {
                visit(statement);
                visit_class_body_scope(&with.body, visit);
            }
            Stmt::AsyncWith(with) => {
                visit(statement);
                visit_class_body_scope(&with.body, visit);
            }
            Stmt::Try(try_stmt) => {
                visit(statement);
                visit_class_body_scope(&try_stmt.body, visit);
                for handler in &try_stmt.handlers {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    visit_class_body_scope(&handler.body, visit);
                }
                visit_class_body_scope(&try_stmt.orelse, visit);
                visit_class_body_scope(&try_stmt.finalbody, visit);
            }
            Stmt::TryStar(try_stmt) => {
                visit(statement);
                visit_class_body_scope(&try_stmt.body, visit);
                for handler in &try_stmt.handlers {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    visit_class_body_scope(&handler.body, visit);
                }
                visit_class_body_scope(&try_stmt.orelse, visit);
                visit_class_body_scope(&try_stmt.finalbody, visit);
            }
            Stmt::Match(matched) => {
                visit(statement);
                for case in &matched.cases {
                    visit_class_body_scope(&case.body, visit);
                }
            }
            other => visit(other),
        }
    }
}

/// `(class_name, attribute)` stores through `self`, `cls`, or `ClassName`.
pub(super) fn class_attribute_stores(body: &[Stmt], class_name: &str) -> Vec<(String, String)> {
    let mut bindings = ScopeBindings::default();
    collect_scope_bindings(body, &mut bindings);
    if bindings.opaque {
        return vec![(class_name.to_string(), "*".to_string())];
    }
    let mut out = Vec::new();
    walk_class_attribute_stores(body, class_name, &mut out);
    out
}

fn walk_class_attribute_stores(body: &[Stmt], class_name: &str, out: &mut Vec<(String, String)>) {
    for statement in body {
        match statement {
            Stmt::Assign(assign) => {
                for target in &assign.targets {
                    if let Some(attr) = class_attribute_target(target, class_name) {
                        out.push((class_name.to_string(), attr));
                    }
                }
            }
            Stmt::AnnAssign(assign) => {
                if let Some(attr) = class_attribute_target(assign.target.as_ref(), class_name) {
                    out.push((class_name.to_string(), attr));
                }
            }
            Stmt::AugAssign(assign) => {
                if let Some(attr) = class_attribute_target(&assign.target, class_name) {
                    out.push((class_name.to_string(), attr));
                }
            }
            Stmt::Delete(delete) => {
                for target in &delete.targets {
                    if let Some(attr) = class_attribute_target(target, class_name) {
                        out.push((class_name.to_string(), attr));
                    }
                }
            }
            Stmt::For(looped) => {
                if let Some(attr) = class_attribute_target(&looped.target, class_name) {
                    out.push((class_name.to_string(), attr));
                }
                walk_class_attribute_stores(&looped.body, class_name, out);
                walk_class_attribute_stores(&looped.orelse, class_name, out);
            }
            Stmt::AsyncFor(looped) => {
                if let Some(attr) = class_attribute_target(&looped.target, class_name) {
                    out.push((class_name.to_string(), attr));
                }
                walk_class_attribute_stores(&looped.body, class_name, out);
                walk_class_attribute_stores(&looped.orelse, class_name, out);
            }
            Stmt::If(branch) => {
                walk_class_attribute_stores(&branch.body, class_name, out);
                walk_class_attribute_stores(&branch.orelse, class_name, out);
            }
            Stmt::While(looped) => {
                walk_class_attribute_stores(&looped.body, class_name, out);
                walk_class_attribute_stores(&looped.orelse, class_name, out);
            }
            Stmt::With(with) => {
                for item in &with.items {
                    if let Some(target) = &item.optional_vars
                        && let Some(attr) = class_attribute_target(target, class_name)
                    {
                        out.push((class_name.to_string(), attr));
                    }
                }
                walk_class_attribute_stores(&with.body, class_name, out);
            }
            Stmt::AsyncWith(with) => {
                for item in &with.items {
                    if let Some(target) = &item.optional_vars
                        && let Some(attr) = class_attribute_target(target, class_name)
                    {
                        out.push((class_name.to_string(), attr));
                    }
                }
                walk_class_attribute_stores(&with.body, class_name, out);
            }
            Stmt::Try(try_stmt) => {
                for handler in &try_stmt.handlers {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    walk_class_attribute_stores(&handler.body, class_name, out);
                }
                walk_class_attribute_stores(&try_stmt.body, class_name, out);
                walk_class_attribute_stores(&try_stmt.orelse, class_name, out);
                walk_class_attribute_stores(&try_stmt.finalbody, class_name, out);
            }
            Stmt::TryStar(try_stmt) => {
                for handler in &try_stmt.handlers {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    walk_class_attribute_stores(&handler.body, class_name, out);
                }
                walk_class_attribute_stores(&try_stmt.body, class_name, out);
                walk_class_attribute_stores(&try_stmt.orelse, class_name, out);
                walk_class_attribute_stores(&try_stmt.finalbody, class_name, out);
            }
            Stmt::Match(matched) => {
                for case in &matched.cases {
                    walk_class_attribute_stores(&case.body, class_name, out);
                }
            }
            Stmt::FunctionDef(function) => {
                walk_class_attribute_stores(&function.body, class_name, out);
            }
            Stmt::AsyncFunctionDef(function) => {
                walk_class_attribute_stores(&function.body, class_name, out);
            }
            Stmt::ClassDef(class) => {
                walk_class_attribute_stores(&class.body, class_name, out);
            }
            _ => {}
        }
    }
}

pub(super) fn class_attribute_target(expr: &Expr, class_name: &str) -> Option<String> {
    let Expr::Attribute(attribute) = expr else {
        return None;
    };
    class_constant_receiver(attribute.value.as_ref(), class_name)
        .then(|| attribute.attr.to_string())
}

fn class_constant_receiver(expr: &Expr, class_name: &str) -> bool {
    match expr {
        Expr::Name(name) => {
            matches!(name.id.as_str(), "self" | "cls") || name.id.as_str() == class_name
        }
        Expr::Call(call) => type_self_or_cls_call(call),
        _ => false,
    }
}

fn type_self_or_cls_call(call: &ast::ExprCall) -> bool {
    let Expr::Name(func) = call.func.as_ref() else {
        return false;
    };
    if func.id.as_str() != "type" || call.args.len() != 1 {
        return false;
    }
    matches!(
        call.args.first(),
        Some(Expr::Name(arg)) if matches!(arg.id.as_str(), "self" | "cls")
    )
}

#[cfg(test)]
mod dynamic_module_import_tests;
#[cfg(test)]
mod tests;

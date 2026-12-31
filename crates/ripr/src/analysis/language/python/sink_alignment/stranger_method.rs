//! Assertions that only read what the same-named method of another class
//! returned (#23094).
//!
//! ```python
//! class NoOption(UsageError):
//!     def format_message(self):
//!         return self.message            # new
//!
//! message = FileError("q").format_message()
//! assert message == "Could not open q"
//! ```
//!
//! The assertion spells a word of the changed line, but `FileError` has a
//! `format_message` of its own, so nothing the test compares came from the
//! changed method. The shared word is no evidence.
//!
//! The reader only withholds the changed-word credit, and it needs both sides:
//!
//! - in the owner's file, the other class is a plain top-level class that does
//!   not descend from the changed one, and neither its body nor its bases lead
//!   to the changed class, to a table the file puts it in, or hand the call on
//!   to an object they were given; nor does the method run code of another
//!   file that may lead there ([`way_out`], [`quiet_imports`]);
//! - in the test, every use of the method's name runs on such a class, the
//!   assertion reads nothing but those results and literals, and the changed
//!   class, a subclass of it or a function that uses it is not named. The other
//!   class is given nothing but literals and such results either: a fixture's
//!   value may be an object of the changed class that it then runs.

use super::super::call_failure::builtin;
use super::super::file_class_ancestry::file_class_ancestors;
use super::super::module_constants::{visit_exprs_in_statements, visit_statements, walk_expr};
use super::super::oracles::plain_dotted_name;
use super::super::related_tests::sibling_class_locals;
use super::super::source_facts::parse_module_result;
use super::super::{PythonOwner, PythonTest};
use rustpython_parser::ast::{self, Expr, ExprContext, Mod, Stmt};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

mod quiet_imports;
#[cfg(test)]
mod quiet_imports_tests;
mod refilled;
mod unread_field;
mod way_out;

pub(in crate::analysis::language::python) use quiet_imports::mark_quiet_imports;

/// Builtins that may run any method by name.
const DISPATCHES: [&str; 9] = [
    "getattr", "eval", "exec", "globals", "locals", "vars", "map", "filter", "type",
];

/// Builtins that change nothing in an object they are given.
const READERS: [&str; 12] = [
    "bool",
    "format",
    "hash",
    "id",
    "int",
    "isinstance",
    "len",
    "list",
    "print",
    "repr",
    "str",
    "type",
];

/// Whether all that `assertion` reads was returned by the method `owner` is
/// named for, run on an object of another class of `owner`'s file.
pub(super) fn reads_only_a_stranger(
    test: &PythonTest,
    owner: &PythonOwner,
    source: &str,
    assertion: &str,
) -> bool {
    let Some((parameters, body)) = super::parse_test_function_scope(&test.body_text) else {
        return false;
    };
    let mut mentioned = mentions(&body);
    // `from m import FileError as F`: `F` is `FileError`.
    for import in &test.imports {
        if mentioned.contains(import.alias.as_str()) {
            mentioned.insert(import.imported.clone());
        }
    }
    if !mentioned.contains(owner.name.as_str()) {
        return false;
    }
    let Some(file) = OwnerFile::read(owner, source, &mentioned) else {
        return false;
    };
    if !mentioned.is_disjoint(&file.tainted) {
        return false;
    }
    let classes: BTreeSet<String> = file
        .strangers
        .iter()
        .flat_map(|class| sibling_class_locals(test, owner, class))
        .collect();
    let mut reads = Reads {
        method: owner.name.as_str(),
        classes,
        objects: BTreeSet::new(),
        results: BTreeSet::new(),
        literals: test
            .direct_parametrized
            .iter()
            .filter(|name| !test.parametrized_unread.contains(name))
            .filter(|name| {
                !test
                    .parametrized_constructions
                    .iter()
                    .any(|(built, _)| built == *name)
            })
            .cloned()
            .collect(),
    };
    reads.bind(&parameters, &body);
    reads.every_use_is_a_strangers(&body)
        && asserted(assertion).is_some_and(|values| reads.all(&values) == Some(true))
}

/// Every name and attribute the statements spell.
fn mentions(statements: &[Stmt]) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    visit_exprs_in_statements(statements, &mut |expr| {
        match expr {
            Expr::Name(name) => found.insert(name.id.to_string()),
            Expr::Attribute(attribute) => found.insert(attribute.attr.to_string()),
            _ => false,
        };
    });
    found
}

struct OwnerFile {
    /// Names of the file through which the owner's class may be reached.
    tainted: BTreeSet<String>,
    /// Classes whose method of the owner's name never runs the owner.
    strangers: Vec<String>,
}

impl OwnerFile {
    /// Reads the classes the test mentions. `None` for a nested class and for a
    /// file that does not parse.
    fn read(owner: &PythonOwner, source: &str, mentioned: &BTreeSet<String>) -> Option<Self> {
        let class = owner.class_path.as_str();
        if class.is_empty() || class.contains('.') {
            return None;
        }
        let Ok(Mod::Module(module)) = parse_module_result(&owner.file, source) else {
            return None;
        };
        let parts: Vec<(Vec<String>, BTreeSet<String>)> = module
            .body
            .iter()
            .map(|part| (defined(part), mentions(std::slice::from_ref(part))))
            .collect();
        let mut tainted = BTreeSet::from([class.to_string()]);
        loop {
            let before = tainted.len();
            for (names, mentions) in &parts {
                if !mentions.is_disjoint(&tainted) {
                    tainted.extend(names.iter().cloned());
                }
            }
            let given = handed_over(&module.body, class, &tainted);
            tainted.extend(given);
            if tainted.len() == before {
                break;
            }
        }
        let known: BTreeSet<&str> = parts
            .iter()
            .flat_map(|(names, _)| names.iter().map(String::as_str))
            .collect();
        let classes = top_level_classes(&module.body);
        let ancestors = file_class_ancestors(&module.body);
        let way_out = way_out::WayOut::read(&module.body, &owner.name);
        let strangers = classes
            .keys()
            .filter(|name| mentioned.contains(**name) && !tainted.contains(**name))
            .filter(|name| {
                // One definition: a second one, also under an `if`, may differ.
                parts
                    .iter()
                    .flat_map(|(names, _)| names)
                    .filter(|other| other.as_str() == **name)
                    .count()
                    == 1
            })
            .filter(|name| {
                let Some(Some(above)) = ancestors.get(**name) else {
                    return false;
                };
                let mut methods = std::iter::once(**name)
                    .chain(above.iter().map(String::as_str))
                    .filter_map(|class| classes.get(class))
                    .flat_map(|class| methods_named(class, &owner.name))
                    .peekable();
                methods.peek().is_some()
                    && methods.all(|method| answers_itself(method, &owner.name, &known))
            })
            .filter(|name| {
                let chain = chain_of(name, &ancestors, &classes);
                way_out.of_class(&chain).is_some_and(|names| {
                    names.iter().all(|name| owner.quiet_imports.contains(name))
                })
            })
            .map(|name| (*name).to_string())
            .collect();
        Some(Self { tainted, strangers })
    }
}

fn top_level_classes(body: &[Stmt]) -> BTreeMap<&str, &ast::StmtClassDef> {
    body.iter()
        .filter_map(|part| match part {
            Stmt::ClassDef(found) => Some((found.name.as_str(), found)),
            _ => None,
        })
        .collect()
}

/// The class called `name` and those of its bases the file has.
fn chain_of<'a>(
    name: &str,
    ancestors: &BTreeMap<String, Option<Vec<String>>>,
    classes: &BTreeMap<&str, &'a ast::StmtClassDef>,
) -> Vec<&'a ast::StmtClassDef> {
    let above = ancestors.get(name).into_iter().flatten().flatten();
    std::iter::once(name)
        .chain(above.map(String::as_str))
        .filter_map(|class| classes.get(class).copied())
        .collect()
}

/// Names of the file that running it hands `class` to: `REGISTRY` for
/// `REGISTRY["c"] = Changed()`, for `REGISTRY.append(Changed)` and for a
/// decorator of `Changed` whose function writes to `REGISTRY`. A statement that
/// spells a name of `tainted`, such as `made` for `made = Changed()`, hands it
/// on in the same way. A class that
/// reads `REGISTRY` may run the changed method on what it finds there.
fn handed_over(body: &[Stmt], class: &str, tainted: &BTreeSet<String>) -> BTreeSet<String> {
    let mut spelled: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for part in body {
        // A decorator such as `@dataclass` keeps no class.
        if keeps_nothing(part) {
            continue;
        }
        let mentions = mentions(std::slice::from_ref(part));
        for name in defined(part) {
            spelled.entry(name).or_default().extend(mentions.clone());
        }
    }
    let ancestors = file_class_ancestors(body);
    let descends = |name: &str, from: &str| match ancestors.get(name) {
        Some(Some(above)) => above.iter().any(|above| above == from),
        Some(None) => true,
        None => false,
    };
    let is_changed = |name: &str| name == class || descends(name, class);
    let mut open: Vec<String> = Vec::new();
    for part in body {
        match part {
            Stmt::ClassDef(found) if is_changed(found.name.as_str()) => {
                let keywords = found.keywords.iter().map(|keyword| &keyword.value);
                for expr in found.decorator_list.iter().chain(keywords) {
                    open.extend(names_in(expr));
                }
            }
            // `__init_subclass__` sees every class below it.
            Stmt::ClassDef(found)
                if !methods_named(found, "__init_subclass__").is_empty()
                    && descends(class, found.name.as_str()) =>
            {
                open.push(found.name.to_string());
            }
            Stmt::ClassDef(_)
            | Stmt::FunctionDef(_)
            | Stmt::AsyncFunctionDef(_)
            | Stmt::Import(_)
            | Stmt::ImportFrom(_) => {}
            plain => {
                // Another file may put anything in an empty table.
                if binds_an_empty_table(plain) {
                    open.extend(defined(plain));
                }
                let names = mentions(std::slice::from_ref(plain));
                if names
                    .iter()
                    .any(|name| tainted.contains(name) || is_changed(name))
                {
                    open.extend(names);
                }
            }
        }
    }
    let mut given = BTreeSet::new();
    while let Some(name) = open.pop() {
        if let Some(more) = spelled.get(&name)
            && given.insert(name)
        {
            open.extend(more.iter().cloned());
        }
    }
    // What a base class writes to was read above. The base itself is shared by
    // classes that have nothing to do with the changed one.
    given.retain(|name| !matches!(ancestors.get(class), Some(Some(above)) if above.contains(name)));
    given
}

/// `REGISTRY = {}`, `REGISTRY: dict = dict()`.
fn binds_an_empty_table(statement: &Stmt) -> bool {
    let value = match statement {
        Stmt::Assign(assign) => assign.value.as_ref(),
        Stmt::AnnAssign(assign) => match &assign.value {
            Some(value) => value.as_ref(),
            None => return false,
        },
        _ => return false,
    };
    match value {
        Expr::Dict(dict) => dict.values.is_empty(),
        Expr::List(list) => list.elts.is_empty(),
        Expr::Call(call) => plain_dotted_name(&call.func).is_some_and(|name| match name.as_str() {
            "dict" | "list" | "set" => call.args.is_empty() && call.keywords.is_empty(),
            "defaultdict" | "collections.defaultdict" | "WeakValueDictionary" => true,
            _ => false,
        }),
        _ => false,
    }
}

/// `from dataclasses import dataclass` and the like.
fn keeps_nothing(statement: &Stmt) -> bool {
    const MODULES: [&str; 8] = [
        "__future__",
        "abc",
        "attr",
        "attrs",
        "dataclasses",
        "enum",
        "functools",
        "typing",
    ];
    match statement {
        Stmt::Import(found) => found
            .names
            .iter()
            .all(|alias| MODULES.contains(&alias.name.as_str())),
        Stmt::ImportFrom(found) => found
            .module
            .as_ref()
            .is_some_and(|module| MODULES.contains(&module.as_str())),
        _ => false,
    }
}

/// The names an expression spells.
fn names_in(expr: &Expr) -> Vec<String> {
    let mut names = Vec::new();
    walk_expr(expr, &mut |inner| {
        if let Expr::Name(name) = inner {
            names.push(name.id.to_string());
        }
    });
    names
}

/// The names a top-level statement binds, in nested blocks too.
fn defined(statement: &Stmt) -> Vec<String> {
    match statement {
        Stmt::ClassDef(class) => return vec![class.name.to_string()],
        Stmt::FunctionDef(function) => return vec![function.name.to_string()],
        Stmt::AsyncFunctionDef(function) => return vec![function.name.to_string()],
        _ => {}
    }
    let mut names = Vec::new();
    let mut import = |aliases: &[ast::Alias]| {
        for alias in aliases {
            let bound = alias.asname.as_ref().unwrap_or(&alias.name).as_str();
            names.push(bound.split('.').next().unwrap_or(bound).to_string());
        }
    };
    visit_statements(std::slice::from_ref(statement), &mut |inner| match inner {
        Stmt::Import(found) => import(&found.names),
        Stmt::ImportFrom(found) => import(&found.names),
        _ => {}
    });
    visit_statements(std::slice::from_ref(statement), &mut |inner| match inner {
        Stmt::ClassDef(class) => names.push(class.name.to_string()),
        Stmt::FunctionDef(function) => names.push(function.name.to_string()),
        Stmt::AsyncFunctionDef(function) => names.push(function.name.to_string()),
        _ => {}
    });
    visit_exprs_in_statements(std::slice::from_ref(statement), &mut |expr| {
        if let Expr::Name(name) = expr
            && matches!(name.ctx, ExprContext::Store)
        {
            names.push(name.id.to_string());
        }
    });
    names
}

/// Each `def` of the name written directly in the class body. A name bound any
/// other way (`run = other`) is not a method this reader can judge, so the
/// statement itself is handed back and fails [`answers_itself`].
fn methods_named<'a>(class: &'a ast::StmtClassDef, name: &str) -> Vec<&'a Stmt> {
    class
        .body
        .iter()
        .filter(|statement| defined(statement).iter().any(|bound| bound == name))
        .collect()
}

/// Whether the method runs no method of its own name on another object and
/// calls no value it was handed.
fn answers_itself(method: &Stmt, name: &str, known: &BTreeSet<&str>) -> bool {
    let body = match method {
        Stmt::FunctionDef(function) => &function.body,
        Stmt::AsyncFunctionDef(function) => &function.body,
        _ => return false,
    };
    let mut itself = true;
    visit_exprs_in_statements(std::slice::from_ref(method), &mut |expr| match expr {
        Expr::Attribute(attribute) if attribute.attr.as_str() == name => {
            itself &= matches!(attribute.value.as_ref(), Expr::Call(call)
                if matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == "super"));
        }
        Expr::Call(call) => {
            itself &= match call.func.as_ref() {
                Expr::Name(name) => {
                    let name = name.id.as_str();
                    !DISPATCHES.contains(&name) && (known.contains(name) || builtin(name))
                }
                Expr::Attribute(_) => true,
                _ => false,
            };
        }
        Expr::Name(name) if matches!(name.ctx, ExprContext::Store) => {
            // `len = given` makes a known name any value.
            itself &= !known.contains(name.id.as_str()) && !builtin(name.id.as_str());
        }
        _ => {}
    });
    itself
        && !body.is_empty()
        && parameters_of(method)
            .iter()
            .all(|name| !calls_name(body, name))
}

fn parameters_of(method: &Stmt) -> Vec<String> {
    match method {
        Stmt::FunctionDef(function) => super::argument_names(&function.args),
        Stmt::AsyncFunctionDef(function) => super::argument_names(&function.args),
        _ => Vec::new(),
    }
}

fn calls_name(body: &[Stmt], name: &str) -> bool {
    let mut called = false;
    visit_exprs_in_statements(body, &mut |expr| {
        if let Expr::Call(call) = expr {
            called |= matches!(call.func.as_ref(), Expr::Name(found) if found.id.as_str() == name);
        }
    });
    called
}

/// The values an `assert` or one unittest check reads.
fn asserted(text: &str) -> Option<Vec<Expr>> {
    let text = super::dedent_python(text);
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<python-assertion>"), &text)
    else {
        return None;
    };
    let mut statements = module.body.into_iter();
    let (Some(only), None) = (statements.next(), statements.next()) else {
        return None;
    };
    match only {
        Stmt::Assert(assert) => Some(vec![*assert.test]),
        Stmt::Expr(alone) => match *alone.value {
            Expr::Call(call)
                if call.keywords.is_empty()
                    && plain_dotted_name(&call.func)
                        .is_some_and(|name| name.starts_with("self.assert")) =>
            {
                Some(call.args)
            }
            _ => None,
        },
        _ => None,
    }
}

struct Reads<'a> {
    method: &'a str,
    /// Spellings of the other classes in this test.
    classes: BTreeSet<String>,
    /// Names bound once, to an object of one of them.
    objects: BTreeSet<String>,
    /// Names bound once, to what the method returned on one of them.
    results: BTreeSet<String>,
    /// Names bound once to a literal, and values of a parametrize table.
    literals: BTreeSet<String>,
}

impl Reads<'_> {
    fn bind(&mut self, parameters: &[String], body: &[Stmt]) {
        let mut stores: BTreeMap<String, usize> = BTreeMap::new();
        for name in parameters {
            *stores.entry(name.clone()).or_default() += 1;
        }
        visit_exprs_in_statements(body, &mut |expr| {
            if let Expr::Name(name) = expr
                && !matches!(name.ctx, ExprContext::Load)
            {
                *stores.entry(name.id.to_string()).or_default() += 1;
            }
        });
        visit_statements(body, &mut |statement| {
            let handlers = match statement {
                Stmt::Try(tried) => &tried.handlers,
                Stmt::TryStar(tried) => &tried.handlers,
                _ => return,
            };
            for ast::ExceptHandler::ExceptHandler(handler) in handlers {
                if let Some(name) = &handler.name {
                    *stores.entry(name.to_string()).or_default() += 1;
                }
            }
        });
        self.literals.retain(|name| stores.get(name) == Some(&1));
        visit_statements(body, &mut |statement| {
            let Stmt::Assign(assign) = statement else {
                return;
            };
            let [Expr::Name(target)] = assign.targets.as_slice() else {
                return;
            };
            let name = target.id.as_str();
            if stores.get(name) != Some(&1) {
                return;
            }
            if self.is_stranger(&assign.value) {
                self.objects.insert(name.to_string());
            } else if matches!(assign.value.as_ref(), Expr::Constant(_)) {
                self.literals.insert(name.to_string());
            } else if self.read(&assign.value) == Some(true) {
                self.results.insert(name.to_string());
            }
        });
    }

    /// `FileError(..)`, or a name bound to one.
    fn is_stranger(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Name(name) => self.objects.contains(name.id.as_str()),
            Expr::Call(call) => {
                plain_dotted_name(&call.func).is_some_and(|callee| self.classes.contains(&callee))
                    && self.given_nothing_unread(call)
            }
            _ => false,
        }
    }

    /// Whether every argument is a literal or comes from another class too. Any
    /// other value may be an object of the changed class, or hold one, and
    /// `self.inner.show()` or `str(self.inner)` then runs the changed method.
    fn given_nothing_unread(&self, call: &ast::ExprCall) -> bool {
        call.args
            .iter()
            .chain(call.keywords.iter().map(|keyword| &keyword.value))
            .all(|value| self.is_stranger(value) || self.read(value).is_some())
    }

    /// `FileError(..).format_message`, called or not.
    fn runs_stranger(&self, expr: &Expr) -> bool {
        matches!(expr, Expr::Attribute(attribute)
            if attribute.attr.as_str() == self.method && self.is_stranger(&attribute.value))
    }

    fn every_use_is_a_strangers(&self, body: &[Stmt]) -> bool {
        let mut all = true;
        visit_statements(body, &mut |statement| all &= !self.names_a_part(statement));
        visit_exprs_in_statements(body, &mut |expr| {
            all &= !self.may_be_handed_more(expr);
            if let Expr::Attribute(attribute) = expr
                && attribute.attr.as_str() == self.method
            {
                all &= self.runs_stranger(expr);
            }
        });
        all
    }

    /// Whether `expr` may put a value into another class's object that the test
    /// did not build from literals: `other.inner = inner`, `other.add(inner)`,
    /// `other.kids.append(make())` and `fill(other)`. What the object then runs
    /// on it may be the changed method, also under a second name.
    fn may_be_handed_more(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Attribute(ast::ExprAttribute { ctx, .. })
            | Expr::Subscript(ast::ExprSubscript { ctx, .. }) => {
                matches!(ctx, ExprContext::Store) && self.is_part_of_stranger(expr)
            }
            Expr::Call(call) => {
                if self.is_part_of_stranger(&call.func) {
                    return !self.given_nothing_unread(call);
                }
                let callee = plain_dotted_name(&call.func).unwrap_or_default();
                let only_reads = READERS.contains(&callee.as_str())
                    || callee.starts_with("self.assert")
                    || self.classes.contains(&callee);
                !only_reads
                    && call
                        .args
                        .iter()
                        .chain(call.keywords.iter().map(|keyword| &keyword.value))
                        .any(|value| self.is_part_of_stranger(value))
            }
            _ => false,
        }
    }

    /// `other`, `other.kids`, `other.kids[0]`: not what a call returns.
    fn is_part_of_stranger(&self, expr: &Expr) -> bool {
        match expr {
            // `FileError.kids`: every object of the class shares it.
            Expr::Attribute(attribute) => {
                self.is_part_of_stranger(&attribute.value)
                    || plain_dotted_name(&attribute.value)
                        .is_some_and(|class| self.classes.contains(&class))
            }
            Expr::Subscript(subscript) => self.is_part_of_stranger(&subscript.value),
            Expr::Starred(starred) => self.is_part_of_stranger(&starred.value),
            other => self.is_stranger(other),
        }
    }

    /// `kids = other.kids`: a second name, under which it may grow.
    fn names_a_part(&self, statement: &Stmt) -> bool {
        let value = match statement {
            Stmt::Assign(assign) => assign.value.as_ref(),
            Stmt::AnnAssign(ast::StmtAnnAssign {
                value: Some(value), ..
            }) => value.as_ref(),
            _ => return false,
        };
        !self.is_stranger(value) && self.is_part_of_stranger(value)
    }

    /// Whether the expression reads a stranger's result, or `None` when it
    /// reads something this module does not follow.
    fn read(&self, expr: &Expr) -> Option<bool> {
        match expr {
            Expr::Constant(_) => Some(false),
            Expr::Name(name) => {
                let name = name.id.as_str();
                if self.results.contains(name) {
                    Some(true)
                } else {
                    self.literals.contains(name).then_some(false)
                }
            }
            Expr::Call(call) if self.runs_stranger(&call.func) => {
                self.given_nothing_unread(call).then_some(true)
            }
            Expr::Call(call) => {
                let of = match call.func.as_ref() {
                    Expr::Name(name) if builtin(name.id.as_str()) => false,
                    Expr::Attribute(attribute) => self.read(&attribute.value)?,
                    _ => return None,
                };
                let given = self.all(&call.args)?;
                let named = call.keywords.iter().try_fold(false, |seen, keyword| {
                    self.read(&keyword.value).map(|read| seen | read)
                })?;
                Some(of | given | named)
            }
            Expr::Await(awaited) => self.read(&awaited.value),
            Expr::Attribute(attribute) => self.read(&attribute.value),
            Expr::Subscript(subscript) => {
                Some(self.read(&subscript.value)? | self.read(&subscript.slice)?)
            }
            Expr::Slice(slice) => [&slice.lower, &slice.upper, &slice.step]
                .into_iter()
                .flatten()
                .try_fold(false, |seen, bound| {
                    self.read(bound).map(|read| seen | read)
                }),
            Expr::Compare(compare) => {
                Some(self.read(&compare.left)? | self.all(&compare.comparators)?)
            }
            Expr::BoolOp(operation) => self.all(&operation.values),
            Expr::BinOp(operation) => {
                Some(self.read(&operation.left)? | self.read(&operation.right)?)
            }
            Expr::UnaryOp(operation) => self.read(&operation.operand),
            Expr::Tuple(tuple) => self.all(&tuple.elts),
            Expr::List(list) => self.all(&list.elts),
            Expr::Set(set) => self.all(&set.elts),
            Expr::Dict(dict) => {
                // `**more` has no key.
                let keys = dict.keys.iter().try_fold(false, |seen, key| {
                    self.read(key.as_ref()?).map(|read| seen | read)
                })?;
                Some(keys | self.all(&dict.values)?)
            }
            Expr::JoinedStr(text) => self.all(&text.values),
            Expr::FormattedValue(value) => self.read(&value.value),
            _ => None,
        }
    }

    fn all(&self, values: &[Expr]) -> Option<bool> {
        values.iter().try_fold(false, |seen, value| {
            self.read(value).map(|read| seen | read)
        })
    }
}

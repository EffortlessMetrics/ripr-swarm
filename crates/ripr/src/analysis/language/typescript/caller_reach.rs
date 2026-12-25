//! Finds a test that runs a changed function through other functions (#21293).
//!
//! The related-test graph follows a caller only when every step is a call it
//! can name, because a test it relates can earn credit. What it cannot follow
//! (a member of an exported object, a callback, a factory, a long chain) used
//! to end in "no test found", also for functions a whole suite runs:
//!
//! ```ts
//! // utils.js                          // AxiosError.js
//! const toJSONObject = (obj) => ...;   import utils from "./utils.js";
//! export default { toJSONObject };     class AxiosError { toJSON() { return utils.toJSONObject(..) } }
//! ```
//!
//! This reading walks back from the changed function over every top-level
//! declaration that names it, or names a declaration found before, through
//! imports and re-exports, until a test file uses one of them. It does not
//! show that the function runs, let alone that a test notices a change: it
//! only replaces the confident "no test found" with "cannot tell", and names
//! the test and what it uses. A function that no used code names keeps
//! `no_static_path`.
//!
//! A method or constructor starts from its class and is followed where the
//! class is named beside it (#21371): `Ky.create(..)`, `new Ky(..)`. A test
//! file that calls the changed function outside any test, as in immer's
//! `enableMapSet()`, is named the same way.

use super::discovery::is_test_file;
use super::offpath_mocks::{Edge, ModuleGraph, ModuleGraphInputs, import_specifiers};
use super::parse::parse_on_worker;
use super::paths::normalized_path;
use super::related_tests::normalized_module_path;
use super::source_type_for;
use super::types::{TypeScriptOwner, TypeScriptTest};
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_syntax::scope::ScopeFlags;
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Declarations followed for one changed function, and modules read for all
/// of them. Past either the finding keeps `no_static_path`.
const MAX_PLACES: usize = 4_000;
const MAX_MODULES: usize = 1_500;

/// The test and the name it uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CallerReach {
    pub(crate) caller: String,
    pub(crate) test_file: PathBuf,
    /// The test file calls the changed function itself, outside any test.
    pub(crate) setup: bool,
}

/// What one module declares, imports and exports, by name only.
#[derive(Clone, Debug, Default)]
struct ModuleNames {
    declarations: Vec<Declared>,
    /// What the other top-level statements use: `describe(..)` in a test file.
    loose: Uses,
    /// What the file calls in a top-level statement that passes no function:
    /// `enableMapSet()`, not `describe(.., () => ..)`.
    setup: Uses,
    imports: Vec<Imported>,
    /// `export { local as exported }`; a declaration's own export is here too.
    exports: Vec<(String, String)>,
    /// `export { imported as exported } from "source"`; `None` for the whole
    /// module (`export * as exported`).
    forwards: Vec<(String, Option<String>, String)>,
    /// `export * from "source"`.
    stars: Vec<String>,
    supplied: Supplied,
}

/// How often a file gives a member or a name something to hold: a class
/// member, an object key, `x.member = ..`, `define(x, "member")`. One beside
/// the method that is followed may replace it.
#[derive(Clone, Debug, Default)]
struct Supplied {
    members: HashMap<String, usize>,
    /// Those a class gives its instances: inside a class body, or by
    /// `Known.prototype.member = ..`.
    of_classes: HashMap<String, usize>,
    /// Class bodies around the code being read.
    depth: usize,
    /// `Known = ..`.
    names: BTreeSet<String>,
    /// A class has a member whose name is a variable: `[key]() {}`.
    any: bool,
}

/// One top-level declaration and the names its code uses.
#[derive(Clone, Debug, Default)]
struct Declared {
    name: String,
    uses: Uses,
    /// What each named property of an object literal or member of a class uses.
    members: Vec<(String, Uses)>,
    /// The class it extends, whose members it has too.
    extends: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct Uses {
    names: BTreeSet<String>,
    /// Property names read or called on anything.
    properties: BTreeSet<String>,
    /// Names the function or block being read binds, which hide the ones
    /// around it.
    bound: BTreeSet<String>,
    /// Members read on `this`.
    this: BTreeSet<String>,
    /// Members read on `super`.
    inherited: BTreeSet<String>,
}

#[derive(Clone, Debug)]
struct Imported {
    local: String,
    /// `None` for the namespace object.
    imported: Option<String>,
    source: String,
}

/// A name another declaration can use: an export of a module or a
/// declaration inside it, and the property of it that leads to the owner.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Place {
    module: String,
    exported: bool,
    name: String,
    member: Option<String>,
    /// Still the changed function itself, under an exported name.
    owner: bool,
}

/// The default export of a module, as `import x from` names it.
const DEFAULT: &str = "default";

/// The member a `new` uses.
const CONSTRUCTOR: &str = "constructor";

/// The reading for one run. Nothing is read before the first owner asks.
pub(crate) struct CallerReachIndex<'a> {
    graph: ModuleGraph<'a>,
    /// Test files with a test that asserts something, and the modules each
    /// one mocks.
    asserting: HashMap<String, Vec<String>>,
    /// Module path to the files that name it in a specifier.
    importers: OnceCell<HashMap<String, Vec<&'a PathBuf>>>,
    modules: RefCell<HashMap<String, Rc<ModuleNames>>>,
}

impl<'a> CallerReachIndex<'a> {
    pub(crate) fn new(inputs: &'a ModuleGraphInputs<'a>, tests: &[TypeScriptTest]) -> Self {
        let mut asserting: HashMap<String, Vec<String>> = HashMap::new();
        for test in tests.iter().filter(|test| !test.assertions.is_empty()) {
            asserting
                .entry(normalized_path(&test.file))
                .or_insert_with(|| {
                    test.mocks_in_file
                        .iter()
                        .map(|mock| mock.specifier().to_string())
                        .collect()
                });
        }
        Self {
            graph: ModuleGraph::new(inputs),
            asserting,
            importers: OnceCell::new(),
            modules: RefCell::default(),
        }
    }

    fn importers(&self) -> &HashMap<String, Vec<&'a PathBuf>> {
        self.importers.get_or_init(|| {
            let mut files: Vec<(&'a PathBuf, &'a String)> =
                self.graph.inputs.sources.iter().collect();
            files.sort_by(|left, right| left.0.cmp(right.0));
            let mut importers: HashMap<String, Vec<&'a PathBuf>> = HashMap::new();
            for (file, source) in files {
                for specifier in import_specifiers(source) {
                    if let Edge::Module(module) = self.graph.resolve(file, &specifier) {
                        let listed = importers.entry(module).or_default();
                        if listed.last() != Some(&file) {
                            listed.push(file);
                        }
                    }
                }
            }
            importers
        })
    }

    fn module(&self, file: &Path) -> Option<Rc<ModuleNames>> {
        let key = normalized_path(file);
        if let Some(known) = self.modules.borrow().get(&key) {
            return Some(Rc::clone(known));
        }
        if self.modules.borrow().len() >= MAX_MODULES {
            return None;
        }
        let names = self
            .graph
            .sources
            .get(&key)
            .and_then(|source| module_names(file, source))
            .unwrap_or_default();
        let names = Rc::new(names);
        self.modules.borrow_mut().insert(key, Rc::clone(&names));
        Some(names)
    }

    /// The nearest test that uses something whose code leads to `owner`.
    pub(crate) fn reach(&self, owner: &TypeScriptOwner) -> Option<CallerReach> {
        if self.asserting.is_empty() {
            return None;
        }
        // Which class a value has is not read here, so a method is followed
        // only where the code names its class too.
        let (name, member) = match &owner.class_name {
            Some(class) => (class.clone(), Some(owner.name.clone())),
            None => (owner.name.clone(), None),
        };
        let start = Place {
            module: normalized_module_path(&owner.file),
            exported: false,
            name,
            member,
            owner: true,
        };
        // Each place with the one it was reached from.
        let mut seen: HashMap<Place, Option<Place>> = HashMap::from([(start.clone(), None)]);
        let mut queue = VecDeque::from([start]);
        let stem = file_stem(&owner.file);
        while let Some(place) = queue.pop_front() {
            let mut tests = Vec::new();
            for next in self.users(&place)? {
                match next {
                    // A test that names the owner itself is the related-test
                    // graph's to read.
                    User::Test(test_file) if !place.owner => {
                        if !self.replaces(&test_file, &place, &seen)
                            && !self.supplies(&test_file, &place, &seen, owner)
                        {
                            tests.push(test_file);
                        }
                    }
                    User::Test(_) => {}
                    User::Setup(test_file) => {
                        if !self.replaces(&test_file, &place, &seen)
                            && !self.supplies(&test_file, &place, &seen, owner)
                        {
                            return Some(CallerReach {
                                caller: shown(&place),
                                test_file,
                                setup: true,
                            });
                        }
                    }
                    User::Place(next) => {
                        if !seen.contains_key(&next) {
                            if seen.len() > MAX_PLACES {
                                return None;
                            }
                            seen.insert(next.clone(), Some(place.clone()));
                            queue.push_back(next);
                        }
                    }
                }
            }
            // The suite of the owner's own module says the most.
            let named = tests
                .iter()
                .position(|file| file_stem(file).split('.').next() == Some(stem.as_str()))
                // `persistAsync.test.ts`
                .or_else(|| {
                    tests
                        .iter()
                        .position(|file| file_stem(file).starts_with(&stem))
                });
            if !tests.is_empty() {
                return Some(CallerReach {
                    caller: shown(&place),
                    test_file: tests.swap_remove(named.unwrap_or(0)),
                    setup: false,
                });
            }
        }
        None
    }

    /// Whether the test file mocks a module between it and the owner, or
    /// spies on a name on the way.
    fn replaces(
        &self,
        test_file: &Path,
        place: &Place,
        seen: &HashMap<Place, Option<Place>>,
    ) -> bool {
        let key = normalized_path(test_file);
        let mocked: Vec<Edge> = self
            .asserting
            .get(&key)
            .into_iter()
            .flatten()
            .map(|mock| self.graph.resolve(test_file, mock))
            .collect();
        let spied = self
            .graph
            .sources
            .get(&key)
            .filter(|source| source.contains("spyOn") || source.contains("replaceProperty"));
        let mut at = Some(place);
        while let Some(place) = at {
            if mocked.contains(&Edge::Module(place.module.clone())) {
                return true;
            }
            let quoted = |name: &str| {
                spied.is_some_and(|source| {
                    ['"', '\'', '`']
                        .iter()
                        .any(|quote| source.contains(&format!("{quote}{name}{quote}")))
                })
            };
            if quoted(&place.name) || place.member.as_deref().is_some_and(quoted) {
                return true;
            }
            at = seen.get(place).and_then(Option::as_ref);
        }
        false
    }

    /// Whether a file on the way from a changed method to the test may put
    /// something else in the place of that method, or of one that calls it: a
    /// subclass with its own, a field, an assignment, a stub in the test.
    fn supplies(
        &self,
        test_file: &Path,
        place: &Place,
        seen: &HashMap<Place, Option<Place>>,
        owner: &TypeScriptOwner,
    ) -> bool {
        if owner.class_name.is_none() {
            return false;
        }
        let mut files: BTreeSet<&Path> = BTreeSet::from([test_file]);
        let mut members: BTreeSet<(&str, Option<&Path>)> = BTreeSet::new();
        let mut names: BTreeSet<&str> = BTreeSet::new();
        let mut at = Some(place);
        while let Some(step) = at {
            let file = self
                .graph
                .files
                .get(&step.module)
                .map(|file| file.as_path());
            files.extend(file);
            if let Some(member) = &step.member {
                // An inherited member has no declaration here to leave out.
                let declared = step.owner
                    || file
                        .and_then(|file| self.module(file))
                        .is_some_and(|module| module.declares(&step.name, member));
                members.insert((member, file.filter(|_| declared)));
                names.insert(&step.name);
            }
            at = seen.get(step).and_then(Option::as_ref);
        }
        files.iter().any(|file| {
            self.module(file).is_none_or(|module| {
                let supplied = &module.supplied;
                // `ky.create = ..` elsewhere is a member of another object.
                let given = if *file == test_file || *file == owner.file {
                    &supplied.members
                } else {
                    &supplied.of_classes
                };
                supplied.any
                    || names.iter().any(|name| supplied.names.contains(*name))
                    || members.iter().any(|(member, _)| {
                        let own = members.contains(&(*member, Some(*file)));
                        *member != CONSTRUCTOR
                            && given.get(*member).copied().unwrap_or(0) > usize::from(own)
                    })
            })
        })
    }

    /// Everything that uses `place` directly.
    fn users(&self, place: &Place) -> Option<Vec<User>> {
        if place.exported {
            return self.importing_users(place);
        }
        let Some(file) = self.graph.files.get(&place.module) else {
            return Some(Vec::new());
        };
        let module = self.module(file)?;
        let mut users: Vec<User> = module
            .exports
            .iter()
            .filter(|(_, local)| *local == place.name)
            .map(|(exported, _)| {
                User::Place(Place {
                    exported: true,
                    name: exported.clone(),
                    ..place.clone()
                })
            })
            .collect();
        users.extend(declarations_using(
            &module,
            &place.module,
            std::slice::from_ref(&place.name),
            place.member.as_deref(),
        ));
        Some(users)
    }

    fn importing_users(&self, place: &Place) -> Option<Vec<User>> {
        let mut users = Vec::new();
        let Some(importers) = self.importers().get(&place.module) else {
            return Some(users);
        };
        for file in importers {
            let module = self.module(file)?;
            let path = normalized_module_path(file);
            let from = |source: &str| {
                self.graph.resolve(file, source) == Edge::Module(place.module.clone())
            };
            for (exported, imported, source) in &module.forwards {
                if !from(source) {
                    continue;
                }
                let member = match imported {
                    Some(imported) if *imported == place.name => place.member.clone(),
                    Some(_) => continue,
                    None => Some(place.name.clone()),
                };
                let owner = place.owner;
                users.push(User::Place(Place {
                    module: path.clone(),
                    exported: true,
                    name: exported.clone(),
                    member,
                    owner,
                }));
            }
            if place.name != DEFAULT && module.stars.iter().any(|source| from(source)) {
                users.push(User::Place(Place {
                    module: path.clone(),
                    ..place.clone()
                }));
            }
            for import in &module.imports {
                let member = match &import.imported {
                    Some(imported) if *imported == place.name => place.member.clone(),
                    // `require` of an ES module, or a default import of a
                    // CommonJS one, is the namespace.
                    Some(imported) if imported != DEFAULT => continue,
                    _ if place.name == DEFAULT => place.member.clone(),
                    _ => Some(place.name.clone()),
                };
                if !from(&import.source) {
                    continue;
                }
                let locals = std::slice::from_ref(&import.local);
                let found = declarations_using(&module, &path, locals, member.as_deref());
                let loose = module.loose.has(locals, member.as_deref());
                if is_test_file(file) && self.asserting.contains_key(&normalized_path(file)) {
                    if place.owner && module.setup.has(locals, member.as_deref()) {
                        users.push(User::Setup((*file).clone()));
                    }
                    if loose || !found.is_empty() {
                        users.push(User::Test((*file).clone()));
                    }
                    continue;
                }
                users.extend(found);
                // `import { a } from ...; export { a };`
                users.extend(
                    module
                        .exports
                        .iter()
                        .filter(|(_, local)| *local == import.local)
                        .map(|(exported, _)| {
                            User::Place(Place {
                                module: path.clone(),
                                exported: true,
                                name: exported.clone(),
                                member: member.clone(),
                                owner: place.owner,
                            })
                        }),
                );
            }
        }
        Some(users)
    }
}

fn file_stem(file: &Path) -> String {
    file.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default()
}

enum User {
    Test(PathBuf),
    /// A test file that calls the changed function outside any test.
    Setup(PathBuf),
    Place(Place),
}

/// `name`, or `name.member`, for the message.
fn shown(place: &Place) -> String {
    match &place.member {
        Some(member) if member == CONSTRUCTOR => format!("new {}", place.name),
        Some(member) if place.name == DEFAULT => member.clone(),
        Some(member) => format!("{}.{member}", place.name),
        None if place.name == DEFAULT => format!("the default export of {}", place.module),
        None => place.name.clone(),
    }
}

/// The declarations of `module` that use one of `locals`, and `member` of it
/// when that is set.
fn declarations_using(
    module: &ModuleNames,
    path: &str,
    locals: &[String],
    member: Option<&str>,
) -> Vec<User> {
    let uses = |uses: &Uses| uses.has(locals, member);
    let mut users = Vec::new();
    for declared in &module.declarations {
        if locals.contains(&declared.name) {
            // `b() { this.a() }` of the class, `b: () => this.a()`, and
            // `static create() { return new Ky(); }`.
            if let Some(member) = member {
                users.extend(
                    declared
                        .members
                        .iter()
                        .filter(|(key, value)| {
                            key != member && (value.this.contains(member) || uses(value))
                        })
                        .map(|(key, _)| {
                            User::Place(Place {
                                module: path.to_string(),
                                exported: false,
                                name: declared.name.clone(),
                                member: Some(key.clone()),
                                owner: false,
                            })
                        }),
                );
            }
            continue;
        }
        let place = |member: Option<String>| {
            User::Place(Place {
                module: path.to_string(),
                exported: false,
                name: declared.name.clone(),
                member,
                owner: false,
            })
        };
        if uses(&declared.uses) {
            users.push(place(None));
        }
        // A subclass with a member of its own leads here only through
        // `super.member`.
        if let Some(member) = member
            && let Some(parent) = &declared.extends
            && locals.contains(parent)
            && declared
                .own(member)
                .is_none_or(|own| own.inherited.contains(member))
        {
            users.push(place(Some(member.to_string())));
        }
        users.extend(
            declared
                .members
                .iter()
                .filter(|(_, value)| uses(value))
                .map(|(key, _)| place(Some(key.clone()))),
        );
    }
    users
}

fn module_names(file: &Path, source: &str) -> Option<ModuleNames> {
    parse_on_worker(file, source, |file, source, allocator| {
        let ret = Parser::new(allocator, source, source_type_for(file)).parse();
        if ret.panicked || !ret.errors.is_empty() {
            return None;
        }
        let mut module = ModuleNames::default();
        for statement in &ret.program.body {
            module.read(statement);
        }
        module.supplied.visit_program(&ret.program);
        Some(module)
    })
    .ok()
    .flatten()
}

impl Declared {
    /// What the member of that name declared here uses.
    fn own(&self, member: &str) -> Option<&Uses> {
        let mut members = self.members.iter();
        members.find(|(key, _)| key == member).map(|(_, own)| own)
    }
}

impl ModuleNames {
    fn declares(&self, name: &str, member: &str) -> bool {
        self.declarations
            .iter()
            .any(|declared| declared.name == name && declared.own(member).is_some())
    }

    fn read(&mut self, statement: &Statement<'_>) {
        match statement {
            Statement::ImportDeclaration(import) if !import.import_kind.is_type() => {
                for specifier in import.specifiers.iter().flatten() {
                    let imported = match specifier {
                        ImportDeclarationSpecifier::ImportSpecifier(named) => {
                            Some(named.imported.name().to_string())
                        }
                        ImportDeclarationSpecifier::ImportDefaultSpecifier(_) => {
                            Some(DEFAULT.to_string())
                        }
                        ImportDeclarationSpecifier::ImportNamespaceSpecifier(_) => None,
                    };
                    self.imports.push(Imported {
                        local: specifier.local().name.to_string(),
                        imported,
                        source: import.source.value.to_string(),
                    });
                }
            }
            Statement::ExportAllDeclaration(all) => {
                let source = all.source.value.to_string();
                match &all.exported {
                    Some(name) => self.forwards.push((name.name().to_string(), None, source)),
                    None => self.stars.push(source),
                }
            }
            Statement::ExportNamedDeclaration(export) => {
                for specifier in &export.specifiers {
                    let exported = specifier.exported.name().to_string();
                    let local = specifier.local.name().to_string();
                    match &export.source {
                        Some(source) => {
                            self.forwards
                                .push((exported, Some(local), source.value.to_string()));
                        }
                        None => self.exports.push((exported, local)),
                    }
                }
                if let Some(declaration) = &export.declaration {
                    let first = self.declarations.len();
                    self.declare(declaration);
                    let names: Vec<_> = self.declarations[first..]
                        .iter()
                        .map(|declared| (declared.name.clone(), declared.name.clone()))
                        .collect();
                    self.exports.extend(names);
                }
            }
            Statement::ExportDefaultDeclaration(export) => {
                let name = match &export.declaration {
                    ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                        function.id.as_ref().map(|id| id.name.to_string())
                    }
                    ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                        class.id.as_ref().map(|id| id.name.to_string())
                    }
                    ExportDefaultDeclarationKind::Identifier(name) => {
                        self.exports
                            .push((DEFAULT.to_string(), name.name.to_string()));
                        return;
                    }
                    _ => None,
                };
                let name = name.unwrap_or_else(|| DEFAULT.to_string());
                self.exports.push((DEFAULT.to_string(), name.clone()));
                let declared = match export.declaration.as_expression() {
                    Some(value) => declared_value(name, value),
                    None => match &export.declaration {
                        ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                            declared_class(name, class)
                        }
                        _ => Declared {
                            name,
                            uses: uses_of(|uses| uses.visit_export_default_declaration(export)),
                            ..Declared::default()
                        },
                    },
                };
                self.declarations.push(declared);
            }
            Statement::ExpressionStatement(statement) if self.assign(&statement.expression) => {}
            statement => {
                if let Some(declaration) = statement.as_declaration() {
                    self.declare(declaration);
                    return;
                }
                if let Statement::ExpressionStatement(statement) = statement
                    && let Expression::CallExpression(call) = &statement.expression
                    && !call.arguments.iter().any(|argument| {
                        matches!(
                            argument,
                            Argument::ArrowFunctionExpression(_) | Argument::FunctionExpression(_)
                        )
                    })
                {
                    self.setup.visit_expression(&call.callee);
                }
                self.loose.visit_statement(statement);
            }
        }
    }

    fn declare(&mut self, declaration: &Declaration<'_>) {
        match declaration {
            Declaration::VariableDeclaration(variables) => {
                for declarator in &variables.declarations {
                    let Some(init) = &declarator.init else {
                        continue;
                    };
                    if let Some(source) = required(init) {
                        self.require(&declarator.id, source);
                        continue;
                    }
                    for name in declarator.id.get_binding_identifiers() {
                        self.declarations
                            .push(declared_value(name.name.to_string(), init));
                    }
                }
            }
            Declaration::FunctionDeclaration(function) => {
                if let Some(id) = &function.id {
                    self.declarations.push(Declared {
                        name: id.name.to_string(),
                        uses: uses_of(|uses| {
                            uses.visit_function(function, ScopeFlags::empty());
                        }),
                        ..Declared::default()
                    });
                }
            }
            Declaration::ClassDeclaration(class) => {
                if let Some(id) = &class.id {
                    self.declarations
                        .push(declared_class(id.name.to_string(), class));
                }
            }
            _ => {}
        }
    }

    /// `const m = require("./m")` and `const { a } = require("./m")`.
    fn require(&mut self, pattern: &BindingPattern<'_>, source: &str) {
        let mut import = |local: String, imported: Option<String>| {
            self.imports.push(Imported {
                local,
                imported,
                source: source.to_string(),
            });
        };
        match pattern {
            BindingPattern::BindingIdentifier(name) => import(name.name.to_string(), None),
            BindingPattern::ObjectPattern(object) => {
                for property in &object.properties {
                    if let Some(key) = property.key.static_name()
                        && let Some(local) = property.value.get_binding_identifier()
                    {
                        import(local.name.to_string(), Some(key.to_string()));
                    }
                }
            }
            _ => {}
        }
    }

    /// Reads `module.exports = f`, `exports.a = f` and `Known.member = ..`;
    /// `false` for any other statement.
    fn assign(&mut self, expression: &Expression<'_>) -> bool {
        let Expression::AssignmentExpression(assignment) = expression else {
            return false;
        };
        let Some(target) = assignment.left.as_member_expression() else {
            return false;
        };
        let value = &assignment.right;
        let property = target.static_property_name().unwrap_or_default();
        let root = match target.object() {
            Expression::Identifier(root) => root.name.to_string(),
            object => match object.as_member_expression() {
                // `module.exports.a = f`, `Known.prototype.a = f`.
                Some(inner) if inner.is_specific_member_access("module", "exports") => {
                    "exports".to_string()
                }
                Some(inner) => match inner.object() {
                    Expression::Identifier(root) => root.name.to_string(),
                    _ => return false,
                },
                None => return false,
            },
        };
        match (root.as_str(), property) {
            // The file exports its last whole value; which of two that is
            // depends on what runs.
            ("module", "exports") if self.exports.iter().any(|(name, _)| name == DEFAULT) => {
                self.exports.retain(|(name, _)| name != DEFAULT);
                self.exports.push((DEFAULT.to_string(), String::new()));
            }
            ("module", "exports") if matches!(value, Expression::Identifier(_)) => {
                if let Expression::Identifier(name) = value {
                    self.exports
                        .push((DEFAULT.to_string(), name.name.to_string()));
                }
            }
            ("module", "exports") => {
                self.exports
                    .push((DEFAULT.to_string(), DEFAULT.to_string()));
                self.declarations
                    .push(declared_value(DEFAULT.to_string(), value));
            }
            ("exports", property) if !property.is_empty() => {
                let name = format!("exports.{property}");
                self.exports.push((property.to_string(), name.clone()));
                self.declarations.push(declared_value(name, value));
            }
            _ => self.declarations.push(declared_value(root, value)),
        }
        true
    }
}

fn required<'e>(init: &'e Expression<'_>) -> Option<&'e str> {
    let Expression::CallExpression(call) = init.get_inner_expression() else {
        return None;
    };
    match (&call.callee, call.arguments.as_slice()) {
        (Expression::Identifier(callee), [Argument::StringLiteral(source)])
            if callee.name == "require" =>
        {
            Some(source.value.as_str())
        }
        _ => None,
    }
}

fn declared_value(name: String, value: &Expression<'_>) -> Declared {
    let value = value.get_inner_expression();
    if let Expression::ObjectExpression(object) = value {
        let mut members: BTreeMap<String, Uses> = BTreeMap::new();
        let mut rest = Uses::default();
        for property in &object.properties {
            let uses = uses_of(|uses| uses.visit_object_property_kind(property));
            let key = match property {
                ObjectPropertyKind::ObjectProperty(property) => property.key.static_name(),
                ObjectPropertyKind::SpreadProperty(_) => None,
            };
            let slot = match key {
                Some(key) => members.entry(key.to_string()).or_default(),
                None => &mut rest,
            };
            slot.add(uses);
        }
        return Declared {
            name,
            uses: rest,
            members: members.into_iter().collect(),
            extends: None,
        };
    }
    if let Expression::ClassExpression(class) = value {
        return declared_class(name, class);
    }
    Declared {
        name,
        uses: uses_of(|uses| uses.visit_expression(value)),
        ..Declared::default()
    }
}

/// A named method, getter, setter or function field is a member; a
/// constructor, another field, a static block and a decorator run for
/// everyone who uses the class.
fn declared_class(name: String, class: &Class<'_>) -> Declared {
    let mut members: BTreeMap<String, Uses> = BTreeMap::new();
    let mut rest = Uses::default();
    for decorator in &class.decorators {
        rest.visit_decorator(decorator);
    }
    let extends = match class
        .super_class
        .as_ref()
        .map(Expression::get_inner_expression)
    {
        Some(Expression::Identifier(parent)) => {
            rest.names.insert(parent.name.to_string());
            Some(parent.name.to_string())
        }
        Some(parent) => {
            rest.visit_expression(parent);
            None
        }
        None => None,
    };
    for element in &class.body.body {
        let key = match element {
            ClassElement::MethodDefinition(method) if !method.kind.is_constructor() => {
                method.key.static_name()
            }
            ClassElement::PropertyDefinition(field)
                if field.value.as_ref().is_some_and(|value| {
                    matches!(
                        value.get_inner_expression(),
                        Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
                    )
                }) =>
            {
                field.key.static_name()
            }
            _ => None,
        };
        let uses = uses_of(|uses| uses.visit_class_element(element));
        match key {
            Some(key) => members.entry(key.to_string()).or_default().add(uses),
            None => rest.add(uses),
        }
    }
    Declared {
        name,
        uses: rest,
        members: members.into_iter().collect(),
        extends,
    }
}

impl Supplied {
    fn supply(&mut self, member: &str) {
        *self.members.entry(member.to_string()).or_default() += 1;
        if self.depth > 0 {
            *self.of_classes.entry(member.to_string()).or_default() += 1;
        }
    }
}

impl<'a> Visit<'a> for Supplied {
    fn visit_class(&mut self, class: &Class<'a>) {
        self.depth += 1;
        walk::walk_class(self, class);
        self.depth -= 1;
    }

    fn visit_class_element(&mut self, element: &ClassElement<'a>) {
        let key = match element {
            // An overload has no body.
            ClassElement::MethodDefinition(method) if method.value.body.is_some() => {
                method.key.static_name()
            }
            ClassElement::PropertyDefinition(field) if !field.r#static => field.key.static_name(),
            _ => None,
        };
        if let Some(key) = key {
            self.supply(&key);
        }
        self.any |= element
            .property_key()
            .is_some_and(|key| element.computed() && matches!(key, PropertyKey::Identifier(_)));
        walk::walk_class_element(self, element);
    }

    /// `constructor(public member = ..)`.
    fn visit_formal_parameter(&mut self, parameter: &FormalParameter<'a>) {
        if parameter.has_modifier()
            && let Some(name) = parameter.pattern.get_identifier_name()
        {
            self.supply(&name);
        }
        walk::walk_formal_parameter(self, parameter);
    }

    /// `delete Known.prototype.member`; deleting from an instance leaves the
    /// method of its class.
    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        if unary.operator.is_delete()
            && let Some(member) = unary.argument.get_inner_expression().as_member_expression()
            && let Some(name) = member.static_property_name()
            && of_prototype(member)
        {
            self.depth += 1;
            self.supply(name);
            self.depth -= 1;
        }
        walk::walk_unary_expression(self, unary);
    }

    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        if let Some(key) = property.key.static_name() {
            self.supply(&key);
        }
        walk::walk_object_property(self, property);
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        if let Some(name) = assignment
            .left
            .as_member_expression()
            .and_then(MemberExpression::static_property_name)
        {
            let prototype = assignment
                .left
                .as_member_expression()
                .is_some_and(of_prototype);
            self.depth += usize::from(prototype);
            self.supply(name);
            self.depth -= usize::from(prototype);
        }
        if let Some(Expression::Identifier(name)) = assignment
            .left
            .get_expression()
            .map(Expression::get_inner_expression)
        {
            self.names.insert(name.name.to_string());
        }
        if let Some(name) = assignment.left.get_identifier_name() {
            self.names.insert(name.to_string());
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        // `spyOn(x, "member")`, not `describe("member", ..)`.
        for argument in call.arguments.iter().skip(1) {
            if let Argument::StringLiteral(name) = argument {
                self.supply(&name.value);
            }
        }
        walk::walk_call_expression(self, call);
    }
}

/// `Known.prototype.member`.
fn of_prototype(member: &MemberExpression<'_>) -> bool {
    member
        .object()
        .get_inner_expression()
        .as_member_expression()
        .and_then(MemberExpression::static_property_name)
        == Some("prototype")
}

fn uses_of(read: impl FnOnce(&mut Uses)) -> Uses {
    let mut uses = Uses::default();
    read(&mut uses);
    uses
}

impl Uses {
    fn add(&mut self, other: Self) {
        self.names.extend(other.names);
        self.properties.extend(other.properties);
        self.this.extend(other.this);
        self.inherited.extend(other.inherited);
    }

    /// Reads a function or block with names of its own.
    fn inside(&mut self, read: impl FnOnce(&mut Self)) {
        let outer = std::mem::take(&mut self.bound);
        let names = std::mem::take(&mut self.names);
        read(self);
        let own = std::mem::replace(&mut self.bound, outer);
        self.names.retain(|name| !own.contains(name));
        self.names.extend(names);
    }

    /// Whether one of `locals` is used, and `member` of something.
    fn has(&self, locals: &[String], member: Option<&str>) -> bool {
        locals.iter().any(|local| self.names.contains(local))
            && member.is_none_or(|member| self.properties.contains(member))
    }
}

/// Types are no use of a value.
impl<'a> Visit<'a> for Uses {
    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        self.names.insert(name.name.to_string());
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if let Some(name) = function.id.as_ref().filter(|_| function.is_declaration()) {
            self.bound.insert(name.name.to_string());
        }
        self.inside(|uses| walk::walk_function(uses, function, flags));
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.inside(|uses| walk::walk_arrow_function_expression(uses, arrow));
    }

    fn visit_block_statement(&mut self, block: &BlockStatement<'a>) {
        self.inside(|uses| walk::walk_block_statement(uses, block));
    }

    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        self.bound.insert(name.name.to_string());
    }

    fn visit_member_expression(&mut self, member: &MemberExpression<'a>) {
        if let Some(name) = member.static_property_name() {
            self.properties.insert(name.to_string());
            match member.object() {
                Expression::ThisExpression(_) => {
                    self.this.insert(name.to_string());
                }
                Expression::Super(_) => {
                    self.inherited.insert(name.to_string());
                }
                _ => {}
            }
        }
        walk::walk_member_expression(self, member);
    }

    fn visit_new_expression(&mut self, new: &NewExpression<'a>) {
        self.properties.insert(CONSTRUCTOR.to_string());
        walk::walk_new_expression(self, new);
    }

    fn visit_jsx_member_expression(&mut self, member: &JSXMemberExpression<'a>) {
        self.properties.insert(member.property.name.to_string());
        walk::walk_jsx_member_expression(self, member);
    }

    /// `const { a } = utils` reads `a`.
    fn visit_binding_property(&mut self, property: &BindingProperty<'a>) {
        if let Some(name) = property.key.static_name() {
            self.properties.insert(name.to_string());
        }
        walk::walk_binding_property(self, property);
    }

    fn visit_ts_type(&mut self, _: &TSType<'a>) {}
}

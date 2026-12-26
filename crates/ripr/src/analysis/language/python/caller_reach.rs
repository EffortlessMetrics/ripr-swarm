//! Finds a test that runs a changed function through other code (#21456).
//!
//! The related-test graph follows a caller only when every step is a call it
//! can name, because a test it relates can earn credit. What it cannot follow
//! (a table of functions, a command registered at import time, a fixture that
//! runs the program) used to end in "no test path", also for functions a whole
//! suite runs:
//!
//! ```python
//! # reducers.py                      # flatten_dict.py
//! def tuple_reducer(k1, k2): ...     REDUCERS = {"tuple": tuple_reducer}
//!                                    def flatten(d, reducer): REDUCERS[reducer](..)
//! ```
//!
//! This reading walks back from the changed function over every top-level
//! definition that names it, or names a definition found before, through
//! imports, module objects and pytest fixtures, until a test file with an
//! assertion uses one of them. It does not show that the function runs, let
//! alone that a test notices a change: it only replaces the confident "no
//! test path" with "cannot tell", and names the test file and what it uses. A
//! function that no used code names keeps `no_static_path`.
//!
//! A method starts from its class and is followed where the class is named
//! beside it. A nested function starts from the function around it.

use super::module_constants::{visit_exprs_in_statements, visit_statements, walk_expr};
use super::module_parse::parse_module_shared;
use super::owners_tests::import_source_module;
use super::related_tests::owner_module_paths;
use super::source_utils::{is_test_file, normalized_path};
use super::{PythonOwner, PythonTest};
use rustpython_parser::ast::{self, Expr, Mod, Stmt};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Definitions followed for one changed function, and files read for all of
/// them. Past either the finding keeps `no_static_path`.
const MAX_PLACES: usize = 4_000;
const MAX_MODULES: usize = 1_500;

/// The test file and the name it uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CallerReach {
    pub(super) caller: String,
    pub(super) test_file: PathBuf,
}

/// What one file defines, imports and uses, by name only.
#[derive(Debug, Default)]
struct ModuleNames {
    definitions: Vec<Defined>,
    /// What the other top-level statements use.
    loose: Uses,
    /// Imports anywhere in the file, also inside functions.
    imports: Vec<Imported>,
}

/// One top-level definition and the names its code uses.
#[derive(Debug, Default)]
struct Defined {
    name: String,
    uses: Uses,
    /// What each method of a class uses.
    members: Vec<(String, Uses)>,
    /// The classes it extends, whose methods it has too.
    extends: Vec<String>,
    /// The name tests ask for it by, when it is a pytest fixture.
    fixture: Option<String>,
}

#[derive(Debug, Default)]
struct Uses {
    names: BTreeSet<String>,
    /// Names used as a value of their own, not only as `name.attribute`.
    bare: BTreeSet<String>,
    /// Attribute names read or called on anything.
    attributes: BTreeSet<String>,
    /// Attributes read on `self` or `cls`.
    own: BTreeSet<String>,
    /// Parameters of the fixtures and test functions here.
    fixtures: BTreeSet<String>,
}

#[derive(Debug)]
struct Imported {
    local: String,
    /// Dotted path of the module named; `import a.b` names `a.b`.
    module: String,
    /// `None` for the module object, `Some("*")` for a star import.
    name: Option<String>,
}

/// A name in a file that leads to the owner, and the attribute of it that does.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Place {
    file: PathBuf,
    name: String,
    member: Option<String>,
    /// Still the changed function itself, under an imported name.
    owner: bool,
}

/// The reading for one run. Nothing is read before the first owner asks.
pub(super) struct CallerReachIndex<'a> {
    sources: &'a HashMap<PathBuf, String>,
    /// Test files with a test that asserts something, and the parameters those
    /// tests take.
    asserting: BTreeMap<PathBuf, BTreeSet<&'a str>>,
    /// Dotted module path to its file.
    modules: HashMap<String, &'a PathBuf>,
    /// Dotted module path to the files that import from it.
    importers: HashMap<String, Vec<&'a PathBuf>>,
    /// Files that define pytest fixtures.
    fixture_files: Vec<&'a PathBuf>,
    read: RefCell<HashMap<PathBuf, Rc<ModuleNames>>>,
}

impl<'a> CallerReachIndex<'a> {
    pub(super) fn new(sources: &'a HashMap<PathBuf, String>, tests: &'a [PythonTest]) -> Self {
        let mut asserting: BTreeMap<PathBuf, BTreeSet<&'a str>> = BTreeMap::new();
        for test in tests.iter().filter(|test| {
            !test.assertions.is_empty()
                && !test.doctest_example
                && super::test_activation::never_runs(test).is_none()
        }) {
            asserting
                .entry(test.file.clone())
                .or_default()
                .extend(test.fixtures.iter().map(String::as_str));
        }
        let mut modules = HashMap::new();
        let mut importers: HashMap<String, Vec<&'a PathBuf>> = HashMap::new();
        let mut fixture_files = Vec::new();
        let mut files: Vec<(&'a PathBuf, &'a String)> = sources.iter().collect();
        files.sort();
        for (file, source) in files {
            for module in owner_module_paths(file) {
                modules.entry(module).or_insert(file);
            }
            if source.contains("fixture") {
                fixture_files.push(file);
            }
            for module in imported_modules(file, source) {
                let listed = importers.entry(module).or_default();
                if listed.last() != Some(&file) {
                    listed.push(file);
                }
            }
        }
        Self {
            sources,
            asserting,
            modules,
            importers,
            fixture_files,
            read: RefCell::default(),
        }
    }

    fn module(&self, file: &Path) -> Option<Rc<ModuleNames>> {
        if let Some(known) = self.read.borrow().get(file) {
            return Some(Rc::clone(known));
        }
        if self.read.borrow().len() >= MAX_MODULES {
            return None;
        }
        let names = self
            .sources
            .get(file)
            .and_then(|source| ModuleNames::read(file, source))
            .unwrap_or_default();
        let names = Rc::new(names);
        self.read
            .borrow_mut()
            .insert(file.to_path_buf(), Rc::clone(&names));
        Some(names)
    }

    /// The nearest test file that uses something whose code leads to `owner`.
    pub(super) fn reach(&self, owner: &PythonOwner) -> Option<CallerReach> {
        if self.asserting.is_empty() || owner.is_module_owner() {
            return None;
        }
        let mut path = owner.qualified_name.split('.');
        let name = path.next()?.to_string();
        let member = path
            .next()
            .filter(|_| !owner.class_path.is_empty())
            .filter(|member| !is_dunder(member))
            .map(str::to_string);
        let start = Place {
            file: owner.file.clone(),
            name,
            member,
            owner: true,
        };
        // Each place with the one it was reached from.
        let mut seen: HashMap<Place, Option<Place>> = HashMap::from([(start.clone(), None)]);
        let mut queue = VecDeque::from([start]);
        let words = path_words(&owner.file);
        while let Some(place) = queue.pop_front() {
            let mut tests = Vec::new();
            // Methods on the way: a subclass that replaces one runs its own.
            let mut own = BTreeSet::new();
            let mut at = Some(&place);
            while let Some(step) = at {
                own.extend(step.member.clone());
                at = seen.get(step).and_then(Option::as_ref);
            }
            for next in self.users(&place, &own)? {
                match next {
                    // A test that names the owner itself is the related-test
                    // graph's to read.
                    User::Test(file, named) => {
                        if !place.owner && !self.replaces(&file, &place, &seen) {
                            tests.push((file, named));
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
            // The suite whose path shares the most words with the owner's says
            // the most; the first one by name where several do.
            let nearest = tests.into_iter().min_by_key(|(file, named)| {
                let shared = path_words(file).intersection(&words).count();
                (std::cmp::Reverse(shared), file.clone(), named.clone())
            });
            if let Some((test_file, named)) = nearest {
                return Some(CallerReach {
                    caller: named.unwrap_or_else(|| match &place.member {
                        Some(member) => format!("{}.{member}", place.name),
                        None => place.name.clone(),
                    }),
                    test_file,
                });
            }
        }
        None
    }

    /// Whether the test file patches a name between it and the owner.
    fn replaces(
        &self,
        test_file: &Path,
        place: &Place,
        seen: &HashMap<Place, Option<Place>>,
    ) -> bool {
        let Some(source) = self
            .sources
            .get(test_file)
            .filter(|source| source.contains("patch"))
        else {
            return false;
        };
        let patched = |name: &str| {
            ['"', '\''].iter().any(|quote| {
                source.contains(&format!("{quote}{name}{quote}"))
                    || source.contains(&format!(".{name}{quote}"))
            })
        };
        let mut at = Some(place);
        while let Some(place) = at {
            if patched(&place.name) || place.member.as_deref().is_some_and(patched) {
                return true;
            }
            at = seen.get(place).and_then(Option::as_ref);
        }
        false
    }

    /// Everything that uses `place` directly.
    fn users(&self, place: &Place, own: &BTreeSet<String>) -> Option<Vec<User>> {
        let module = self.module(&place.file)?;
        let mut users = Vec::new();
        self.using(
            &module,
            &place.file,
            &Name {
                local: &place.name,
                member: place.member.as_deref(),
                own,
            },
            &mut users,
        );
        if place.member.is_none()
            && let Some(fixture) = module
                .definitions
                .iter()
                .find(|defined| defined.name == place.name)
                .and_then(|defined| defined.fixture.as_deref())
        {
            self.requesting(fixture, &place.file, &mut users)?;
        }
        for dotted in owner_module_paths(&place.file) {
            // Another file may answer to the same dotted path.
            if self.modules.get(&dotted) != Some(&&place.file) {
                continue;
            }
            // `from package import module` names the package.
            let parent = dotted.rsplit_once('.').map(|(parent, _)| parent);
            let files: BTreeSet<&PathBuf> = [Some(dotted.as_str()), parent]
                .into_iter()
                .flatten()
                .filter_map(|module| self.importers.get(module))
                .flatten()
                .copied()
                .collect();
            for file in files {
                self.importing(file, &dotted, place, &mut users)?;
            }
        }
        Some(users)
    }

    /// What `file` does with `place`, which is in the module `dotted`.
    fn importing(
        &self,
        file: &Path,
        dotted: &str,
        place: &Place,
        users: &mut Vec<User>,
    ) -> Option<()> {
        let module = self.module(file)?;
        for import in &module.imports {
            let whole = match &import.name {
                None => import.module == dotted,
                Some(name) => {
                    dotted
                        .strip_prefix(import.module.as_str())
                        .and_then(|rest| rest.strip_prefix('.'))
                        == Some(name)
                }
            };
            if whole {
                self.holding(&module, file, &import.local, (dotted, place), users);
                continue;
            }
            if import.module != dotted {
                continue;
            }
            let local = match import.name.as_deref() {
                Some("*") if !place.name.starts_with('_') => place.name.clone(),
                Some(name) if name == place.name => import.local.clone(),
                _ => continue,
            };
            users.push(User::Place(Place {
                file: file.to_path_buf(),
                name: local,
                member: place.member.clone(),
                owner: place.owner,
            }));
        }
        Some(())
    }

    /// Definitions that read `place` off the module object `local`, or hand
    /// the module object on, as a plugin manager does with its plugins.
    fn holding(
        &self,
        module: &ModuleNames,
        file: &Path,
        local: &str,
        (dotted, place): (&str, &Place),
        users: &mut Vec<User>,
    ) {
        // `import a.b` binds `a`.
        let bound = local.split('.').next().unwrap_or(local);
        let spells = |uses: &Uses| {
            uses.names.contains(bound)
                && uses.attributes.contains(&place.name)
                && place
                    .member
                    .as_ref()
                    .is_none_or(|member| uses.attributes.contains(member))
        };
        let hands_on = |uses: &Uses| !spells(uses) && local == bound && uses.bare.contains(bound);
        self.each_using(module, file, &spells, &|_| false, None, users);
        // A test file that only hands the module on does not name `place`.
        self.each_using(module, file, &hands_on, &|_| false, Some(dotted), users);
    }

    /// Definitions of `file` that use one of its names.
    fn using(&self, module: &ModuleNames, file: &Path, name: &Name<'_>, users: &mut Vec<User>) {
        for defined in &module.definitions {
            // `def b(self): self.a()` of the class, and of one that extends it.
            let own = defined.name == name.local;
            let inherits = defined.extends.iter().any(|base| base == name.local);
            if inherits && name.replaced_by(defined) {
                continue;
            }
            if let Some(member) = name.member.filter(|_| own || inherits) {
                users.extend(
                    defined
                        .members
                        .iter()
                        .filter(|(key, uses)| key != member && uses.own.contains(member))
                        .map(|(key, _)| place_in(file, &defined.name, Some(key))),
                );
                if inherits {
                    users.push(place_in(file, &defined.name, Some(member)));
                }
            }
        }
        let reads = |uses: &Uses| {
            uses.names.contains(name.local)
                && name
                    .member
                    .is_none_or(|member| uses.attributes.contains(member))
        };
        let replaced = |defined: &Defined| {
            defined.extends.iter().any(|base| base == name.local) && name.replaced_by(defined)
        };
        self.each_using(module, file, &reads, &replaced, None, users);
    }

    /// `named` is what a test file uses where that is not the place itself.
    fn each_using(
        &self,
        module: &ModuleNames,
        file: &Path,
        reads: &dyn Fn(&Uses) -> bool,
        skipped: &dyn Fn(&Defined) -> bool,
        named: Option<&str>,
        users: &mut Vec<User>,
    ) {
        let mut used = reads(&module.loose);
        for defined in module.definitions.iter().filter(|it| !skipped(it)) {
            if reads(&defined.uses) {
                used = true;
                users.push(place_in(file, &defined.name, None));
            }
            for (key, uses) in &defined.members {
                if reads(uses) {
                    used = true;
                    users.push(place_in(file, &defined.name, Some(key)));
                }
            }
        }
        if used && is_test_file(file) && self.asserting.contains_key(file) {
            users.push(User::Test(file.to_path_buf(), named.map(str::to_string)));
        }
    }

    /// Tests and fixtures that take the fixture `name` as a parameter.
    fn requesting(&self, name: &str, defined_in: &Path, users: &mut Vec<User>) -> Option<()> {
        // A `conftest.py` serves the directory it is in.
        let visible = |file: &Path| {
            defined_in.file_name().is_none_or(|it| it != "conftest.py")
                || defined_in
                    .parent()
                    .is_none_or(|directory| file.starts_with(directory))
        };
        users.extend(
            self.asserting
                .iter()
                .filter(|(file, taken)| taken.contains(name) && visible(file))
                .map(|(file, _)| User::Test(file.clone(), Some(name.to_string()))),
        );
        for file in self.fixture_files.iter().filter(|file| visible(file)) {
            for defined in &self.module(file)?.definitions {
                if defined.fixture.is_some() && defined.uses.fixtures.contains(name) {
                    users.push(place_in(file, &defined.name, None));
                }
            }
        }
        Some(())
    }
}

struct Name<'n> {
    local: &'n str,
    member: Option<&'n str>,
    /// `member` and the methods it was reached from.
    own: &'n BTreeSet<String>,
}

impl Name<'_> {
    fn replaced_by(&self, class: &Defined) -> bool {
        class.members.iter().any(|(key, _)| self.own.contains(key))
    }
}

enum User {
    /// A test file, and what it uses when that is not the place itself: a
    /// module it hands on, or a fixture under its `name=`.
    Test(PathBuf, Option<String>),
    Place(Place),
}

/// Python runs a dunder method for whoever uses the class.
fn is_dunder(name: &str) -> bool {
    name.starts_with("__") && name.ends_with("__")
}

fn place_in(file: &Path, name: &str, member: Option<&str>) -> User {
    User::Place(Place {
        file: file.to_path_buf(),
        name: name.to_string(),
        member: member.filter(|name| !is_dunder(name)).map(str::to_string),
        owner: false,
    })
}

/// `src/cmd/show_config.py` as `src`, `cmd`, `show` and `config`.
fn path_words(file: &Path) -> BTreeSet<String> {
    normalized_path(&file.with_extension(""))
        .split(['/', '_'])
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// The modules the import lines of a file name, read from its text: which
/// files to parse is decided before any is.
fn imported_modules(file: &Path, source: &str) -> BTreeSet<String> {
    let mut modules = BTreeSet::new();
    for line in source.lines().map(str::trim_start) {
        if let Some(rest) = line.strip_prefix("from ") {
            let Some((module, _)) = rest.split_once(" import") else {
                continue;
            };
            let module = module.trim();
            let named = module.trim_start_matches('.');
            let level = module.len() - named.len();
            modules.insert(relative_module(file, level, named));
        } else if let Some(rest) = line.strip_prefix("import ") {
            for module in rest.split(',') {
                if let Some(module) = module.split_whitespace().next() {
                    modules.insert(module.to_string());
                }
            }
        }
    }
    modules
}

/// `from ..a import b` as the dotted path `import_source_module` gives it.
fn relative_module(file: &Path, level: usize, module: &str) -> String {
    if level == 0 {
        return module.to_string();
    }
    let normalized = normalized_path(file);
    let mut parts: Vec<&str> = normalized.split('/').collect();
    parts.truncate(parts.len().saturating_sub(level));
    parts.extend(module.split('.').filter(|part| !part.is_empty()));
    parts.join(".")
}

impl ModuleNames {
    fn read(file: &Path, source: &str) -> Option<Self> {
        let parsed = parse_module_shared(file, source).ok()?;
        let Mod::Module(module) = parsed.as_ref() else {
            return None;
        };
        let mut names = Self::default();
        names.define(&module.body);
        names.import(file, &module.body);
        Some(names)
    }

    fn define(&mut self, statements: &[Stmt]) {
        for statement in statements {
            match statement {
                Stmt::FunctionDef(function) => self.definitions.push(defined_function(
                    &function.name,
                    &function.decorator_list,
                    &function.args,
                    statement,
                )),
                Stmt::AsyncFunctionDef(function) => self.definitions.push(defined_function(
                    &function.name,
                    &function.decorator_list,
                    &function.args,
                    statement,
                )),
                Stmt::ClassDef(class) => self.definitions.push(defined_class(class)),
                Stmt::Assign(assign) => {
                    let mut names = BTreeSet::new();
                    for target in &assign.targets {
                        stored_names(target, &mut names);
                    }
                    self.assign(names, statement);
                }
                Stmt::AnnAssign(assign) => {
                    let mut names = BTreeSet::new();
                    stored_names(&assign.target, &mut names);
                    self.assign(names, statement);
                }
                Stmt::If(branch) => {
                    self.define(&branch.body);
                    self.define(&branch.orelse);
                }
                Stmt::Try(block) => {
                    self.define(&block.body);
                    for ast::ExceptHandler::ExceptHandler(handler) in &block.handlers {
                        self.define(&handler.body);
                    }
                    self.define(&block.orelse);
                    self.define(&block.finalbody);
                }
                Stmt::With(block) => self.define(&block.body),
                // `REDUCERS["tuple"] = f`, `REDUCERS.update(..)` and
                // `app.add_command(f)` change what the name they start with
                // leads to.
                _ => {
                    let uses = Uses::of(std::slice::from_ref(statement));
                    self.loose.add(&uses);
                    if let Some(name) = changed_name(statement) {
                        self.definitions.push(Defined {
                            name,
                            uses,
                            ..Defined::default()
                        });
                    }
                }
            }
        }
    }

    fn assign(&mut self, names: BTreeSet<String>, statement: &Stmt) {
        if names.is_empty() {
            self.loose.add(&Uses::of(std::slice::from_ref(statement)));
        }
        for name in names {
            self.definitions.push(Defined {
                name,
                uses: Uses::of(std::slice::from_ref(statement)),
                ..Defined::default()
            });
        }
    }

    fn import(&mut self, file: &Path, statements: &[Stmt]) {
        visit_statements(statements, &mut |statement| match statement {
            Stmt::Import(import) => {
                self.imports.extend(import.names.iter().map(|alias| {
                    let module = alias.name.to_string();
                    Imported {
                        local: alias
                            .asname
                            .as_ref()
                            .map_or_else(|| module.clone(), ToString::to_string),
                        module,
                        name: None,
                    }
                }));
            }
            Stmt::ImportFrom(import) => {
                let module = import_source_module(file, import);
                self.imports
                    .extend(import.names.iter().map(|alias| Imported {
                        local: alias.asname.as_ref().unwrap_or(&alias.name).to_string(),
                        module: module.clone(),
                        name: Some(alias.name.to_string()),
                    }));
            }
            _ => {}
        });
    }
}

/// The name a top-level statement such as `TABLE["a"] = f` or `app.add(f)`
/// changes.
fn changed_name(statement: &Stmt) -> Option<String> {
    let mut at = match statement {
        Stmt::Expr(expression) => match expression.value.as_ref() {
            Expr::Call(call) => match call.func.as_ref() {
                Expr::Attribute(attribute) => attribute.value.as_ref(),
                _ => return None,
            },
            _ => return None,
        },
        Stmt::AugAssign(assign) => assign.target.as_ref(),
        _ => return None,
    };
    loop {
        at = match at {
            Expr::Attribute(attribute) => attribute.value.as_ref(),
            Expr::Subscript(subscript) => subscript.value.as_ref(),
            Expr::Name(name) => return Some(name.id.to_string()),
            _ => return None,
        };
    }
}

/// The names an assignment binds or changes: `a`, `(a, b)`, `a[0]`, `a.b`.
fn stored_names(target: &Expr, names: &mut BTreeSet<String>) {
    match target {
        Expr::Name(name) => {
            names.insert(name.id.to_string());
        }
        Expr::Tuple(tuple) => tuple.elts.iter().for_each(|item| stored_names(item, names)),
        Expr::List(list) => list.elts.iter().for_each(|item| stored_names(item, names)),
        Expr::Starred(starred) => stored_names(&starred.value, names),
        Expr::Subscript(subscript) => stored_names(&subscript.value, names),
        Expr::Attribute(attribute) => stored_names(&attribute.value, names),
        _ => {}
    }
}

fn parameter_names(arguments: &ast::Arguments) -> impl Iterator<Item = String> + '_ {
    arguments
        .posonlyargs
        .iter()
        .chain(&arguments.args)
        .chain(&arguments.kwonlyargs)
        .map(|argument| argument.def.arg.to_string())
}

fn defined_function(
    name: &str,
    decorators: &[Expr],
    arguments: &ast::Arguments,
    statement: &Stmt,
) -> Defined {
    let mut uses = Uses::of(std::slice::from_ref(statement));
    let fixture = decorators
        .iter()
        .find_map(fixture_name)
        .map(|named| named.unwrap_or_else(|| name.to_string()));
    if fixture.is_some() {
        uses.fixtures.extend(parameter_names(arguments));
    }
    Defined {
        name: name.to_string(),
        uses,
        fixture,
        ..Defined::default()
    }
}

/// `Some` for `@pytest.fixture`, with its `name=` when it has one.
fn fixture_name(decorator: &Expr) -> Option<Option<String>> {
    let (callee, keywords) = match decorator {
        Expr::Call(call) => (call.func.as_ref(), call.keywords.as_slice()),
        plain => (plain, [].as_slice()),
    };
    let last = match callee {
        Expr::Name(name) => name.id.as_str(),
        Expr::Attribute(attribute) => attribute.attr.as_str(),
        _ => return None,
    };
    if last != "fixture" {
        return None;
    }
    Some(keywords.iter().find_map(|keyword| {
        match (
            keyword.arg.as_ref().map(|name| name.as_str()),
            &keyword.value,
        ) {
            (Some("name"), Expr::Constant(constant)) => match &constant.value {
                ast::Constant::Str(name) => Some(name.clone()),
                _ => None,
            },
            _ => None,
        }
    }))
}

/// A method is a member; the class body, its decorators and its bases run for
/// everyone who uses the class.
fn defined_class(class: &ast::StmtClassDef) -> Defined {
    let mut uses = Uses::default();
    let mut members: Vec<(String, Uses)> = Vec::new();
    for expression in class
        .decorator_list
        .iter()
        .chain(&class.bases)
        .chain(class.keywords.iter().map(|keyword| &keyword.value))
    {
        uses.expression(expression);
    }
    for statement in &class.body {
        let read = Uses::of(std::slice::from_ref(statement));
        match statement {
            Stmt::FunctionDef(method) => members.push((method.name.to_string(), read)),
            Stmt::AsyncFunctionDef(method) => members.push((method.name.to_string(), read)),
            _ => uses.add(&read),
        }
    }
    Defined {
        name: class.name.to_string(),
        uses,
        members,
        extends: class
            .bases
            .iter()
            .filter_map(|base| match base {
                Expr::Name(name) => Some(name.id.to_string()),
                Expr::Attribute(attribute) => Some(attribute.attr.to_string()),
                _ => None,
            })
            .collect(),
        fixture: None,
    }
}

impl Uses {
    /// What the statements use, without the names the functions among them
    /// bind for themselves.
    fn of(statements: &[Stmt]) -> Self {
        let mut uses = Self::default();
        let mut based: HashMap<String, usize> = HashMap::new();
        let mut loaded: HashMap<String, usize> = HashMap::new();
        visit_exprs_in_statements(statements, &mut |expression| {
            uses.note(expression, &mut loaded, &mut based);
        });
        let mut bound = HashSet::new();
        visit_statements(statements, &mut |statement| {
            let (arguments, body) = match statement {
                Stmt::FunctionDef(function) => (&function.args, &function.body),
                Stmt::AsyncFunctionDef(function) => (&function.args, &function.body),
                _ => return,
            };
            bound.extend(parameter_names(arguments));
            visit_exprs_in_statements(body, &mut |expression| {
                if let Expr::Name(name) = expression
                    && matches!(name.ctx, ast::ExprContext::Store)
                {
                    bound.insert(name.id.to_string());
                }
            });
        });
        uses.settle(loaded, &based, &bound);
        uses
    }

    fn expression(&mut self, expression: &Expr) {
        let (mut loaded, mut based) = (HashMap::new(), HashMap::new());
        walk_expr(expression, &mut |expression| {
            self.note(expression, &mut loaded, &mut based);
        });
        self.settle(loaded, &based, &HashSet::new());
    }

    fn note(
        &mut self,
        expression: &Expr,
        loaded: &mut HashMap<String, usize>,
        based: &mut HashMap<String, usize>,
    ) {
        match expression {
            Expr::Name(name) if matches!(name.ctx, ast::ExprContext::Load) => {
                *loaded.entry(name.id.to_string()).or_default() += 1;
            }
            Expr::Attribute(attribute) => {
                self.attributes.insert(attribute.attr.to_string());
                if let Expr::Name(base) = attribute.value.as_ref() {
                    *based.entry(base.id.to_string()).or_default() += 1;
                    if matches!(base.id.as_str(), "self" | "cls") {
                        self.own.insert(attribute.attr.to_string());
                    }
                }
            }
            _ => {}
        }
    }

    fn settle(
        &mut self,
        loaded: HashMap<String, usize>,
        based: &HashMap<String, usize>,
        bound: &HashSet<String>,
    ) {
        for (name, count) in loaded {
            if bound.contains(&name) {
                continue;
            }
            if count > based.get(&name).copied().unwrap_or(0) {
                self.bare.insert(name.clone());
            }
            self.names.insert(name);
        }
    }

    fn add(&mut self, other: &Self) {
        self.names.extend(other.names.iter().cloned());
        self.bare.extend(other.bare.iter().cloned());
        self.attributes.extend(other.attributes.iter().cloned());
        self.own.extend(other.own.iter().cloned());
        self.fixtures.extend(other.fixtures.iter().cloned());
    }
}
